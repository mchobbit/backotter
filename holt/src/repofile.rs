//! `--repo-file FILE`: a rest-server's repository whose address holds a
//! login, for load, luks-headers and snapshot-layout
//! (docs/design/bko-backup.md, "Secrets", build step BB12).
//!
//! FILE is one line, `rest:http[s]://USER:PASSWORD@HOST[:PORT]/PATH`, the
//! password percent-encoded, in a regular file only bko-holt's own user may
//! read (0600).  `--repo` refuses such an address, since a command line is
//! anyone's to read (`ps`); here only FILE's path is ever in an argument, a
//! plan, an event, a log or a record.
//!
//! - In: a step that runs the archiver has `BKO_REPO_FILE=FILE` among its
//!   variables (`args`).  bko-holt reads FILE as it starts the process
//!   (`for_env`) and hands the address over in the process's own
//!   environment (`Address::set`): `RUSTIC_REPOSITORY`, which rustic-bko
//!   reads, and `RESTIC_REPOSITORY`, restic-bko's.
//! - Out: what the archiver writes on standard error, and on standard output
//!   where that is logged, loses the login's password, in every form it
//!   could have (`Address::scrub`), before a log or a message has it.
//!
//! Only an address whose password `url_password` finds is taken
//! (`rest_address`): one with a raw '/' in it, say, would be quoted whole by
//! the archiver as an address it can't read.
//!
//! The address is bko-holt's own input: nothing of it goes into the
//! restored system.

use std::path::Path;
use std::process::Command;

/// The variable of an archiver step that names FILE.  A path, never the
/// address: a step's variables are shown with it.
pub const ENV: &str = "BKO_REPO_FILE";

/// The variable rustic-bko reads the repository from.
const RUSTIC_VAR: &str = "RUSTIC_REPOSITORY";

/// The variable restic-bko reads the repository from.
const RESTIC_VAR: &str = "RESTIC_REPOSITORY";

/// The variable ARCHIVER, one of the two, reads the repository from.
pub fn given_to(archiver: &str) -> &'static str {
    if crate::load::rawvol::is_restic(archiver) {
        RESTIC_VAR
    } else {
        RUSTIC_VAR
    }
}

/// What stands for the repository in `Options::repo` and `Fetch::repo` with
/// `--repo-file`: that there is one, and where from.  Never given to an
/// archiver (`args`).
pub const STANDS_FOR: &str = "the rest-server repository --repo-file names";

/// An address with its login, wiped from memory when dropped; never shown
/// (`Debug` says what it is only).
pub struct Address(String);

impl Drop for Address {
    fn drop(&mut self) {
        crate::recovery::zeroize_string(&mut self.0);
    }
}

impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Address(..)")
    }
}

impl Address {
    /// The address given to the archiver CMD starts, in its environment:
    /// both archivers' variables, whichever it is.
    pub fn set(&self, cmd: &mut Command) {
        cmd.env(RUSTIC_VAR, &self.0).env(RESTIC_VAR, &self.0);
    }

    /// TEXT, what an archiver wrote, with the login's password as
    /// `REDACTED`: as the address holds it, decoded, and encoded again.
    pub fn scrub(&self, text: &[u8]) -> Vec<u8> {
        let mut forms = url_password(&self.0).map(forms).unwrap_or_default();
        let scrubbed = forms
            .iter()
            .fold(text.to_vec(), |text, form| redacted(&text, form.as_bytes()));
        forms.iter_mut().for_each(crate::recovery::zeroize_string);
        scrubbed
    }
}

/// Each form PASSWORD (not empty), as a URL holds it, may be written in; the
/// longest first, so that one that holds another goes whole.  None twice:
/// looked for again, a form could only match in the `REDACTED`s just
/// written, or across the edge of one (as a different, later form still may).
fn forms(password: &str) -> Vec<String> {
    let mut forms = vec![password.to_string()];
    if let Some(raw) = percent_decode(password) {
        forms.push(percent_encode(raw.as_bytes()));
        forms.push(raw);
    }
    forms.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    forms.dedup();
    forms
}

/// TEXT with every SECRET (not empty) as `REDACTED`.
fn redacted(mut text: &[u8], secret: &[u8]) -> Vec<u8> {
    // autorewritten
    let mut out = Vec::with_capacity(text.len());
    while let Some((&first, rest)) = text.split_first() {
        if let Some(after) = text.strip_prefix(secret) {
            out.extend_from_slice(b"REDACTED");
            text = after;
        } else {
            out.push(first);
            text = rest;
        }
    }
    out
}

/// BYTES percent-encoded for a URL's userinfo: every byte but RFC 3986's
/// unreserved characters as `%XX` (upper-case hex).
pub fn percent_encode(bytes: &[u8]) -> String {
    // autorewritten
    let digit = |value: u8| char::from(b"0123456789ABCDEF"[usize::from(value)]);
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(b));
            }
            _ => out.extend(['%', digit(b >> 4), digit(b & 15)]),
        }
    }
    out
}

/// S with each `%XX` decoded; None when one is cut short or not hex, or
/// the bytes aren't UTF-8 (rustic-bko would write them lossily: the
/// encoded form is the one to look for then).
pub fn percent_decode(s: &str) -> Option<String> {
    // autorewritten
    let digit = |b: u8| char::from(b).to_digit(16);
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let (high, low) = (digit(bytes.next()?)?, digit(bytes.next()?)?);
            u8::try_from(high * 16 + low).ok()?
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

/// The password of URL's login (`SCHEME://USER:PASSWORD@HOST/...`), as
/// the URL holds it; None without one, or with an empty one.
pub fn url_password(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let (authority, _) = rest.split_once('/').unwrap_or((rest, ""));
    let (userinfo, _) = authority.rsplit_once('@')?;
    let (_, password) = userinfo.split_once(':')?;
    (!password.is_empty()).then_some(password)
}

/// The parts of a rest-server's address that `rest_address` took.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RestAddress<'a> {
    /// The login, `USER[:PASSWORD]`, as the address holds it.
    pub login: Option<&'a str>,
    /// The server's name, or its IP address (an IPv6 one without its
    /// brackets).
    pub host: &'a str,
    /// Its port's digits.
    pub port: Option<&'a str>,
    /// What follows the server's name and port, without its first '/'.
    pub path: &'a str,
}

/// The parts of ADDRESS, `rest:http[s]://[USER[:PASSWORD]@]HOST[:PORT][/PATH]`,
/// a rest-server's whose login no reader takes for anything else: a URL
/// parser ends the server's part at the first '/', '?', '#' or '\\' (the url
/// crate's, rustic-bko's), so a password with one of them raw would be read
/// as a server's name, missed by `url_password` and quoted whole in
/// rustic-bko's error.  bko-backup's config and setup go by it too.
///
/// # Errors
///
/// What it holds that it may not (a noun phrase, which never quotes it).
pub fn rest_address(address: &str) -> Result<RestAddress<'_>, &'static str> {
    // autorewritten
    let rest = after_scheme(address).ok_or("no rest:http:// or rest:https:// address")?;
    if rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("more than one line, or white space (percent-encode it in a password)");
    }
    if rest.contains(['?', '#', '\\']) {
        return Err("a '?', '#' or '\\' (percent-encode it in a password)");
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if path.contains('@') {
        return Err("an '@' after the server's name (percent-encode a '/' in a password)");
    }
    let (login, server) = match authority.rsplit_once('@') {
        Some((login, server)) => (Some(login), server),
        None => (None, authority),
    };
    if let Some(login) = login {
        if login.is_empty() || login.starts_with(':') {
            return Err("a login without a user's name");
        }
        if !login_chars_ok(login) {
            return Err("a login with a character RFC 3986 doesn't allow raw (percent-encode it)");
        }
    }
    let (host, port) = host_and_port(server)?;
    Ok(RestAddress {
        login,
        host,
        port,
        path,
    })
}

/// What follows `rest:http://` or `rest:https://` in ADDRESS; None when it
/// starts with neither.
fn after_scheme(address: &str) -> Option<&str> {
    address
        .strip_prefix("rest:http://")
        .or_else(|| address.strip_prefix("rest:https://"))
}

/// Whether LOGIN (`USER[:PASSWORD]`) holds only what RFC 3986 allows in a
/// URL's userinfo raw: unreserved characters, sub-delims, ':' and
/// well-formed `%XX`.
fn login_chars_ok(login: &str) -> bool {
    // autorewritten
    let is_hex = |b: Option<u8>| b.is_some_and(|b| b.is_ascii_hexdigit());
    let mut bytes = login.bytes();
    while let Some(b) = bytes.next() {
        let ok = match b {
            b'%' => is_hex(bytes.next()) && is_hex(bytes.next()),
            _ => b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:".contains(&b),
        };
        if !ok {
            return false;
        }
    }
    true
}

/// The host and the port's digits of SERVER, `HOST[:PORT]`, an IPv6 HOST in
/// brackets; or what is wrong with it, as `rest_address` says it.
fn host_and_port(server: &str) -> Result<(&str, Option<&str>), &'static str> {
    // autorewritten
    if server.is_empty() || server.starts_with(':') {
        return Err("an address without a server's name");
    }
    // PORT with its colon, or nothing; only an IPv6 HOST, which ends at its
    // ']', can have anything else after it.
    let (host, port) = match server.strip_prefix('[') {
        Some(ipv6) => ipv6
            .split_once(']')
            .ok_or("an IPv6 address without its ']'")?,
        None => server.split_at(server.find(':').unwrap_or(server.len())),
    };
    if port.is_empty() {
        return Ok((host, None));
    }
    let digits = port
        .strip_prefix(':')
        .ok_or("more than a port after an IPv6 address")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err("a port that isn't a number");
    }
    Ok((host, Some(digits)))
}

/// Whether ADDRESS is a rest-server's, as FILE must hold it.  The reason (a
/// clause) never quotes it.
fn address_ok(address: &str) -> Result<(), String> {
    if after_scheme(address).is_none() {
        return Err("doesn't hold a rest-server's address (rest:http://... or rest:https://...); give any other repository with --repo".into());
    }
    match rest_address(address) {
        Ok(_) => Ok(()),
        Err(what) => Err(format!("holds {what}")),
    }
}

/// The most bytes FILE may have: more than this is no one address.
const MAX: u64 = 4096;

/// The address in the file at REAL, or why it can't be used (a clause that
/// follows the file's name; never what the file holds).  Opened once and
/// checked open, so no other file can take its place in between.
pub fn read(real: &Path) -> Result<Address, String> {
    // autorewritten
    use std::io::{Error, ErrorKind, Read};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let unreadable = |e: Error| format!("can't be read ({e})");
    if std::fs::symlink_metadata(real).is_ok_and(|m| m.is_symlink()) {
        return Err("is a symbolic link, which is refused".into());
    }
    // Not through a link, and without waiting: a FIFO put there would hold
    // the open for good.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(crate::sys::nofollow_nonblock().unwrap_or(0))
        .open(real)
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => "isn't there".into(),
            _ => unreadable(e),
        })?;

    let meta = file.metadata().map_err(unreadable)?;
    if !meta.is_file() {
        return Err("isn't a regular file".into());
    }
    let (owner, me) = (meta.uid(), crate::sys::euid());
    if owner != me {
        return Err(format!("is owned by uid {owner}, not bko-holt's {me}"));
    }
    let mode = meta.mode() & 0o7777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "has mode {mode:o}: it holds a login, so only its owner may read it (0600)"
        ));
    }
    if meta.len() > MAX {
        return Err(format!("is {} bytes, no one address", meta.len()));
    }

    // At its full size from the start: no regrowth leaves a copy behind.
    let mut text = Address(String::with_capacity(MAX as usize + 1));
    file.take(MAX + 1)
        .read_to_string(&mut text.0)
        .map_err(unreadable)?;
    let line = text.0.strip_suffix('\n').unwrap_or(&text.0);
    let line = line.strip_suffix('\r').unwrap_or(line);
    address_ok(line)?;
    Ok(Address(line.to_string()))
}

/// Why `--repo-file FILE` can't be used, or None: it is an absolute path,
/// and `read` takes it (at REAL, FILE as a `Sys` sees it).
pub fn unusable(file: &str, real: &Path) -> Option<String> {
    if !file.starts_with('/') {
        return Some("isn't an absolute path".into());
    }
    read(real).err()
}

/// The address for a process that runs with a step's variables ENV: None
/// without `--repo-file`'s among them.  The last one counts, as it does for
/// the process.
pub fn for_env(env: &[(String, String)]) -> Result<Option<Address>, String> {
    // autorewritten
    let Some((_, file)) = env.iter().rfind(|(name, _)| name == ENV) else {
        return Ok(None);
    };
    if !file.starts_with('/') {
        return Err(format!("--repo-file {file}: isn't an absolute path"));
    }
    match read(Path::new(file)) {
        Ok(address) => Ok(Some(address)),
        Err(why) => Err(format!("--repo-file {file}: it {why}")),
    }
}

/// What an archiver step's command line and variables name the repository
/// with: FLAG and REPO (`crate::sftp::archiver_repo`'s, with KEY); with
/// `--repo-file` (FILE), nothing on the command line and `ENV`.
pub fn args(
    archiver: &str,
    flag: &str,
    repo: &str,
    file: Option<&str>,
    key: Option<&str>,
) -> (Vec<String>, Vec<(String, String)>) {
    // autorewritten
    if let Some(file) = file {
        return (Vec::new(), vec![(ENV.to_string(), file.to_string())]);
    }
    let (repo, env) = crate::sftp::archiver_repo(archiver, repo, key);
    (vec![flag.to_string(), repo], env)
}

/// The repository luks-headers' and snapshot-layout's `--repo REPO` or
/// `--repo-file FILE` name (one of the two; WHAT it is for), as `Fetch`
/// has it, or why not.  Under --json (JSON) FILE is also in a private
/// directory, as load's key files are (holt-json.md, "Secrets" 4).
pub(crate) fn chosen(
    repo: Option<String>,
    file: Option<&str>,
    json: bool,
    what: &str,
) -> Result<String, String> {
    // autorewritten
    use crate::load::plan::{key_file_unsafe, repo_has_password};

    let file = match (repo, file) {
        (None, None) => return Err(format!("--repo REPO: the repository {what}")),
        (Some(_), Some(_)) => return Err("--repo and --repo-file: give one".into()),
        (Some(repo), None) if repo_has_password(&repo) => {
            return Err("--repo: the repository's URL holds a password; a rest-server's login goes in --repo-file FILE, never on the command line".into());
        }
        (Some(repo), None) => return Ok(repo),
        (None, Some(file)) => file,
    };
    if let Some(why) = unusable(file, Path::new(file)) {
        return Err(format!("--repo-file {file}: it {why}"));
    }
    if json && let Some((_, why)) = key_file_unsafe(&crate::sys::Sys::host(), file, false) {
        return Err(format!(
            "--repo-file {file}: {why}; under --json it must be a private file of bko-holt's own user"
        ));
    }
    Ok(STANDS_FOR.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt;

    /// An address whose login's password needs encoding, and that
    /// password's forms.
    pub(crate) const ADDRESS: &str = "rest:http://bko:s3%40cr%2fet@nas.local:8000/m";
    pub(crate) const PASSWORD: [&str; 3] = ["s3%40cr%2fet", "s3%40cr%2Fet", "s3@cr/et"];

    /// FILE's path in D, holding TEXT, with MODE.
    pub(crate) fn file(d: &TempDir, name: &str, text: &str, mode: u32) -> String {
        let p = d.path().join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p.display().to_string()
    }

    #[test]
    fn a_private_file_with_one_address() {
        let d = TempDir::new("repofile-read");
        let ok = file(&d, "ok", &format!("{ADDRESS}\n"), 0o600);
        let a = read(Path::new(&ok)).unwrap();
        assert_eq!(a.0, ADDRESS);
        assert_eq!(format!("{a:?}"), "Address(..)");
        // No login, and an owner-only read: fine too.
        let plain = file(&d, "plain", "rest:https://nas/m", 0o400);
        assert_eq!(read(Path::new(&plain)).unwrap().0, "rest:https://nas/m");
        let why = |text: &str, mode: u32| {
            let e = read(Path::new(&file(&d, "bad", text, mode))).unwrap_err();
            assert!(!PASSWORD.iter().any(|p| e.contains(p)), "{e}");
            std::fs::remove_file(d.path().join("bad")).unwrap();
            e
        };
        assert!(why(ADDRESS, 0o640).contains("mode 640"));
        assert!(why(ADDRESS, 0o604).contains("mode 604"));
        assert!(why("", 0o600).contains("rest-server's address"));
        for other in ["/srv/s3@cr/et", "sftp://u:s3%40cr%2fet@h/x", "s3@cr/et"] {
            assert!(why(other, 0o600).contains("--repo"), "{other}");
        }
        assert!(why(&format!("{ADDRESS}\n{ADDRESS}\n"), 0o600).contains("one line"));
        assert!(why("rest:http://u:s3@cr et@h/x", 0o600).contains("white space"));
        assert!(why("rest:http://u:s3%40cr%2fet@/x", 0o600).contains("server's name"));
        // A password with a character that ends the server's part, raw, is
        // missed by `url_password`, so it would be in what rustic-bko says
        // of an address it can't read: never taken.
        for (bad, say) in [
            ("rest:http://u:s3/hush@nas/m", "after the server's name"),
            ("rest:http://u:8000/hush@nas/m", "after the server's name"),
            ("rest:http://u:s3?hush@nas/m", "'?'"),
            ("rest:http://u:s3#hush@nas/m", "'?'"),
            ("rest:http://u:s3\\hush@nas/m", "'?'"),
            ("rest:http://u:s3/hush", "port"),
            ("rest:http://u:hush@nas:80x/m", "port"),
            ("rest:http://u:hush@nas:/m", "port"),
            ("rest:http://u:hush@[::1/m", "IPv6"),
            ("rest:http://u:hush@[::1]x/m", "IPv6"),
            ("rest:http://u:hu@sh@nas/m", "RFC 3986"),
            ("rest:http://u:hush%4@nas/m", "RFC 3986"),
            ("rest:http://u:hush\"@nas/m", "RFC 3986"),
            ("rest:http://:hush@nas/m", "user's name"),
        ] {
            let e = why(bad, 0o600);
            assert!(e.contains(say), "{bad}: {e}");
            for p in ["hush", "s3", "nas", "hu@"] {
                assert!(!e.contains(p), "{bad}: {e}");
            }
        }
        for good in [
            "rest:http://u:p%2Fs%3fs!$&'()*+,;=~@nas:8000/m",
            "rest:https://u:hush@[::1]:8000",
            "rest:https://u@nas/",
        ] {
            assert_eq!(address_ok(good), Ok(()), "{good}");
            assert_eq!(url_password(good).is_some(), good.contains("u:"), "{good}");
        }
        assert!(why(&format!("{ADDRESS}{}", "x".repeat(5000)), 0o600).contains("no one address"));
        assert_eq!(read(&d.path().join("none")).unwrap_err(), "isn't there");
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&ok, &link).unwrap();
        assert!(read(&link).unwrap_err().contains("symbolic link"));
        assert!(read(d.path()).unwrap_err().contains("regular file"));
        assert!(unusable("k", Path::new(&ok)).unwrap().contains("absolute"));
        assert_eq!(unusable(&ok, Path::new(&ok)), None);
    }

    #[test]
    fn given_in_the_environment_only() {
        let d = TempDir::new("repofile-env");
        let f = file(&d, "url", ADDRESS, 0o600);
        let (argv, env) = args("rustic-bko", "--repository", STANDS_FOR, Some(&f), None);
        assert_eq!(
            (argv, env.clone()),
            (vec![], vec![(ENV.to_string(), f.clone())])
        );
        assert_eq!(
            args("rustic-bko", "--repository", "/srv/r", None, None),
            (
                vec!["--repository".to_string(), "/srv/r".to_string()],
                vec![]
            )
        );
        assert!(for_env(&[]).unwrap().is_none());
        let mut c = Command::new("sh");
        c.args([
            "-c",
            r#"printf '%s\n%s\n' "$RUSTIC_REPOSITORY" "$RESTIC_REPOSITORY""#,
        ]);
        for_env(&env).unwrap().unwrap().set(&mut c);
        assert!(!format!("{:?}", c.get_args()).contains("nas.local"));
        let out = String::from_utf8(c.output().unwrap().stdout).unwrap();
        assert_eq!(out, format!("{ADDRESS}\n{ADDRESS}\n"));
        let e = for_env(&[(ENV.to_string(), "/nowhere/url".into())]).unwrap_err();
        assert_eq!(e, "--repo-file /nowhere/url: it isn't there");
        assert!(for_env(&[(ENV.to_string(), "url".into())]).is_err());
    }

    #[test]
    fn every_form_of_the_password_goes() {
        let a = Address(ADDRESS.to_string());
        for p in PASSWORD {
            let out = a.scrub(format!("at {p}, {p}\u{e9}\n").as_bytes());
            assert_eq!(
                String::from_utf8(out).unwrap(),
                "at REDACTED, REDACTED\u{e9}\n"
            );
        }
        assert_eq!(a.scrub(b"\xff nothing"), b"\xff nothing");
        // No password: nothing to look for.
        let none = Address("rest:http://u:@nas/r".into());
        assert_eq!(none.scrub(b"u nas"), b"u nas");
    }

    #[test]
    fn percent_encoding() {
        assert_eq!(percent_encode(b"a-Z_0.9~"), "a-Z_0.9~");
        assert_eq!(percent_encode(b"p@ss w/rd:%"), "p%40ss%20w%2Frd%3A%25");
        assert_eq!(percent_decode("p%40ss%2fx").as_deref(), Some("p@ss/x"));
        for bad in ["bad%4", "bad%zz", "bad%+1", "%ff"] {
            assert_eq!(percent_decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn one_of_repo_and_repo_file() {
        let d = TempDir::new("repofile-chosen");
        let f = file(&d, "url", ADDRESS, 0o600);
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let c =
            |r: Option<&str>, f: Option<&str>, json| chosen(r.map(String::from), f, json, "it is");
        assert_eq!(c(Some("/r"), None, true).as_deref(), Ok("/r"));
        assert_eq!(c(None, Some(&f), true).as_deref(), Ok(STANDS_FOR));
        assert!(c(None, None, false).unwrap_err().contains("--repo REPO"));
        assert!(
            c(Some("/r"), Some(&f), false)
                .unwrap_err()
                .contains("give one")
        );
        let e = c(Some(ADDRESS), None, false).unwrap_err();
        assert!(e.contains("--repo-file") && !e.contains("s3"), "{e}");
        // In a directory others may enter: text mode only.
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(c(None, Some(&f), false).is_ok());
        assert!(
            c(None, Some(&f), true)
                .unwrap_err()
                .contains("directory of mode")
        );
    }
}
