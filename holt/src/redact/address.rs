//! What in a repository's address is its login name, its password, its
//! server, its port and its folder.  The one rule for whatever shows an
//! address, typed right or wrong: load's output (`load::plan`), a run's
//! record and a bug report (`crate::bugreport`, `Passwords`).
//!
//! ```text
//! [KIND:]SCHEME://[LOGIN[:PASSWORD]@]SERVER[:PORT][/FOLDER]
//! [KIND:][LOGIN[:PASSWORD]@]SERVER:FOLDER
//! ```
//!
//! - KIND and SCHEME are all that is before the first `://`, whatever it
//!   says (`res:https`).  With no `://`, a kind and a scheme we know, a
//!   colon or a slash after them forgotten (`rest:https/`), or none.
//! - LOGIN goes to the first `:`.  It has no `/`: `nas/castle:old@home` is
//!   a server and a folder.
//! - PASSWORD goes from that `:` to an `@`, and may have any character in
//!   it, a `/` and an `@` too.  With no `@` after the `:` there is none, but
//!   a port or a folder, however wrong (`nas:80OO`).
//! - SERVER is what is after the `@`, or else in the login name's place, to
//!   a `:` or a `/`; the colons of an IPv6 address are its own.
//! - PORT is digits, or nothing.  FOLDER is the rest, and may have an `@`.
//!
//! So it can't always be told where a password ends, or if `nas:80/a@b`
//! has one:
//!
//! - load's output takes an address as an archiver does: the password ends
//!   at the last `@` before the first `/`, and a port is one.  What can't
//!   be a port is a password (`zelda:Tr1f/orce@hyrule`), to the last `@`.
//! - The record and a report, which others may read, hide all that may be
//!   the password: always to the last `@`; and of one with an `@` and then
//!   a `/` in it also what an archiver took for the server and the folder
//!   (`taken_for_server`).
//! - What an archiver reads as a password is hidden by all of them,
//!   whatever else may be one.
//! - Neither takes an `@` for the password's end in a folder that begins
//!   right after the `:`, as only one with no `://` may
//!   (`sftp:nas:/srv/me@home`), unless a `:` is after the `@` too; nor in
//!   the value of a query's `password=`, which `scrub_passwords` hides.

use std::borrow::Cow;

use super::scrub::{Values, scrub_keys};

/// A repository's address taken apart as it is written, one load or the
/// archiver refuses too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Address<'a> {
    /// Its login name, "" for none.
    pub(crate) user: &'a str,
    pub(crate) password: Option<&'a str>,
    /// "" for none, only with a password.
    pub(crate) server: &'a str,
    /// What is between that and the folder (`:PORT`).
    pub(crate) port: &'a str,
    pub(crate) folder: &'a str,
}

/// The kinds of repository, and the URLs' schemes, that may be before an
/// address with no `://`; not `local`, which is a folder's.
const KINDS: [&str; 8] = [
    "rest", "s3", "b2", "rclone", "opendal", "swift", "azure", "gs",
];
const SCHEMES: [&str; 8] = [
    "https", "http", "sftp", "ssh", "ftp", "webdav", "webdavs", "dav",
];

/// How an address without its kind and scheme is written.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// After a `://`.
    Url,
    /// With no `://`: SERVER:FOLDER, or a URL's.
    Bare,
    /// The same after `sftp:`, restic's: what is after the `:` is a folder.
    Sftp,
}

/// Where a password may be in an address, without its kind and scheme.
struct Span {
    /// After the first `:`.
    from: usize,
    /// The `@` that ends it as an archiver reads it.
    written: Option<usize>,
    /// Each `@` after that, or, with none, after a port or a folder: the
    /// password may end at one of these.
    later: Vec<usize>,
    /// Whether an archiver can read it, with a password or with none.
    right: bool,
}

/// Whether S is an IPv6 address, with its zone (`fe80::1%eth0`) or without.
fn is_v6(s: &str) -> bool {
    let s = s.split('%').next().unwrap_or(s);
    s.parse::<std::net::Ipv6Addr>().is_ok()
}

/// Whether S, an address's server with its port, is an IPv6 one's.
fn has_v6(s: &str) -> bool {
    match s.strip_prefix('[') {
        Some(s) => s.split_once(']').is_some_and(|(host, _)| is_v6(host)),
        None => is_v6(s) || s.rsplit_once(':').is_some_and(|(host, _)| is_v6(host)),
    }
}

/// Where the server, with its port, ends in S.
fn server_end(s: &str, form: Form) -> usize {
    let from = s.find("]:").map_or(0, |i| i + 1);
    match s[from..].find(':').filter(|_| form == Form::Sftp) {
        Some(i) => from + i + 1,
        None => s.find('/').unwrap_or(s.len()),
    }
}

fn digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

/// REST, an address without its kind and scheme, up to the value of a
/// `password=` or the like in its query.
fn before_secret(rest: &str) -> &str {
    let Some(q) = rest.find('?') else {
        return rest;
    };
    match scrub_keys(&rest[q..], Values::Text) {
        Cow::Borrowed(_) => rest,
        Cow::Owned(s) => {
            let same = rest[q..].bytes().zip(s.bytes()).take_while(|(a, b)| a == b);
            &rest[..q + same.count()]
        }
    }
}

/// Where a password may be in REST, an address without its kind and scheme;
/// None if it has no login name's `:`.
fn span(rest: &str, form: Form) -> Option<Span> {
    let first = server_end(rest, form);
    let from = rest[..first].find(':')? + 1;
    let written = rest[from..first].rfind('@').map(|k| from + k);
    let server = &rest[rest[..first].rfind('@').map_or(0, |k| k + 1)..first];
    let v6 = written.is_none() && has_v6(server);
    let right = written.is_some() || v6 || form == Form::Sftp || digits(&rest[from..first]);
    let end = if right {
        before_secret(rest).len()
    } else {
        rest.len()
    };
    let mut later: Vec<usize> = (first..end)
        .filter(|&k| rest.as_bytes()[k] == b'@')
        .collect();
    let folder = form != Form::Url && rest[from..].starts_with('/');
    if v6 || folder && later.last().is_none_or(|&k| !rest[k..].contains(':')) {
        later.clear();
    }
    Some(Span {
        from,
        written,
        later,
        right,
    })
}

/// Where the password is in REST, what is after an address's `://`: as an
/// archiver reads it, or the LONGEST it may be.
pub(crate) fn password(rest: &str, longest: bool) -> Option<(usize, usize)> {
    let p = span(rest, Form::Url)?;
    let last = p.later.last().copied().or(p.written);
    let end = if p.right && !longest { p.written } else { last };
    Some((p.from, end?))
}

/// Where in REPO its password may be: in each of its `addresses`.
pub(crate) fn passwords(repo: &str) -> Vec<(usize, usize)> {
    let place = |p: &str| {
        let from = p.as_ptr() as usize - repo.as_ptr() as usize;
        (from, from + p.len())
    };
    let all = addresses(repo);
    all.iter().filter_map(|a| a.password).map(place).collect()
}

/// Where in ARG, an argument, load's refusal finds a password, whatever is
/// before its `://` (`load::plan::repo_redacted`).
pub(crate) fn refused(arg: &str) -> Option<(usize, usize)> {
    let (scheme, rest) = arg.split_once("://")?;
    let at = scheme.len() + 3;
    let (from, to) = password(rest.split('/').next()?, false)?;
    Some((at + from, at + to))
}

/// What of PASSWORD an archiver takes for the server and the folder: with a
/// `/`, `?` or `#` in it, what is after the last `@` before that.
pub(crate) fn taken_for_server(password: &str) -> Option<&str> {
    let server = &password[..password.find(['/', '?', '#'])?];
    Some(&password[server.rfind('@')? + 1..])
}

/// TEXT with each of SPANS (from, to) in it as `REDACTED`, those that meet
/// as one.
pub(crate) fn redacted(text: &str, mut spans: Vec<(usize, usize)>) -> Cow<'_, str> {
    spans.sort_unstable();
    let mut out = String::new();
    // TEXT's bytes before DONE are in OUT.
    let mut done = 0;
    for (from, to) in spans {
        if out.is_empty() || from > done {
            out.push_str(&text[done..from]);
            out.push_str("REDACTED");
        }
        done = done.max(to);
    }
    if out.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(out + &text[done..])
}

/// Whether REPO has `REDACTED` for its password, as a run's record has it:
/// it isn't the address the run was given.
pub(crate) fn is_hidden(repo: &str) -> bool {
    let all = addresses(repo);
    all.iter().any(|a| a.password == Some("REDACTED"))
}

/// Whether an address begins in TEXT, by a scheme we know and its `://`.
pub(crate) fn begins_in(text: &str) -> bool {
    text.match_indices("://").any(|(k, _)| {
        let before = text[..k].to_ascii_lowercase();
        SCHEMES.iter().any(|s| before.ends_with(s))
    })
}

/// Whether what is after the first `:` of REST, the start of an address
/// after its `://`, can't be a port: where that is.
pub(crate) fn not_a_port(rest: &str) -> Option<usize> {
    span(rest, Form::Url).filter(|p| !p.right).map(|p| p.from)
}

/// REPO's address, one for each way to read it: as an archiver does, unless
/// it can't, and with each password it may have.  None for one that names
/// no server.
pub(crate) fn addresses(repo: &str) -> Vec<Address<'_>> {
    let repo = repo.trim_start();
    let known = |w: &str| {
        let w = w.trim().to_ascii_lowercase();
        KINDS.contains(&w.as_str()) || SCHEMES.contains(&w.as_str())
    };
    // Not a whole command line in one argument.
    let word = |w: &str| !w.trim().contains(char::is_whitespace);
    let Some((scheme, rest)) = repo
        .split_once("://")
        .filter(|(s, _)| !s.contains('@') && s.split(':').all(word))
    else {
        return bare(repo);
    };
    let mut all = read(after_slashes(rest), Form::Url);
    // `zelda:Tr1f://orce@hyrule` has the `://` in its password.
    let login = match scheme.split_once(':') {
        Some((kind, after)) if known(kind) => after,
        _ => scheme,
    };
    if login.contains(':') && !login.rsplit(':').next().is_some_and(known) {
        all.extend(bare(repo));
    }
    all
}

/// REST, after an address's `://`, without a slash too many and a scheme
/// that is there twice.
fn after_slashes(rest: &str) -> &str {
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/' || c == '\\');
    match rest.split_once(":/") {
        Some((s, after)) if SCHEMES.contains(&s.to_ascii_lowercase().as_str()) => {
            after_slashes(after)
        }
        _ => rest,
    }
}

/// `addresses`, of a REPO with no `://`, or with one in its password.
fn bare(repo: &str) -> Vec<Address<'_>> {
    let slash = |c: char| ":;/\\".contains(c);
    let mut rest = repo;
    let mut form = Form::Bare;
    // Whether what is before the address says that it has a server.
    let mut server = false;
    if let Some((kind, after)) = repo.split_once(':') {
        let kind = kind.to_ascii_lowercase();
        if kind == "local" {
            return Vec::new();
        }
        if KINDS.contains(&kind.as_str()) {
            server = kind == "rest";
            rest = after;
        } else if kind == "sftp" && !after.starts_with(slash) {
            (rest, form, server) = (after, Form::Sftp, true);
        }
    }
    if form == Form::Bare {
        let (scheme, after) = rest.split_at(rest.find(slash).unwrap_or(rest.len()));
        if SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) || rest.starts_with(":/") {
            rest = after;
            server = true;
        }
        if server {
            rest = rest.trim_start_matches(slash);
        }
    }
    // Not a path, nor `vda=...`.
    let path = rest.starts_with(['/', '~', '.'])
        || rest
            .split(':')
            .next()
            .is_some_and(|user| user.contains(|c: char| c.is_whitespace() || "='\"".contains(c)));
    if path && !server {
        return Vec::new();
    }
    let mut all = read(rest, form);
    if !server && all.iter().all(|a| a.password.is_none()) {
        all.clear();
    }
    all
}

/// Each way to read REST, an address without its kind and scheme.
fn read(rest: &str, form: Form) -> Vec<Address<'_>> {
    let first = server_end(rest, form);
    let written = apart(rest, rest[..first].rfind('@'), form);
    let Some(p) = span(rest, form) else {
        return written.into_iter().collect();
    };
    let mut all: Vec<Address<'_>> = p
        .later
        .iter()
        .filter_map(|&k| apart(rest, Some(k), form))
        .collect();
    if p.right || all.is_empty() {
        all.extend(written);
    }
    all
}

/// REST, an address without its kind and scheme, with its login name and
/// password before the `@` at AT.
fn apart(rest: &str, at: Option<usize>, form: Form) -> Option<Address<'_>> {
    let (login, rest) = at.map_or(("", rest), |k| (&rest[..k], &rest[k + 1..]));
    let (user, password) = login
        .split_once(':')
        .map_or((login, None), |(user, password)| (user, Some(password)));
    let (server, mut folder) = rest.split_at(server_end(rest, form));
    let (host, mut port) = if let Some(host) = server.strip_prefix('[') {
        host.split_once(']').unwrap_or((host, ""))
    } else {
        let own = match server.find('%').unwrap_or(server.len()) {
            zone if is_v6(server) => zone,
            _ => 0,
        };
        let port = server[own..].rfind(':').map(|k| own + k);
        server.split_at(port.unwrap_or(server.len()))
    };
    // With no `://`, what can't be a port is a folder's start.
    if form != Form::Url && port.strip_prefix(':').is_some_and(|p| !digits(p)) {
        (port, folder) = (":", &rest[server.len() - port.len() + 1..]);
    }
    if host.contains('@') || !host.contains(char::is_alphanumeric) && password.is_none() {
        return None;
    }
    // One slash before it, however many the address has, and none after.
    let folder = folder.trim_end_matches('/');
    let slashes = folder.len() - folder.trim_start_matches('/').len();
    Some(Address {
        user,
        password,
        server: host,
        port,
        folder: &folder[slashes.saturating_sub(1)..],
    })
}
