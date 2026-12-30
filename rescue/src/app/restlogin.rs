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
    use std::io::ErrorKind;
    use std::path::PathBuf;
    use std::time::Duration;

    /// A path for the test NAME alone; nothing is there yet.
    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("bko-restlogin-{}-{name}", std::process::id()))
    }

    /// What `Address::read` makes of a file that holds BYTES; NAME is the test's own.
    fn read_back(name: &str, bytes: &[u8]) -> std::io::Result<Address> {
        let dir = scratch(name);
        std::fs::create_dir(&dir).unwrap();
        let written = std::fs::write(dir.join(FILE), bytes);
        let read = Address::read(&dir.join(FILE));
        std::fs::remove_dir_all(&dir).unwrap();
        written.and(read)
    }

    fn with_password(url: &str, pw: &[u8]) -> Option<String> {
        Address::new(url, &Secret::from_bytes(pw)).map(|a| String::from_utf8(a.bytes().to_vec()).unwrap())
    }

    // Doesn't compile once `Address` can be printed or copied: which
    // `Ambiguous` is meant is then no longer clear.
    const _: fn() = || {
        trait Ambiguous<Why> {
            fn check() {}
        }
        impl<T> Ambiguous<()> for T {}
        impl<T: std::fmt::Debug> Ambiguous<u8> for T {}
        impl<T: std::fmt::Display> Ambiguous<u16> for T {}
        impl<T: Clone> Ambiguous<u32> for T {}
        <Address as Ambiguous<_>>::check();
    };

    #[test]
    fn a_login_is_a_rest_addresss_user_name() {
        // autorewritten
        for (url, user, host) in [
            ("rest:https://m@nas.local:8000/lovelace", "m", "nas.local"),
            (" rest:http://m%40x@[fd00::5]/a/b ", "m%40x", "fd00::5"),
            ("\trest:http://A.Long-User=b@Nas:1/x://y/z\u{a0}\n", "A.Long-User=b", "Nas"),
            ("rest:https://m@nas//", "m", "nas"),
        ] {
            assert_eq!(login(url), Some(Login { user: user.into(), host: host.into() }), "{url}");
        }
        for none in [
            "",
            "rest:http://nas:8000/x",
            "rest:http://@nas/x",
            "rest:http://nas/x@y",
            "rest:http://nas/x@y/z",
            "rest:https://m:pw@nas/x",
            "rest:http://a@b@nas/x",
            "rest:http://m@nas",
            "rest:http://m@nas:0/x",
            "rest:http://m@nas/x y",
            "http://m@nas/x",
            "sftp://m@nas/x",
            "/srv/m@x",
        ] {
            assert_eq!(login(none), None, "{none}");
        }
    }

    #[test]
    fn all_but_unreserved_characters_are_encoded() {
        // autorewritten
        let plain = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
        for b in 0..=u8::MAX {
            let c = char::from(b);
            let want = if plain.contains(c) { c.to_string() } else { format!("%{b:02X}") };
            assert_eq!(encode(&[b]), want.as_bytes(), "{b:#x}");
            assert_eq!(decode(want.as_bytes()), [b], "{want}");
        }
        assert_eq!(encode(b"a b/"), b"a%20b%2F");
        assert_eq!(encode(b""), b"");
    }

    #[test]
    fn only_a_percent_with_two_hex_digits_is_decoded() {
        assert_eq!(decode(b"%41b%4a%4Ac%00%fF"), b"AbJJc\0\xff");
        assert_eq!(decode(b"%%41%2541"), b"%A%41", "once, from the left");
        for same in [
            "", "%", "%4", "a%", "41", "x41", "%/0", "%0/", "%:0", "%0:", "%@0", "%0@", "%G0", "%0G", "%`0", "%0`", "%g0", "%0g", "%+1", "% 1", "+41",
        ] {
            assert_eq!(decode(same.as_bytes()), same.as_bytes(), "{same}");
        }
    }

    /// A buffer that grew would have left a copy of the password behind, and
    /// would not end at just these sizes.
    #[test]
    fn what_holds_the_password_has_its_room_from_the_start() {
        assert_eq!(encode(&[b'/'; 100]).capacity(), 300);
        assert_eq!(decode(&[b'x'; 100]).capacity(), 100);
        assert_eq!(read_back("room", &[b'x'; MAX]).unwrap().0.capacity(), MAX + 1);
    }

    #[test]
    fn the_password_goes_in_encoded_behind_the_user_name() {
        // autorewritten
        for (url, pw, whole) in [
            (
                "rest:https://m@nas.local:8000/lovelace",
                "p@s/s: 100%\u{e9}".as_bytes(),
                "rest:https://m:p%40s%2Fs%3A%20100%25%C3%A9@nas.local:8000/lovelace",
            ),
            (" rest:http://m%40x@[fd00::5]:80/a://b/\u{a0}\n", b"%41\xff ", "rest:http://m%40x:%2541%FF%20@[fd00::5]:80/a://b/"),
            ("rest:http://m@nas/x", b"", "rest:http://m:@nas/x"),
        ] {
            assert_eq!(with_password(url, pw).as_deref(), Some(whole));
        }
        for none in ["rest:https://nas.local/lovelace", "rest:https://m:pw@nas.local/lovelace", "sftp://m@nas.local/lovelace"] {
            assert_eq!(with_password(none, b"x"), None, "{none}");
        }
        // The longest there is: a password `Secret` has no more room for, in the longest address.
        let longest = format!("{:x<256}", "rest:http://m@nas/");
        assert_eq!(with_password(&longest, &[b'/'; 2000]).unwrap().len(), 256 + 1 + 3 * 1024);
        assert_eq!(with_password(&format!("{longest}x"), b"x"), None);
    }

    #[test]
    fn a_file_is_read_as_it_is_up_to_4096_bytes() {
        // autorewritten
        assert_eq!(FILE, "repo-url");
        let text = " no address: \u{e9} \r\n";
        let a = read_back("text", text.as_bytes()).unwrap();
        assert_eq!(a.bytes(), text.as_bytes());
        assert_eq!(a.vars(), ("RUSTIC_REPOSITORY", " no address: \u{e9}"));
        assert_eq!(read_back("empty", b"").unwrap().bytes(), b"");

        let long = "x".repeat(MAX - 1) + "yz";
        assert_eq!(read_back("long", long.as_bytes()).unwrap().bytes(), &long.as_bytes()[..4096]);

        // The second: a character the limit cuts in two.
        for (name, bytes) in [("bytes", b"rest:\xff".to_vec()), ("cut", ("x".repeat(MAX - 1) + "\u{e9}").into_bytes())] {
            let e = read_back(name, &bytes).err().unwrap();
            assert_eq!((e.kind(), e.to_string()), (ErrorKind::Other, "not an address".to_string()), "{name}");
        }
        assert_eq!(Address::read(&scratch("missing")).err().unwrap().kind(), ErrorKind::NotFound);
        assert!(Address::read(&std::env::temp_dir()).is_err(), "a folder");
        assert_eq!(Address(b"\xff".to_vec()).vars().1, "");
    }

    #[test]
    fn a_pipe_is_read_to_its_end() {
        // autorewritten
        let pipe = scratch("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        // Each end on a thread of its own, not waited for: neither can hang the test.
        let (tell, told) = std::sync::mpsc::channel();
        let (from, to) = (pipe.clone(), pipe.clone());
        std::thread::spawn(move || tell.send(Address::read(&from)));
        std::thread::spawn(move || {
            let mut to = std::fs::File::options().write(true).open(to).unwrap();
            for piece in ["rest:http://m:p", "w@nas/x"] {
                let _ = std::io::Write::write_all(&mut to, piece.as_bytes());
                // Time for the reader to take this piece by itself.
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let read = told.recv_timeout(Duration::from_secs(10));
        std::fs::remove_file(&pipe).unwrap();
        assert_eq!(read.unwrap().unwrap().bytes(), b"rest:http://m:pw@nas/x");
    }

    #[test]
    fn the_password_comes_out_of_what_is_said_in_each_form() {
        // autorewritten
        for (address, said, want) in [
            // As the address has it, encoded anew, and raw.
            (
                "rest:https://m:%c3%a9%2f%41@nas:80/x\n",
                "%c3%a9%2f%41,%C3%A9%2FA,\u{e9}/A,%c3%a9%2FA,m@nas",
                "REDACTED,REDACTED,REDACTED,%c3%a9%2FA,m@nas",
            ),
            // Where it is in the address.
            ("a://b:c@d:e@f", "c@d:e c@d e", "REDACTED c@d e"),
            ("a://m:pw-one@h/x:pw-two@y", "pw-one pw-two", "REDACTED pw-two"),
            ("a://m:pw://n:pw@h", "pw n:pw", "pw n:pw"),
            // None there.
            ("m:pw@h/x", "m:pw@h/x", "m:pw@h/x"),
            ("a://h/m:pw@x", "m:pw@x", "m:pw@x"),
            ("a://pw@h/x", "pw", "pw"),
            ("a://m:@h/x", "m:@h", "m:@h"),
            // One character is a password too.
            ("a://m:#@h/x", "#a%23", "REDACTEDaREDACTED"),
            // Next to each other, overlapping, cut short.
            ("a://m:abcabcab@h/x", "abcabcababcabcab abcabcabcab abcabca", "REDACTEDREDACTED REDACTEDcab abcabca"),
            ("a://m:secret-word@h/x", "", ""),
            // The longest form goes first: raw first would leave `REDACTED5%32`.
            ("a://m:%25%32@h/x", "%25%32 %252 %2 %250", "REDACTED REDACTED REDACTED REDACTED50"),
            ("a://m:p%2@h/x", "p%252 p%2", "REDACTED REDACTED"),
            // Of two as long, the address's own goes first.
            ("a://m:A@%41@h/x", "A%40A@%41", "A%40REDACTED"),
            // A pass for each form, the equal ones too, over what the last one wrote.
            ("a://m:RED@h/x", "RED", "REDACTEDACTEDACTED"),
            ("a://m:%45@h/x", "E", "RREDACTEDDACTREDACTEDD"),
        ] {
            let out = Address(address.as_bytes().to_vec()).scrub(said.as_bytes());
            assert_eq!(String::from_utf8(out).unwrap(), want, "{address}: {said}");
        }
        assert_eq!(Address(b"a://m:pw@h/\xff".to_vec()).scrub(b"pw \xff"), b"pw \xff", "no address at all");
        assert_eq!(Address(b"a://m:%ff%00pass@h/x".to_vec()).scrub(b"\xfe\xff\0pass\xfe"), b"\xfeREDACTED\xfe", "any bytes");
        // However long the text is.
        let long = "x".repeat(70_000);
        assert_eq!(Address(b"a://m:pw@h/x".to_vec()).scrub(format!("{long}pw").as_bytes()), format!("{long}REDACTED").as_bytes());
    }
}
