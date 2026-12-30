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
    /// URL with the password PW in its login; None when it names no login
    /// (`login`), or the whole is more than bko-holt reads.
    pub fn new(url: &str, pw: &Secret) -> Option<Address> {
        login(url)?;
        // The first '@' ends the user's name, which can't hold one raw.
        let (user, server) = url.trim().split_once('@')?;
        let mut password = encode(pw.expose());
        // `concat` takes its room once, so it leaves no copy behind.
        let address = Address([user.as_bytes(), b":", &password, b"@", server.as_bytes()].concat());
        wipe(&mut password);
        (address.0.len() < MAX).then_some(address)
    }

    /// The address in the session's file PATH.
    pub fn read(path: &Path) -> std::io::Result<Address> {
        use std::io::{Error, Read as _};
        let file = std::fs::File::open(path)?;
        // In an `Address` from the start, so a failed read is wiped too.  Its
        // room is taken once: one byte more than is read, so it is never full.
        let mut address = Address(Vec::with_capacity(MAX + 1));
        file.take(MAX as u64).read_to_end(&mut address.0)?;
        std::str::from_utf8(&address.0).map_err(|_| Error::other("not an address"))?;
        Ok(address)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The variable rustic-bko reads its repository from, and its value: the
    /// address, less any white space after it (a line end in the file).
    pub fn vars(&self) -> (&'static str, &str) {
        ("RUSTIC_REPOSITORY", std::str::from_utf8(&self.0).unwrap_or_default().trim_end())
    }

    /// TEXT with the login's password as `REDACTED`, in each form it may
    /// have there: as the address holds it, encoded as `new` does, and as it
    /// was typed.
    pub fn scrub(&self, text: &[u8]) -> Vec<u8> {
        // autorewritten
        let mut out = text.to_vec();
        let Some(password) = self.password() else { return out };
        let mut typed = decode(password);
        let mut encoded = encode(&typed);
        let mut forms = [password, &encoded, &typed];
        // The longest first, so that one that holds another goes whole.
        forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
        for form in forms {
            let next = redacted(&out, form);
            // It may still hold the forms to come.
            wipe(&mut out);
            out = next;
        }
        wipe(&mut typed);
        wipe(&mut encoded);
        out
    }

    /// The login's password as the address holds it; None without one, or
    /// with an empty one.
    fn password(&self) -> Option<&[u8]> {
        let (_, address) = self.vars().1.split_once("://")?;
        let server = address.split('/').next()?;
        let (login, _) = server.rsplit_once('@')?;
        let (_, password) = login.split_once(':')?;
        (!password.is_empty()).then_some(password.as_bytes())
    }
}

/// TEXT with each SECRET (not empty) as `REDACTED`.
fn redacted(text: &[u8], secret: &[u8]) -> Vec<u8> {
    // autorewritten
    const MARK: &[u8] = b"REDACTED";
    // Room for as many as TEXT can hold: growing would leave a copy behind,
    // with any other form of the password in it.
    let most = text.len() / secret.len();
    let mut out = Vec::with_capacity(text.len() + most * MARK.len().saturating_sub(secret.len()));
    let mut rest = text;
    while let Some(at) = rest.windows(secret.len()).position(|here| here == secret) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(MARK);
        rest = &rest[at + secret.len()..];
    }
    out.extend_from_slice(rest);
    out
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
