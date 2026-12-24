//! What in a repository's address is its login name, its password, its
//! server, its port and its folder.  The one rule for whatever shows an
//! address, typed right or wrong: load's output (`load::plan`), a run's
//! record and a bug report (`crate::bugreport`, `Passwords`).
//!
//! What bko-holt knows as an address (`--repo`'s value, a record's argument,
//! a step's) is hidden by itself, before it goes into a line.  Only the text
//! of others, an archiver's error, is searched for addresses
//! (`load::plan::text_repo_redacted`): one with a space in its password has
//! no certain end there, and all that may be a password is hidden.
//!
//! ```text
//! [KIND:]SCHEME://[LOGIN[:PASSWORD]@]SERVER[:PORT][/FOLDER]
//! [KIND:][LOGIN[:PASSWORD]@]SERVER:FOLDER
//! KIND:REMOTE:FOLDER, rclone::BACKEND[,OPTION=VALUE...]:FOLDER
//! ```
//!
//! - KIND and SCHEME are all that is before the first `://`, whatever it
//!   says (`res:https`).  With no `://`, a kind and a scheme we know, a
//!   colon or a slash after them forgotten (`rest:https/`), or none.
//! - A remote or a bucket (`NO_LOGIN`) has no login name, password or server,
//!   and its folder may have an `@` (`rclone:gdrive:me@home`); only an
//!   option of a remote's may be a password (`pass=`), or a URL with one.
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
//!   be a port is a password (`zelda:Tr1f/orce@hyrule`), to the last `@`,
//!   and so is what can't be a server (`zelda:Tr1f@or ce/s@hyrule`).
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

use super::scrub::{Values, is_secret_key, scrub_keys, with_items};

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
/// address with no `://`.
const KINDS: [&str; 2] = ["rest", "s3"];
const SCHEMES: [&str; 8] = [
    "https", "http", "sftp", "ssh", "ftp", "webdav", "webdavs", "dav",
];
/// The kinds of a folder, a remote or a bucket, which no login name is in,
/// but where a URL is after them.
const NO_LOGIN: [&str; 7] = ["local", "rclone", "b2", "opendal", "swift", "azure", "gs"];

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

/// Whether S can be a server, its port with it.
fn is_server(s: &str) -> bool {
    let (host, port) = s.rsplit_once(':').unwrap_or((s, ""));
    let name = |c: char| c.is_alphanumeric() || "-._%".contains(c);
    has_v6(s) || digits(port) && !host.is_empty() && host.chars().all(name)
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
    let right = match written {
        Some(_) => is_server(server),
        None => v6 || digits(&rest[from..first]),
    };
    let right = right || form == Form::Sftp;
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
    places(repo, &addresses(repo))
}

/// Where in REPO the passwords are of ALL, some of its `addresses`.
fn places(repo: &str, all: &[Address<'_>]) -> Vec<(usize, usize)> {
    let place = |p: &str| {
        let from = p.as_ptr() as usize - repo.as_ptr() as usize;
        (from, from + p.len())
    };
    all.iter().filter_map(|a| a.password).map(place).collect()
}

/// REPO, an address by itself, as load's own lines have it: with its
/// password as `REDACTED`, the one an archiver reads in it, or, where none
/// can, all that may be one (the last of its `addresses`); and with what
/// load refuses as one.
pub(crate) fn shown(repo: &str) -> String {
    let all = addresses(repo);
    let first = if no_login(repo).is_some() {
        0
    } else {
        all.len().saturating_sub(1)
    };
    let mut spans = places(repo, &all[first..]);
    let refused: Vec<_> = refused(repo).into_iter().collect();
    with_items(repo, &refused, &mut spans, false);
    spans.extend(refused);
    redacted(repo, spans).into_owned()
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

/// Where in TEXT an archiver asks for such a server (`ASKED`: `lookup ss:
/// no such host`), of a password in one of SPANS of TEXT (`p@ss/w0rd`).
pub(crate) fn asked_for(text: &str, spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut servers = Vec::new();
    for &(from, to) in spans {
        let part = taken_for_server(&text[from..to]).unwrap_or("");
        let server = part.split([':', '/', '?', '#']).next().unwrap_or("");
        if !server.is_empty() && !servers.contains(&server) {
            servers.push(server);
        }
    }
    let mut all = Vec::new();
    for server in servers {
        for (k, asked) in super::ASKED.iter().flat_map(|w| text.match_indices(w)) {
            let from = k + asked.len();
            let after = text[from..].strip_prefix(server);
            if after.is_some_and(|s| !s.starts_with(char::is_alphanumeric)) {
                all.push((from, from + server.len()));
            }
        }
    }
    all
}

/// SPANS (from, to) in their order, those that meet as one.
pub(crate) fn joined(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.sort_unstable();
    let mut all: Vec<(usize, usize)> = Vec::new();
    for (from, to) in spans {
        match all.last_mut().filter(|last| from <= last.1) {
            Some(last) => last.1 = to.max(last.1),
            None => all.push((from, to)),
        }
    }
    all
}

/// TEXT with each of SPANS in it as `REDACTED` (`joined`).
pub(crate) fn redacted(text: &str, spans: Vec<(usize, usize)>) -> Cow<'_, str> {
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    // TEXT's bytes before DONE are in OUT.
    let mut done = 0;
    for (from, to) in joined(spans) {
        out.push_str(&text[done..from]);
        out.push_str("REDACTED");
        done = to;
    }
    Cow::Owned(out + &text[done..])
}

/// What FIND finds in TEXT, looked through a piece at a time, each with half
/// as much again on both sides: FIND may take the square of a text's length,
/// and a log, or one line in it, has megabytes.  What is longer than that
/// half, 8 KB, may be found in part only.
pub(crate) fn in_pieces(
    text: &str,
    find: impl Fn(&str) -> Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    const PIECE: usize = 16384;
    let cut = |k| (k..text.len()).find(|&k| text.is_char_boundary(k));
    let cut = |k| cut(k).unwrap_or(text.len());
    let mut all = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let to = cut(from + PIECE);
        let first = cut(from.saturating_sub(PIECE / 2));
        let found = find(&text[first..cut(to + PIECE / 2)]).into_iter();
        let found = found.map(|(a, b)| (first + a, first + b));
        all.extend(found.filter(|(a, _)| (from..to).contains(a)));
        from = to;
    }
    all
}

/// Whether REPO has `REDACTED` for its password, as a run's record has it:
/// it isn't the address the run was given.  By where a password begins only:
/// the `@` after it may be hidden with it (`https://nas:80OO/r?password=p@ss`).
pub(crate) fn is_hidden(repo: &str) -> bool {
    repo.match_indices("REDACTED").any(|(k, hidden)| {
        let before = repo[..k].trim_end_matches(['"', '\'']);
        // (Not a report's name for something, `REDACTED1`.)
        let word = !repo[k + hidden.len()..].starts_with(char::is_alphanumeric);
        word && before.ends_with([':', '='])
    })
}

/// Whether an address begins in TEXT, by a scheme we know and its `://`.
pub(crate) fn begins_in(text: &str) -> bool {
    next_in(text).is_some()
}

/// Where in TEXT the `://` of the first such address is.
pub(crate) fn next_in(text: &str) -> Option<usize> {
    let mut all = text.match_indices("://").map(|(k, _)| k);
    all.find(|&k| {
        let before = text[..k].to_ascii_lowercase();
        SCHEMES.iter().any(|s| before.ends_with(s))
    })
}

/// Whether what is after the first `:` of REST, the start of an address
/// after its `://`, can't be a port: where that is.
pub(crate) fn not_a_port(rest: &str) -> Option<usize> {
    span(rest, Form::Url).filter(|p| !p.right).map(|p| p.from)
}

/// REPO's address, one for each way to read it, the last as load's own
/// lines do (`shown`): with each password it may have, and as an archiver
/// does, unless it can't.  None for one that names no server; of a remote or
/// a bucket (`no_login`), one for each password among its options.
pub(crate) fn addresses(repo: &str) -> Vec<Address<'_>> {
    let repo = repo.trim_start();
    if let Some(remote) = no_login(repo) {
        let read = |(name, value)| option_addresses(name, value);
        return options(remote).into_iter().flat_map(read).collect();
    }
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

/// What is after REPO's kind, if that is a `NO_LOGIN` one and it is no URL
/// (`b2:https://...`); or all of an rclone remote's options with no kind.
pub(crate) fn no_login(repo: &str) -> Option<&str> {
    let is = |of: &[&str], w: &str| of.contains(&w.trim().to_ascii_lowercase().as_str());
    let (kind, rest) = repo.split_once(':')?;
    if kind.is_empty() && !options(repo).is_empty() {
        return Some(repo);
    }
    let scheme = rest
        .split_once("://")
        .map(|(s, _)| s.trim_start_matches(':'));
    (is(&NO_LOGIN, kind) && !scheme.is_some_and(|s| is(&SCHEMES, s))).then_some(rest)
}

/// The options of REMOTE, one that is made of them (`:sftp,user=zelda:castle`),
/// each its name and its value.  With no quotes around it a value ends at a
/// `,` or a `:`, but a person may type one in it: it goes on to the next
/// option, or to the last `:`, which the folder is after.
fn options(remote: &str) -> Vec<(&str, &str)> {
    // Where the name ends of the option at S's start.
    let name = |s: &str| {
        let end = s.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
        (end > 0 && s[end..].starts_with('=')).then_some(end)
    };
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(k) = remote[at..].find(',') {
        at += k + 1;
        let Some(end) = name(&remote[at..]) else {
            continue;
        };
        let (name_of, value) = (&remote[at..at + end], &remote[at + end + 1..]);
        let mut quotes = value
            .match_indices(['"', '\''])
            .filter(|(_, q)| value.starts_with(q));
        let ends = |s: &str| s.is_empty() || s.starts_with([',', ':']);
        let quoted = quotes.find(|&(k, _)| k > 0 && ends(&value[k + 1..]));
        let value = if let Some((k, _)) = quoted {
            &value[1..k]
        } else {
            let mut commas = value.match_indices(',').map(|(k, _)| k);
            let next = commas.find(|&k| name(&value[k + 1..]).is_some());
            let folder = || value.rfind(':').filter(|&k| !value[k..].contains('@'));
            &value[..next.or_else(folder).unwrap_or(value.len())]
        };
        all.push((name_of, value));
        at = value.as_ptr() as usize - remote.as_ptr() as usize + value.len();
    }
    all
}

/// Whether NAME is that of an option whose value is a password (`pass`,
/// `key_file_pass`).
fn is_secret(name: &str) -> bool {
    name.rsplit('_').next().is_some_and(is_secret_key)
}

/// Whether REPO may be only the start of an address, cut by a shell at a
/// space in its password: that is what it ends with, or may be.
pub(crate) fn may_go_on(repo: &str) -> bool {
    let cut = |(_, _, after): &(&str, &str, &str)| after.is_empty();
    let mut places = passwords(&format!("{repo}@x:")).into_iter();
    option_passwords(repo).last().is_some_and(cut) || places.any(|(_, to)| to == repo.len())
}

/// The passwords among the options of REPO, a remote (`options`): each one's
/// name, itself, and what REPO has after it.
pub(crate) fn option_passwords(repo: &str) -> Vec<(&str, &str, &str)> {
    let remote = no_login(repo.trim_start()).unwrap_or("");
    let mut all = Vec::new();
    for (name, value) in options(remote) {
        if is_secret(name) && !value.is_empty() {
            let end = value.as_ptr() as usize - remote.as_ptr() as usize + value.len();
            all.push((name, value, &remote[end..]));
        }
    }
    all
}

/// The addresses that say the password in a remote's option NAME=VALUE: by
/// its name (`is_secret`), with no more than that; or a URL's.
fn option_addresses<'a>(name: &str, value: &'a str) -> Vec<Address<'a>> {
    if is_secret(name) {
        let password = Some(value).filter(|v| !v.is_empty());
        return Vec::from_iter(password.map(|password| Address {
            user: "",
            password: Some(password),
            server: "",
            port: "",
            folder: "",
        }));
    }
    let mut all = value
        .split_once("://")
        .map_or(Vec::new(), |(_, url)| read(url, Form::Url));
    all.retain(|a| a.password.is_some());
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
    // What restic takes for a folder in `sftp:zelda:pass@hyrule:castle` has a
    // password, by the server's `:` after its `@`.
    let typed = form == Form::Sftp && !rest[p.from..].starts_with('/');
    let typed = typed && p.later.last().is_some_and(|&k| rest[k..].contains(':'));
    if let Some(written) = written {
        if typed {
            all.insert(0, written);
        } else if p.right || all.is_empty() {
            all.push(written);
        }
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
