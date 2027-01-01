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
//!   where that is logged, loses the login's password, whichever of its
//!   characters are percent-encoded (`Address::scrub`), before a log or a
//!   message has it.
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
    /// `REDACTED`, whichever of its characters are percent-encoded there.
    pub fn scrub(&self, text: &[u8]) -> Vec<u8> {
        match url_password(&self.0) {
            Some(password) => redacted(text, password.as_bytes()),
            None => text.to_vec(),
        }
    }
}

/// TEXT with every PASSWORD (`password_len`) as `REDACTED`, which isn't
/// looked at again.  One that begins inside another goes with it: what is
/// left of it would tell how the password ends.
fn redacted(text: &[u8], password: &[u8]) -> Vec<u8> {
    // autorewritten
    let mut out = Vec::with_capacity(text.len());
    let mut ends = Vec::new();
    let mut end_of = |from: usize| Some(from + password_len(&text[from..], password, &mut ends)?);
    let mut at = 0;
    while at < text.len() {
        let Some(mut end) = end_of(at) else {
            out.push(text[at]);
            at += 1;
            continue;
        };
        out.extend_from_slice(b"REDACTED");
        // Of those that begin inside, the last mostly ends last, so it is
        // tried first.  None is longer than all of PASSWORD encoded.
        while let Some(further) = (at + 1..end)
            .rev()
            .take(3 * password.len())
            .find_map(|from| end_of(from).filter(|&e| e > end))
        {
            end = further;
        }
        at = end;
    }
    out
}

/// How much of the start of TEXT is PASSWORD (not empty, as a URL holds it),
/// each byte as itself or as `%XX`, in either case of hex: any program may
/// encode others than the URL does.  The most there can be, as a password
/// with a '%' in it may end at more than one place: `%25` is a '%' encoded,
/// or one as itself and "25".  None when TEXT doesn't start with it.
///
/// ENDS is room to work in, kept from call to call for speed.
fn password_len(text: &[u8], mut password: &[u8], ends: &mut Vec<usize>) -> Option<usize> {
    // autorewritten
    ends.clear();
    ends.push(0);
    while let Some(&first) = password.first() {
        let (byte, width) = escaped(password).map_or((first, 1), |byte| (byte, 3));
        password = &password[width..];
        // From each place the bytes so far may end at, those this one may.
        // They stay in order, so the same place twice is side by side.
        let before = ends.len();
        for i in 0..before {
            let rest = &text[ends[i]..];
            if rest.first() == Some(&byte) {
                ends.push(ends[i] + 1);
            }
            if escaped(rest) == Some(byte) {
                ends.push(ends[i] + 3);
            }
        }
        ends.drain(..before);
        ends.dedup();
        if ends.is_empty() {
            return None;
        }
    }
    ends.last().copied()
}

/// The byte that a `%XX` at the start of BYTES stands for; None without one.
fn escaped(bytes: &[u8]) -> Option<u8> {
    let [b'%', high, low, ..] = bytes else {
        return None;
    };
    let digit = |b: u8| char::from(b).to_digit(16);
    u8::try_from(digit(*high)? * 16 + digit(*low)?).ok()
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
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    /// An address whose login's password needs encoding, and that
    /// password's forms.
    pub(crate) const ADDRESS: &str = "rest:http://bko:s3%40cr%2fet@nas.local:8000/m";
    pub(crate) const PASSWORD: [&str; 3] = ["s3%40cr%2fet", "s3%40cr%2Fet", "s3@cr/et"];

    /// What `rest_address` says is wrong, in the order it looks.
    const NO_SCHEME: &str = "no rest:http:// or rest:https:// address";
    const BLANK: &str = "more than one line, or white space (percent-encode it in a password)";
    const DELIMITER: &str = "a '?', '#' or '\\' (percent-encode it in a password)";
    const AT_IN_PATH: &str = "an '@' after the server's name (percent-encode a '/' in a password)";
    const NO_USER: &str = "a login without a user's name";
    const RAW_IN_LOGIN: &str =
        "a login with a character RFC 3986 doesn't allow raw (percent-encode it)";
    const NO_HOST: &str = "an address without a server's name";
    const NO_BRACKET: &str = "an IPv6 address without its ']'";
    const AFTER_BRACKET: &str = "more than a port after an IPv6 address";
    const BAD_PORT: &str = "a port that isn't a number";

    /// What `address_ok` says of anything but a rest-server's address.
    const NOT_REST: &str = "doesn't hold a rest-server's address (rest:http://... or rest:https://...); give any other repository with --repo";

    /// FILE's path in D, holding TEXT, with MODE.
    pub(crate) fn file(d: &TempDir, name: &str, text: &str, mode: u32) -> String {
        let p = d.path().join(name);
        std::fs::write(&p, text).unwrap();
        chmod(&p, mode);
        p.display().to_string()
    }

    fn chmod(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// What `read` makes of a new file that holds TEXT, with MODE.
    fn read_new(text: &str, mode: u32) -> Result<String, String> {
        let d = TempDir::new("repofile-read");
        read(Path::new(&file(&d, "url", text, mode))).map(|a| a.0.clone())
    }

    /// A step's variables: `ENV` once for each of FILES, among others.
    fn step_env(files: &[&str]) -> Vec<(String, String)> {
        let var = |name: &str, value: &str| (name.to_string(), value.to_string());
        let mut env = vec![var("PATH", "/bin")];
        env.extend(files.iter().map(|f| var(ENV, f)));
        env.push(var("BKO_REPO_FILE2", "/nowhere/other"));
        env
    }

    #[test]
    fn each_archiver_has_its_variable() {
        assert_eq!(ENV, "BKO_REPO_FILE");
        assert_eq!(STANDS_FOR, "the rest-server repository --repo-file names");
        for (archiver, var) in [
            ("rustic-bko", "RUSTIC_REPOSITORY"),
            ("/opt/restic/rustic", "RUSTIC_REPOSITORY"),
            ("restic-bko", "RESTIC_REPOSITORY"),
            ("/opt/rustic/restic", "RESTIC_REPOSITORY"),
        ] {
            assert_eq!(given_to(archiver), var, "{archiver}");
        }
    }

    #[test]
    fn set_gives_it_in_the_environment_only() {
        let mut c = Command::new("true");
        Address(ADDRESS.into()).set(&mut c);
        assert_eq!(c.get_args().count(), 0);
        let mut vars: Vec<_> = c.get_envs().collect();
        vars.sort_unstable();
        let address = Some(ADDRESS.as_ref());
        assert_eq!(
            vars,
            [
                ("RESTIC_REPOSITORY".as_ref(), address),
                ("RUSTIC_REPOSITORY".as_ref(), address)
            ]
        );
    }

    #[test]
    fn debug_never_shows_it() {
        let a = Address(ADDRESS.into());
        assert_eq!(format!("{a:?} {a:#?}"), "Address(..) Address(..)");
    }

    /// Looks at the memory the address was in.  Another thread may have it
    /// by then, but never writes this password there.
    #[cfg(target_os = "linux")]
    #[test]
    fn wiped_when_dropped() {
        use std::os::unix::fs::FileExt;
        let Ok(memory) = std::fs::File::open("/proc/self/mem") else {
            return; // Not every sandbox lets a process read it.
        };
        let a = Address(format!("rest:http://u:{}@nas/m", "wipe-me".repeat(50)));
        let at = a.0.as_ptr().addr() as u64;
        let mut now = vec![0; a.0.len()];
        let mut is_there = || {
            memory.read_exact_at(&mut now, at).is_ok() && now.windows(7).any(|w| w == b"wipe-me")
        };
        assert!(is_there());
        drop(a);
        assert!(!is_there());
    }

    #[test]
    fn every_form_of_the_password_goes() {
        for p in PASSWORD {
            let text = format!("{p}{p} at {p}, s3%40{p}\u{e9}\n{p}");
            assert_eq!(
                String::from_utf8(Address(ADDRESS.into()).scrub(text.as_bytes())).unwrap(),
                "REDACTEDREDACTED at REDACTED, s3%40REDACTED\u{e9}\nREDACTED"
            );
        }
        for (login, text, scrubbed) in [
            ("u:hush", "", ""),
            ("u:hush", "u hus HUSH ush", "u hus HUSH ush"),
            // The one that begins inside another goes with it.
            (
                "u:hush",
                "hushushushu hushhush",
                "REDACTEDu REDACTEDREDACTED",
            ),
            ("u:A@%41", "A%40A@%41", "REDACTED"),
            // Also one that begins further from the end than PASSWORD is long.
            ("u:abab", "%61%62%61%62ab", "REDACTED"),
            ("u:a:b@c", "u a:b b@c a:b@c", "u a:b b@c REDACTED"),
            // Any of it encoded, in either case of hex.
            (
                "u:p%21%3bx",
                "p!%3Bx,p!%3bx,p%21;x,%70!;%78,p!%3x",
                "REDACTED,REDACTED,REDACTED,REDACTED,p!%3x",
            ),
            ("u:%61b", "%61b ab %61", "REDACTED REDACTED %61"),
            // A '%' in it: the most that can be the password goes.
            ("u:%25", "%25 %", "REDACTED REDACTED"),
            (
                "u:%2525",
                "%25 %2525 %%325 %255",
                "REDACTED REDACTED REDACTED REDACTED5",
            ),
            (
                "u:%25%25",
                "%25%25 %%25 %25% %%",
                "REDACTED REDACTED REDACTED REDACTED",
            ),
            (
                "u:%2541",
                "%41 %2541 %25%34%31 A",
                "REDACTED REDACTED REDACTED A",
            ),
            // What was written isn't looked at again, nor what is over its edge.
            ("u:E", "E", "REDACTED"),
            ("u:%45", "%45 E", "REDACTED REDACTED"),
            ("u:RED", "RED%52ED", "REDACTEDREDACTED"),
            ("u:D!", "D!!", "REDACTED!"),
            // No text, or not encoded right.
            (
                "u:hush%ff",
                "hush%ff hush%FF hush",
                "REDACTED REDACTED hush",
            ),
            (
                "u:hush%4",
                "hush%4 hush%254 hush%",
                "REDACTED REDACTED hush%",
            ),
            ("u:%%41", "%%41 %A %25a", "REDACTED REDACTED %25a"),
            // No password.
            ("u:", "u: nas", "u: nas"),
            ("u", "u nas", "u nas"),
        ] {
            let a = Address(format!("rest:http://{login}@nas/m"));
            let out = a.scrub(text.as_bytes());
            assert_eq!(String::from_utf8(out).unwrap(), scrubbed, "{login}: {text}");
        }
        let not_utf8 = Address(ADDRESS.into()).scrub(b"\xff s3@cr/et \xfe");
        assert_eq!(not_utf8, b"\xff REDACTED \xfe");
    }

    #[test]
    fn percent_encoding() {
        for b in 0..=u8::MAX {
            let c = char::from(b);
            let encoded = if c.is_ascii_alphanumeric() || "-._~".contains(c) {
                c.to_string()
            } else {
                format!("%{b:02X}")
            };
            assert_eq!(percent_encode(&[b]), encoded);
            let decoded = c.is_ascii().then(|| c.to_string());
            assert_eq!(percent_decode(&format!("%{b:02X}")), decoded, "{b}");
            assert_eq!(percent_decode(&format!("%{b:02x}")), decoded, "{b}");
        }
        assert_eq!(percent_encode(b""), "");
        assert_eq!(percent_encode(b"p@ss w/rd:%"), "p%40ss%20w%2Frd%3A%25");
        for (encoded, raw) in [
            ("", ""),
            ("p%40ss%2fx", "p@ss/x"),
            ("+ \u{e9}%C3%a9", "+ \u{e9}\u{e9}"),
            ("%2541", "%41"),
        ] {
            assert_eq!(percent_decode(encoded).as_deref(), Some(raw), "{encoded}");
        }
        for bad in [
            "%", "x%4", "x%zz", "%4g", "%g4", "%+1", "%-1", "% 1", "%%41", "%4\u{e9}", "%C3",
            "%C3x", "%ff",
        ] {
            assert_eq!(percent_decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn password_of_a_url() {
        for (url, password) in [
            (ADDRESS, Some("s3%40cr%2fet")),
            ("rest:https://u:hush@nas", Some("hush")),
            ("sftp://:hush@nas/m", Some("hush")),
            ("rest:http://u:a:b@nas/m", Some("a:b")),
            ("rest:http://u:a@b@nas/m", Some("a@b")),
            ("rest:http://u:a?b@nas/m://v:c@d", Some("a?b")),
            ("rest:http://u:@nas/m", None),
            ("rest:http://u@nas:80/m", None),
            ("rest:http://nas:80/m", None),
            ("rest:http://nas/u:hush@m", None),
            ("rest:http://nas/u:hush@m/n", None),
            ("rest:u:hush@nas/m", None),
            ("", None),
        ] {
            assert_eq!(url_password(url), password, "{url}");
        }
    }

    #[test]
    fn parts_of_an_address() {
        for (address, login, host, port, path) in [
            ("http://nas", None, "nas", None, ""),
            ("https://u@nas/", Some("u"), "nas", None, ""),
            ("http://u:@nas//m/", Some("u:"), "nas", None, "/m/"),
            ("https://u:p@n:0/m:1", Some("u:p"), "n", Some("0"), "m:1"),
            ("http://nas:123456/[m]", None, "nas", Some("123456"), "[m]"),
            ("https://[::1]/m", None, "::1", None, "m"),
            ("http://u:p@[::1]:80", Some("u:p"), "::1", Some("80"), ""),
            ("http://[]", None, "", None, ""),
            ("http://n\u{e9}/\"%", None, "n\u{e9}", None, "\"%"),
            ("http://u:%2F%fa9@n", Some("u:%2F%fa9"), "n", None, ""),
        ] {
            let address = format!("rest:{address}");
            let parts = rest_address(&address).map(|a| (a.login, a.host, a.port, a.path));
            assert_eq!(parts, Ok((login, host, port, path)), "{address}");
            assert_eq!(address_ok(&address), Ok(()), "{address}");
        }
    }

    #[test]
    fn what_is_wrong_with_an_address() {
        for (address, wrong) in [
            ("", NO_SCHEME),
            ("rest:http:/nas/m", NO_SCHEME),
            ("rest:HTTP://nas/m", NO_SCHEME),
            ("rest:ftp://nas/m", NO_SCHEME),
            (" rest:http://nas/m", NO_SCHEME),
            ("http://u:hush ?@nas/m", NO_SCHEME),
            ("rest:http://nas/m\n", BLANK),
            ("rest:http://nas/m\u{a0}", BLANK),
            ("rest:http://nas/m\u{85}", BLANK),
            ("rest:http://nas/m\u{80}", BLANK),
            ("rest:http://nas/m\u{2028}", BLANK),
            ("rest:http://nas/m? x", BLANK),
            ("rest:http://u:hush/@nas?", DELIMITER),
            ("rest:http://nas/m#", DELIMITER),
            ("rest:http://nas\\m", DELIMITER),
            ("rest:http://u:8000/hush@nas/m", AT_IN_PATH),
            ("rest:http://:hush@/m@", AT_IN_PATH),
            ("rest:http://@nas/m", NO_USER),
            ("rest:http://:hush\"@/m", NO_USER),
            ("rest:http://\u{e9}@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%4@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%4g@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%g4@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%%41@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:%41%zz@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%41\"@nas/m", RAW_IN_LOGIN),
            ("rest:http://u:hush%@/m", RAW_IN_LOGIN),
            ("rest:http://", NO_HOST),
            ("rest:http://u:hush@/m", NO_HOST),
            ("rest:http://:80x/m", NO_HOST),
            ("rest:http://[::1:80x/m", NO_BRACKET),
            ("rest:http://[::1]80/m", AFTER_BRACKET),
            ("rest:http://[::1]x:80x/m", AFTER_BRACKET),
            ("rest:http://[::1]:/m", BAD_PORT),
            ("rest:http://[::1]:80x/m", BAD_PORT),
            ("rest:http://[::1]:80]/m", BAD_PORT),
            ("rest:http://nas:/m", BAD_PORT),
            ("rest:http://nas:+80/m", BAD_PORT),
            ("rest:http://nas:8a/m", BAD_PORT),
            ("rest:http://nas:80:81/m", BAD_PORT),
            ("rest:http://nas::80/m", BAD_PORT),
            ("rest:http://nas:\u{664}/m", BAD_PORT),
            ("rest:http://u:hush", BAD_PORT),
        ] {
            assert_eq!(rest_address(address).err(), Some(wrong), "{address}");
            let clause = match wrong {
                NO_SCHEME => NOT_REST.to_string(),
                _ => format!("holds {wrong}"),
            };
            assert_eq!(address_ok(address), Err(clause), "{address}");
        }
    }

    /// Each ASCII character raw in a password: taken only when no reader
    /// ends the login there.
    #[test]
    fn raw_characters_in_a_password() {
        for c in (0..128).map(char::from) {
            let wrong = match c {
                '\0'..=' ' | '\x7f' => Some(BLANK),
                '?' | '#' | '\\' => Some(DELIMITER),
                '/' => Some(AT_IN_PATH),
                '%' | '@' | '"' | '<' | '>' | '[' | ']' | '^' | '`' | '{' | '|' | '}' => {
                    Some(RAW_IN_LOGIN)
                }
                _ => None,
            };
            let address = format!("rest:http://u:a{c}z@nas/m");
            assert_eq!(rest_address(&address).err(), wrong, "{c:?}");
        }
    }

    #[test]
    fn a_file_with_one_address() {
        for end in ["", "\n", "\r\n", "\r"] {
            let read = read_new(&format!("{ADDRESS}{end}"), 0o600);
            assert_eq!(read.as_deref(), Ok(ADDRESS), "{end:?}");
        }
        let holds_blank = format!("holds {BLANK}");
        for (text, why) in [
            (String::new(), NOT_REST),
            ("\n".into(), NOT_REST),
            ("s3@cr/et".into(), NOT_REST),
            ("sftp://u:s3%40cr%2fet@h/x".into(), NOT_REST),
            (format!("\n{ADDRESS}"), NOT_REST),
            (format!("{ADDRESS}\n\n"), &holds_blank),
            (format!("{ADDRESS}\r\r\n"), &holds_blank),
            (format!("{ADDRESS}\n{ADDRESS}\n"), &holds_blank),
            ("rest:http://u:s3@cr et@h/x".into(), &holds_blank),
        ] {
            let e = read_new(&text, 0o600).unwrap_err();
            assert_eq!(e, why, "{text:?}");
            assert!(!PASSWORD.iter().any(|p| e.contains(p)), "{e}");
        }
    }

    #[test]
    fn a_file_of_at_most_4096_bytes() {
        let longest = format!("{ADDRESS:x<4096}");
        assert_eq!(read_new(&longest, 0o600), Ok(longest.clone()));
        let too_long = Err("is 4097 bytes, no one address".to_string());
        assert_eq!(read_new(&format!("{longest}\n"), 0o600), too_long);
        assert_eq!(read_new(&" ".repeat(4097), 0o600), too_long);
    }

    #[test]
    fn a_file_only_its_owner_may_read() {
        for mode in [0o600, 0o400, 0o700, 0o4600] {
            assert_eq!(read_new(ADDRESS, mode).as_deref(), Ok(ADDRESS), "{mode:o}");
        }
        for mode in [0o601, 0o602, 0o604, 0o610, 0o620, 0o640, 0o4604] {
            let why = format!(
                "has mode {mode:o}: it holds a login, so only its owner may read it (0600)"
            );
            assert_eq!(read_new(ADDRESS, mode), Err(why.clone()));
            // Said before its size.
            assert_eq!(read_new(&"x".repeat(4097), mode), Err(why));
        }
        // Another user's, said before its mode (0644).  Run as root, the
        // tests have no such file at hand.
        let (other, me) = ("/etc/passwd", crate::sys::euid());
        let uid = std::fs::metadata(other).unwrap().uid();
        if uid != me {
            let why = format!("is owned by uid {uid}, not bko-holt's {me}");
            assert_eq!(read(Path::new(other)).unwrap_err(), why);
        }
    }

    #[test]
    fn a_path_that_is_no_such_file() {
        let d = TempDir::new("repofile-path");
        let ok = file(&d, "ok", ADDRESS, 0o600);
        let at = |name: &str| d.path().join(name);
        symlink(&ok, at("link")).unwrap();
        symlink("nowhere", at("dangling")).unwrap();
        std::fs::create_dir(at("dir")).unwrap();
        std::fs::write(at("latin1"), b"rest:http://u:hush\xe9@nas/m").unwrap();
        chmod(&at("latin1"), 0o600);
        let not_a_directory = std::io::Error::from_raw_os_error(20);
        for (name, why) in [
            ("none", "isn't there"),
            ("link", "is a symbolic link, which is refused"),
            ("dangling", "is a symbolic link, which is refused"),
            ("dir", "isn't a regular file"),
            ("ok/x", &format!("can't be read ({not_a_directory})")),
            (
                "latin1",
                "can't be read (stream did not contain valid UTF-8)",
            ),
        ] {
            assert_eq!(read(&at(name)).unwrap_err(), why, "{name}");
        }
        // Its kind is told before its owner.
        assert_eq!(read(Path::new("/")).unwrap_err(), "isn't a regular file");
        // A link on the way there is fine.
        symlink(d.path(), at("up")).unwrap();
        assert_eq!(read(&at("up/ok")).unwrap().0, ADDRESS);
    }

    #[test]
    fn a_fifo_is_not_waited_for() {
        let d = TempDir::new("repofile-fifo");
        let fifo = d.path().join("fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(read(&fifo).unwrap_err()));
        // Waits this long only for a `read` that hangs.
        let why = rx.recv_timeout(std::time::Duration::from_secs(120));
        assert_eq!(why.as_deref(), Ok("isn't a regular file"));
    }

    #[test]
    fn unusable_says_why() {
        let d = TempDir::new("repofile-unusable");
        let ok = file(&d, "ok", ADDRESS, 0o600);
        let none = d.path().join("none");
        for (name, real, why) in [
            // Read at REAL, whatever FILE is.
            ("/nowhere/url", Path::new(&ok), None),
            (&ok, &none, Some("isn't there")),
            ("url", Path::new(&ok), Some("isn't an absolute path")),
            ("", &none, Some("isn't an absolute path")),
        ] {
            assert_eq!(unusable(name, real).as_deref(), why, "{name}");
        }
    }

    #[test]
    fn a_steps_variables_name_the_file() {
        let d = TempDir::new("repofile-env");
        let ok = file(&d, "ok", ADDRESS, 0o600);
        let open = file(&d, "open", ADDRESS, 0o644);
        assert!(for_env(&[]).unwrap().is_none());
        assert!(for_env(&step_env(&[])).unwrap().is_none());
        // The last one counts.
        for files in [&[ok.as_str()][..], &["/nowhere/url", &ok]] {
            let address = for_env(&step_env(files)).unwrap().unwrap();
            assert_eq!(address.0, ADDRESS);
        }
        for (files, why) in [
            (
                &[ok.as_str(), "/nowhere/url"][..],
                "--repo-file /nowhere/url: it isn't there",
            ),
            (&["url"], "--repo-file url: isn't an absolute path"),
            (&[""], "--repo-file : isn't an absolute path"),
            (
                &[&open],
                &format!(
                    "--repo-file {open}: it has mode 644: it holds a login, so only its owner may read it (0600)"
                ),
            ),
        ] {
            assert_eq!(for_env(&step_env(files)).unwrap_err(), why);
        }
    }

    #[test]
    fn a_steps_arguments_never_name_the_file() {
        // FILE isn't looked at yet, and nothing else counts with it.
        for (repo, key) in [(STANDS_FOR, None), ("sftp://u@nas/m", Some("/key"))] {
            assert_eq!(
                args("rustic-bko", "--repository", repo, Some("/run/url"), key),
                (vec![], vec![(ENV.to_string(), "/run/url".to_string())])
            );
        }
        assert_eq!(
            args("restic-bko", "-r", "/srv/r", None, None),
            (vec!["-r".into(), "/srv/r".into()], vec![])
        );
        // An sftp repository is `archiver_repo`'s to say, KEY with it.
        let (sftp, key) = ("sftp://u@nas/m", Some("/key"));
        for archiver in ["rustic-bko", "restic-bko"] {
            let (repo, env) = crate::sftp::archiver_repo(archiver, sftp, key);
            assert_eq!(
                args(archiver, "--repo", sftp, None, key),
                (vec!["--repo".into(), repo], env),
                "{archiver}"
            );
        }
    }

    #[test]
    fn one_of_repo_and_repo_file() {
        let d = TempDir::new("repofile-chosen");
        // A newline at its end is fine, under --json too.
        let f = file(&d, "url", &format!("{ADDRESS}\n"), 0o600);
        let none = d.path().join("none").display().to_string();
        let choose = |repo: Option<&str>, file, json| {
            chosen(repo.map(String::from), file, json, "to look in")
        };
        let not_there = format!("--repo-file {none}: it isn't there");
        let in_the_open = format!(
            "--repo-file {f}: is in a directory of mode 755: group or others may reach it; under --json it must be a private file of bko-holt's own user"
        );
        let give_one = Err("--repo and --repo-file: give one");
        let has_password = Err(
            "--repo: the repository's URL holds a password; a rest-server's login goes in --repo-file FILE, never on the command line",
        );
        for json in [false, true] {
            for (repo, file, want) in [
                (None, None, Err("--repo REPO: the repository to look in")),
                (Some("/r"), None, Ok("/r")),
                (Some("rest:http://u@nas/m"), None, Ok("rest:http://u@nas/m")),
                (Some(ADDRESS), None, has_password),
                (Some("sftp://u:hush@nas/m"), None, has_password),
                (Some("rest:http://u:@nas/m"), None, has_password),
                (Some("/r"), Some(f.as_str()), give_one),
                (Some(ADDRESS), Some("url"), give_one),
                (
                    None,
                    Some("url"),
                    Err("--repo-file url: it isn't an absolute path"),
                ),
                (None, Some(&none), Err(not_there.as_str())),
            ] {
                let got = choose(repo, file, json);
                assert_eq!(got.as_deref().map_err(String::as_str), want);
            }
        }
        // In a directory others may enter: text mode only.
        chmod(d.path(), 0o755);
        assert_eq!(choose(None, Some(&f), false).as_deref(), Ok(STANDS_FOR));
        assert_eq!(choose(None, Some(&f), true), Err(in_the_open));
        chmod(d.path(), 0o700);
        assert_eq!(choose(None, Some(&f), true).as_deref(), Ok(STANDS_FOR));
    }
}
