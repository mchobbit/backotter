//! The repository: where the backups are kept, and what rustic-bko says
//! about it (rescue-screens.md, "3. Repository", "4. Snapshot"; "Problems
//! and their help", bko-rescue's own codes).
//!
//! bko-rescue only ever reads the repository: `rustic-bko cat config`
//! (its ID, checked against the stick's) and `rustic-bko snapshots
//! --json`, each with `--password-file` in the session's directory.
//!
//! rustic-bko has no `sftp:` backend of its own: an sftp address goes
//! to opendal's sftp service (`--repository opendal:sftp`), its options
//! in `OPENDAL_*` variables (rustic's `process_config`): the endpoint,
//! the root, the user, the key file the user gave, and the strict
//! known-hosts check (`sftp_env`).

use std::ffi::OsString;
use std::path::Path;

use crate::json::{self, Value};
use crate::text::{Clean, cap};

use super::sys::{Cmd, Output};
use super::time;

/// A snapshot list is read only up to this (rescue-tui.md, "Hard limits
/// in parsing").
pub const SNAPSHOTS_MAX: usize = 16 * 1024 * 1024;
/// The config file is small.
pub const CONFIG_MAX: usize = 64 * 1024;
/// How long one repository run may take: an sftp server far away.
pub const RUN_MS: u64 = 300_000;
/// The fewest hex digits of the stick's repository ID compared: a
/// shorter one can't be checked, and fails closed (`id_check`).
pub const ID_MIN: usize = 8;
/// rustic-bko's repository for an sftp address: opendal's sftp service,
/// its options in the environment (`sftp_env`).
pub const SFTP_REPOSITORY: &str = "opendal:sftp";

/// Where the backups are, from an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The address, less any white space around it.
    pub url: String,
    /// The server's name (`nas.local`); None for a local path.
    pub host: Option<String>,
    /// The server's port; 0 for a local path.
    pub port: u16,
}

/// An address as rustic-bko takes it: `sftp://[user@]host[:port]/path`,
/// `rest:http[s]://[user@]host[:port]/path`, or an absolute path.  None for
/// anything else, or one with a password in it (holt-json.md, Secrets 9:
/// the password goes in its file).
pub fn place(url: &str) -> Option<Place> {
    // autorewritten
    let url = url.trim();
    if url.len() > cap::LINE || url.contains(|c: char| c.is_control() || c == ' ') {
        return None;
    }
    if url.starts_with('/') {
        return Some(Place {
            url: url.to_string(),
            host: None,
            port: 0,
        });
    }
    let (host, port) = if let Some(rest) = url.strip_prefix("sftp://") {
        sftp_server(rest)?
    } else if let Some(rest) = url.strip_prefix("rest:https://") {
        rest_server(rest, 443)?
    } else {
        rest_server(url.strip_prefix("rest:http://")?, 80)?
    };
    Some(Place {
        url: url.to_string(),
        host: Some(host.to_string()),
        port,
    })
}

/// The host and port of `sftp://ADDRESS`.  Refused as bko-holt refuses it
/// (holt/src/sftp.rs, `parse`), so one that logs in here is one bko-holt
/// takes too: no white space of any kind (a no-break space included), port
/// 0 never, and a path that is more than slashes.
fn sftp_server(address: &str) -> Option<(&str, u16)> {
    // autorewritten
    let (server, path) = address.split_once('/')?;
    let (user, host_port) = split_login(server);
    let taken = !address.contains(char::is_whitespace)
        && !path.trim_start_matches('/').is_empty()
        && user.is_none_or(plain_user);
    if !taken {
        return None;
    }
    host_and_port(host_port, 22)
}

/// The host and port of `rest:http[s]://ADDRESS`.
fn rest_server(address: &str, default_port: u16) -> Option<(&str, u16)> {
    let (server, path) = address.split_once('/')?;
    let (user, host_port) = split_login(server);
    if path.is_empty() || user.is_some_and(|user| !rest_login_ok(address, user, path)) {
        return None;
    }
    host_and_port(host_port, default_port)
}

/// `[USER@]HOST[:PORT]` as USER and the rest.  A password would be in USER,
/// after a `:`, which neither kind of address allows there.
fn split_login(server: &str) -> (Option<&str>, &str) {
    match server.rsplit_once('@') {
        Some((user, host_port)) => (Some(user), host_port),
        None => (None, server),
    }
}

/// A login name ssh takes as it is: letters, digits, `.`, `_`, `-`, not
/// first.
fn plain_user(user: &str) -> bool {
    (1..=64).contains(&user.len())
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Whether a rest-server's ADDRESS whose login names USER, before PATH, is
/// one bko-holt's `--repo-file` takes once the password is in it
/// (holt/src/repofile.rs, `rest_address`): nothing a URL parser could end
/// the server's part at, no white space of any kind, and in USER only what
/// a URL's login may hold as it is (anything else as `%XX`).
fn rest_login_ok(address: &str, user: &str, path: &str) -> bool {
    // autorewritten
    let user = user.as_bytes();
    let hex_at = |i: usize| user.get(i).is_some_and(u8::is_ascii_hexdigit);
    !address.contains(['?', '#', '\\'])
        && !address.contains(char::is_whitespace)
        && !path.contains('@')
        && user.iter().enumerate().all(|(i, &b)| match b {
            b'%' => hex_at(i + 1) && hex_at(i + 2),
            _ => b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=".contains(&b),
        })
}

/// `HOST[:PORT]`'s parts, an IPv6 address in brackets.  None for a port
/// that isn't 1 to 65535, or a host that isn't a plain one (a first `-`
/// would make it an option of ssh's).
fn host_and_port(text: &str, default_port: u16) -> Option<(&str, u16)> {
    // autorewritten
    // What follows the host is nothing, or the port with its colon.
    let (host, after) = match text.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?,
        None => text.split_at(text.rfind(':').unwrap_or(text.len())),
    };
    let port = match after {
        "" => default_port,
        _ => after.strip_prefix(':')?.parse().ok()?,
    };
    let taken = port != 0
        && !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    taken.then_some((host, port))
}

/// An sftp address, as opendal's sftp service takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sftp {
    /// The login name in the address; None: root (`sftp_env`).
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
    /// The folder, from `/`: opendal's root is always from `/` (unlike
    /// restic's `sftp://`, whose path is from the login's home).
    pub root: String,
}

/// `sftp://[user@]host[:port]/path`'s parts; None for any other address.
pub fn sftp(url: &str) -> Option<Sftp> {
    // autoreviewed: original kept
    let p = place(url)?;
    let rest = p.url.strip_prefix("sftp://")?;
    let (auth, path) = rest.split_once('/')?;
    let user = auth.rsplit_once('@').map(|(u, _)| u.to_string());
    Some(Sftp {
        user,
        host: p.host?,
        port: p.port,
        root: format!("/{}", path.trim_start_matches('/')),
    })
}

/// The variables rustic-bko's opendal sftp service reads (`OPENDAL_` and
/// the option's name): the endpoint with its port always (opendal's ssh
/// takes `ssh://HOST:PORT`, a bare IPv6 address included, the port after
/// its last colon), the root, the user (the address's, else root, always
/// given as bko-holt gives it: a `User` in root's ssh_config never picks
/// another), the key file, and strict
/// known-hosts checking (ssh never adds a key itself: the host-key
/// screen does, hostkey.rs).  A path, never a secret: the key stays in
/// its file.
pub fn sftp_env(s: &Sftp, key: Option<&Path>) -> Vec<(String, String)> {
    // autoreviewed: original kept
    let mut v = vec![
        (
            "OPENDAL_ENDPOINT".to_string(),
            format!("ssh://{}:{}", s.host, s.port),
        ),
        ("OPENDAL_ROOT".to_string(), s.root.clone()),
        (
            "OPENDAL_KNOWN_HOSTS_STRATEGY".to_string(),
            "strict".to_string(),
        ),
    ];
    v.push((
        "OPENDAL_USER".to_string(),
        s.user.clone().unwrap_or_else(|| "root".to_string()),
    ));
    if let Some(k) = key {
        v.push(("OPENDAL_KEY".to_string(), k.display().to_string()));
    }
    v
}

/// rustic-bko's command line for `what` (`cat config`, `snapshots
/// --json`) on the repository; an sftp one's through opendal, with the
/// key file the user gave, if any (`sftp_env`).  With LOGIN, the session's
/// file with a rest-server's address and its login's password, no address
/// is in the arguments: rustic-bko reads it from its environment
/// (`Cmd::repo_file`).
pub fn cmd(
    rustic: &Path,
    url: &str,
    password_file: &Path,
    what: &[&str],
    max: usize,
    key: Option<&Path>,
    login: Option<&Path>,
) -> Cmd {
    // autoreviewed: original kept
    let sf = sftp(url);
    let repo = if sf.is_some() { SFTP_REPOSITORY } else { url };
    let mut a: Vec<OsString> = if login.is_none() {
        vec!["--repository".into(), repo.into()]
    } else {
        Vec::new()
    };
    a.extend([
        "--password-file".into(),
        password_file.as_os_str().to_owned(),
        "--no-progress".into(),
    ]);
    a.extend(what.iter().map(OsString::from));
    let mut c = Cmd::new(rustic, a);
    if let Some(s) = &sf {
        c.env = sftp_env(s, key);
    }
    c.repo_file = login.map(Path::to_path_buf);
    c.stdout_max = max;
    c.timeout_ms = RUN_MS;
    c
}

/// What rustic-bko's standard error says, matched in this order, case
/// aside: the first code whose words are in it.  rustic_core's wrong
/// password is its error C002 ("No suitable key found for the given
/// password"); the others are ssh's, opendal's and the OS's words.
pub const MARKERS: &[(Code, &[&str])] = &[
    (
        Code::WrongPassword,
        &["c002", "no suitable key found", "incorrect password"],
    ),
    (
        Code::LoginFailed,
        &[
            "host key verification failed",
            "remote host identification has changed",
            "permission denied",
            "authentication failed",
            "too many authentication failures",
            "no matching host key",
        ],
    ),
    (
        Code::Unreachable,
        &[
            "connection refused",
            "no route to host",
            "network is unreachable",
            "connection timed out",
            "could not resolve hostname",
            "name or service not known",
            "temporary failure in name resolution",
            "nodename nor servname",
        ],
    ),
    (
        Code::NotFound,
        &[
            "no repository config file found",
            "no such file or directory",
            "not found",
        ],
    ),
];

/// bko-rescue's own problem codes from the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Unreachable,
    NotFound,
    LoginFailed,
    WrongPassword,
    IdMismatch,
    Error,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Code::Unreachable => "repo_unreachable",
            Code::NotFound => "repo_not_found",
            Code::LoginFailed => "repo_login_failed",
            Code::WrongPassword => "wrong_password",
            Code::IdMismatch => "repo_id_mismatch",
            Code::Error => "repo_error",
        }
    }
}

/// Why an sftp login failed, from ssh's words in rustic-bko's error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginWhy {
    /// The server's key isn't the one this computer knows for it.
    KeyChanged,
    /// No key is known for it (strict checking: ssh never asks).
    KeyUnknown,
    /// The server refused every key: it wants a password, or another key.
    Refused,
    Other,
}

/// ssh's words, matched in this order, case aside.
pub fn login_why(o: &Output) -> LoginWhy {
    // autorewritten
    let err = o.stderr_text().to_lowercase();
    let says = |words: &str| err.contains(words);
    if says("remote host identification has changed")
        || (says("host key for") && says("has changed"))
    {
        LoginWhy::KeyChanged
    } else if says("host key is known for") || says("host key verification failed") {
        LoginWhy::KeyUnknown
    } else if says("permission denied")
        || says("authentication failed")
        || says("too many authentication failures")
    {
        LoginWhy::Refused
    } else {
        LoginWhy::Other
    }
}

/// Why a run failed, by its exit and text; None when it didn't.
pub fn classify(o: &Output) -> Option<Code> {
    // autorewritten
    let no_answer = o.not_started.is_some() || o.too_big;
    if o.code == Some(0) && !no_answer {
        return None;
    }
    if o.timed_out {
        return Some(Code::Unreachable);
    }
    // A missing rustic-bko isn't a missing repository: its text says nothing.
    if no_answer {
        return Some(Code::Error);
    }
    let err = o.stderr_text().to_lowercase();
    let marker = MARKERS
        .iter()
        .find(|(_, words)| words.iter().any(|w| err.contains(w)));
    Some(marker.map_or(Code::Error, |(code, _)| *code))
}

/// The repository's ID from `cat config`'s JSON.
pub fn config_id(stdout: &[u8]) -> Option<String> {
    let v = json::parse(std::str::from_utf8(stdout).ok()?).ok()?;
    let id = v.get_str("id")?;
    (id.len() >= ID_MIN && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| id.to_ascii_lowercase())
}

/// What the ID check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdCheck {
    /// The stick names no ID (a typed address): nothing to check.
    NoneKept,
    Matches,
    /// The repository's ID isn't the stick's.
    Differs,
    /// The stick names one, but it or the repository's can't be compared
    /// (too short, not hex, or no readable `id` in `cat config`): this
    /// fails closed, as a mismatch does.
    CantCheck,
}

/// The stick's ID against the repository's (stick-config.md, "Which copy
/// wins"): the stick may keep its first hex digits only, at least
/// `ID_MIN`.  An ID the stick has but that can't be checked is never
/// passed over.
pub fn id_check(stick: Option<&str>, repo: Option<&str>) -> IdCheck {
    // autoreviewed: original kept
    let Some(s) = stick
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return IdCheck::NoneKept;
    };
    if s.len() < ID_MIN || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return IdCheck::CantCheck;
    }
    match repo {
        None => IdCheck::CantCheck,
        Some(r) if r.starts_with(&s) => IdCheck::Matches,
        Some(_) => IdCheck::Differs,
    }
}

/// One backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snap {
    pub id: String,
    /// Seconds since 1970, and the offset rustic-bko stored it with.
    pub time: i64,
    pub offset: i32,
    pub hostname: String,
    pub tags: Vec<String>,
    /// The bytes the backup read (`summary.total_bytes_processed`).
    pub bytes: Option<u64>,
    /// The path its system is at, when that can be told (`tree_path`; an
    /// old stick's: `/mnt/bko-src`).
    pub path: Option<String>,
    /// The snapshot it replaced, when a tag change rewrote it.
    pub original: Option<String>,
}

/// The tag the backup tool gives a snapshot whose read-back after the
/// backup failed (holt-json.md's open question 22, stick-config.md).
pub const UNCHECKED_TAG: &str = "bko-unchecked";

/// What a backup lacks, as the backup tool's tags on it say
/// (bko-stick-backup; bko-stick-restore says the same in words).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gap {
    /// `partial:N`: N paths it couldn't read whole; None when the tag
    /// doesn't say how many (partial all the same).
    Partial(Option<u64>),
    /// `excluded:WHAT`: a file system that wasn't open when it was made, or
    /// what the tags don't say was a choice (`chosen:WHAT`): a folder, a file
    /// system that wasn't open or a volume, in a backup from before 2027.
    LeftOut(String),
    /// `unlisted:volumes`, `unlisted:boot-environments`: they couldn't be
    /// listed, so those it lacks have no names.
    Unlisted(String),
    /// Left out by the person who backed up: `excluded:WHAT` beside
    /// `chosen:WHAT`, a folder's contents (`/home`) or a raw volume
    /// (`VG/LV`), or `left-empty:NAME`, a partition.  No damage.
    Chosen(String),
    /// `degraded:NAME`: an array or pool with a disk missing or failing.
    Degraded(String),
    /// `restore-refused`: its layout said that a restore refuses it.
    Refused,
    /// `restore-asks`: its layout said that a restore needs a decision.
    Asks,
}

impl Snap {
    /// Its check after the backup failed (`UNCHECKED_TAG`).
    pub fn unchecked(&self) -> bool {
        self.tags.iter().any(|t| t == UNCHECKED_TAG)
    }

    /// What it lacks, in its tags' order, its names cleaned for a screen.
    pub fn gaps(&self) -> Vec<Gap> {
        self.tags.iter().filter_map(|t| gap(t, &self.tags)).collect()
    }

    /// The one word for what it lacks, on the list and in Review:
    /// "degraded" when that is all, else "incomplete"; None, nothing.
    pub fn mark(&self) -> Option<&'static str> {
        let gaps = self.gaps();
        if gaps.is_empty() {
            None
        } else if gaps.iter().all(|g| matches!(g, Gap::Degraded(_))) {
            Some(super::strings::DEGRADED)
        } else {
            Some(super::strings::INCOMPLETE)
        }
    }

    /// Its first 8 characters, taken before the cleaning: `Clean::line`
    /// would end a longer ID in its cut mark.
    pub fn short_id(&self) -> Clean {
        let first: String = self.id.chars().take(8).collect();
        Clean::line(&first, 8)
    }
}

/// Whether WHAT, of an `excluded:` tag among ALL, was left out by choice: only
/// if `chosen:WHAT` says so.  An older backup has neither that nor
/// `not-open:`, and its path may be a folder or a file system that wasn't open.
fn chosen(what: &str, all: &[String]) -> bool {
    all.iter().any(|t| t.strip_prefix("chosen:") == Some(what))
}

/// What TAG, one of ALL, says a backup lacks; None for any other tag.
fn gap(tag: &str, all: &[String]) -> Option<Gap> {
    // autorewritten
    let clean = |name: &str| Clean::line(name, 40).as_str().to_string();
    match tag.split_once(':') {
        Some(("partial", count)) => Some(Gap::Partial(count.parse().ok())),
        Some(("excluded", what)) if chosen(what, all) => Some(Gap::Chosen(clean(what))),
        Some(("excluded", what)) => Some(Gap::LeftOut(clean(what))),
        Some(("unlisted", what)) => Some(Gap::Unlisted(clean(what).replace('-', " "))),
        Some(("left-empty", name)) => Some(Gap::Chosen(format!("the partition {}", clean(name)))),
        Some(("degraded", name)) => Some(Gap::Degraded(clean(name))),
        None if tag == "restore-refused" => Some(Gap::Refused),
        None if tag == "restore-asks" => Some(Gap::Asks),
        _ => None,
    }
}

/// What bko-stick-backup backs up beside `/` and merges into the machine's
/// snapshot (docs/design/backup-store.md): the ESPs nothing mounts, the
/// inactive ZFS boot environments, the images of raw volumes and partitions.
const MERGED_IN: &[&str] = &["/run/bko-esp", "/run/bko-be", "/.bko-holt"];

/// The label of a raw volume's image, a snapshot of its own until the merge.
const RAW_LABEL: &str = "bko-raw";

/// Whether PATH is, or is below, one of `MERGED_IN`.
fn merged_in(path: &str) -> bool {
    MERGED_IN.iter().any(|dir| {
        path.strip_prefix(dir)
            .is_some_and(|below| below.is_empty() || below.starts_with('/'))
    })
}

/// A snapshot's `paths`; None when one isn't a string, or there is no list.
fn paths(v: &Value) -> Option<Vec<&str>> {
    v.get_arr("paths")?.iter().map(Value::as_str).collect()
}

/// The path the system is at in snapshot V: its one path, or `/` when all
/// the others are what bko-stick-backup merges in.  None for any other mix.
fn tree_path(v: &Value) -> Option<String> {
    let paths = paths(v)?;
    let system = match paths[..] {
        [one] if one.starts_with('/') && !one.contains(char::is_control) => one,
        _ if paths.contains(&"/") && paths.iter().all(|p| *p == "/" || merged_in(p)) => "/",
        _ => return None,
    };
    Some(system.to_string())
}

/// Whether V is what a stopped backup left of a merge, not a backup: a raw
/// volume's image, or the merged-in parts without the system.
fn left_over(v: &Value) -> bool {
    v.get_str("label") == Some(RAW_LABEL)
        || paths(v).is_some_and(|p| !p.is_empty() && p.iter().all(|p| merged_in(p)))
}

/// A snapshot's `tags`: a list, or one string with commas between them.
fn tags(v: &Value) -> Vec<String> {
    // autorewritten
    match v.get("tags") {
        Some(Value::Arr(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(Value::Str(joined)) => joined
            .split(',')
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// One snapshot; None without an ID and a time that can be read.
fn snap(v: &Value) -> Option<Snap> {
    // autorewritten
    let id = v.get_str("id")?;
    if !(1..=128).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (time, offset) = time::parse_rfc3339(v.get_str("time")?)?;
    Some(Snap {
        id: id.to_string(),
        time,
        offset,
        hostname: v.get_str("hostname").unwrap_or("").to_string(),
        tags: tags(v),
        bytes: v.u64_at(&["summary", "total_bytes_processed"]),
        path: tree_path(v),
        original: v.get_str("original").map(str::to_string),
    })
}

/// `snapshots --json`: a list of snapshots, or of groups, each with its
/// `snapshots` (rustic groups by host, label and paths unless told
/// not).  Newest first.  Entries that don't parse are left out and
/// counted; what a stopped backup left (`left_over`) is left out.
pub fn snapshots(stdout: &[u8]) -> Result<(Vec<Snap>, usize), String> {
    // autorewritten
    let text = std::str::from_utf8(stdout).map_err(|_| "not UTF-8")?;
    let top = json::parse(text).map_err(|e| format!("not JSON: {e:?}"))?;
    let mut snaps = Vec::new();
    let mut bad = 0;
    for item in top.as_array().ok_or("not a list")? {
        let group = item.get_arr("snapshots").map(Vec::as_slice);
        let entries = group.unwrap_or(std::slice::from_ref(item));
        for entry in entries.iter().filter(|e| !left_over(e)) {
            match snap(entry) {
                Some(snap) => snaps.push(snap),
                None => bad += 1,
            }
        }
    }
    snaps.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    Ok((snaps, bad))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host and port of an address `place` takes.
    fn server(url: &str) -> Option<(String, u16)> {
        let p = place(url)?;
        Some((p.host?, p.port))
    }

    #[test]
    fn addresses() {
        // autorewritten
        for (url, host, port) in [
            ("sftp://nas.local/backotter/lovelace", "nas.local", 22),
            ("sftp://bko@nas.local:2222/x", "nas.local", 2222),
            ("sftp://bko.backup_1@nas/x", "nas", 22),
            ("rest:http://10.0.0.5:8000/lovelace", "10.0.0.5", 8000),
            ("rest:https://b.example/x", "b.example", 443),
            ("rest:http://nas_1/x", "nas_1", 80),
            // Brackets hold an address with colons; without them the port is
            // after the last one.
            ("sftp://[fd00::5]:22/x", "fd00::5", 22),
            ("sftp://[fd00::5]/x", "fd00::5", 22),
            ("rest:https://m@[fd00::5]/x", "fd00::5", 443),
            ("sftp://fd00::5/x", "fd00:", 5),
            ("sftp://[nas]:65535/x", "nas", 65535),
            ("sftp://nas:+22/x", "nas", 22),
            // A rest-server's login, and what only one with a login may not
            // have in its path.
            ("rest:http://a%40b!@nas/x", "nas", 80),
            ("rest:http://@nas/x", "nas", 80),
            ("rest:http://nas/x@y", "nas", 80),
            ("rest:http://nas/x?y#z\\", "nas", 80),
            ("rest:http://nas/a\u{a0}b", "nas", 80),
            ("sftp://bko@nas/x@y?z", "nas", 22),
            // Slashes only are a path to a rest-server.
            ("rest:http://nas//", "nas", 80),
        ] {
            assert_eq!(server(url), Some((host.to_string(), port)), "{url}");
        }
        for bad in [
            "",
            "nas.local/x",
            "s3:x",
            "ftp://h/x",
            "SFTP://nas/x",
            "sftp://nas.local",
            "sftp://nas.local/",
            "sftp:///x",
            "rest:http://nas",
            "rest:http://nas/",
            // A password.
            "sftp://u:pw@nas/x",
            "rest:http://u:pw@h/x",
            // A host or login name ssh would read as something else.
            "sftp://na s/x",
            "sftp://nas;rm/x",
            "sftp://-oProxyCommand=x/y",
            "sftp://[-oProxyCommand=x]/y",
            "sftp://[-x]/y",
            "sftp://-x@nas/y",
            "sftp://a$b@nas/y",
            "sftp://a%40b@nas/y",
            "sftp://@nas/y",
            // As bko-holt refuses them (holt/src/sftp.rs): any white space,
            // port 0, a path of slashes only.
            "sftp://nas/srv/a\u{a0}b",
            "sftp://nas/srv/a\u{2003}b",
            "sftp://nas:0/x",
            "rest:https://h:0/x",
            "sftp://nas//",
            "sftp://nas///",
            // Other ports that aren't one, and half a bracket.
            "sftp://nas:/x",
            "sftp://nas:65536/x",
            "sftp://nas:-1/x",
            "sftp://[fd00::5]:/x",
            "sftp://[fd00::5]22/x",
            "sftp://[fd00::5/x",
            "sftp://[]/x",
            // A login as bko-holt's --repo-file refuses it.
            "rest:http://a@b@nas/x",
            "rest:http://a%4@nas/x",
            "rest:http://a%g0@nas/x",
            "rest:http://a%0g@nas/x",
            "rest:http://é@nas/x",
            "rest:http://m@nas/x@y",
            "rest:http://m@nas/x?y",
            "rest:http://m@nas/x#y",
            "rest:http://m@nas/x\\y",
            "rest:http://m@nas/a\u{a0}b",
        ] {
            assert_eq!(place(bad), None, "{bad}");
        }
    }

    #[test]
    fn local_paths_and_what_every_address_keeps_to() {
        // autorewritten
        for url in ["/mnt/backup/repo", "/", "/mnt/a\u{a0}b"] {
            let local = Place {
                url: url.to_string(),
                host: None,
                port: 0,
            };
            assert_eq!(place(url), Some(local.clone()));
            assert_eq!(place(&format!("\u{a0} {url}\n")), Some(local), "trimmed");
        }
        for start in ["/", "sftp://nas/", "rest:http://nas/"] {
            for c in [' ', '\t', '\n', '\u{7f}', '\u{9b}'] {
                assert_eq!(place(&format!("{start}a{c}b")), None, "{start} {c:?}");
            }
            // The limit is in bytes, the white space around it not counted.
            let longest = format!("{start}é{}", "x".repeat(254 - start.len()));
            assert_eq!(longest.len(), 256);
            assert_eq!(place(&format!(" {longest} ")).unwrap().url, longest);
            assert_eq!(place(&format!("{longest}x")), None, "{start}");
        }
        let user = "u".repeat(64);
        assert!(place(&format!("sftp://{user}@nas/x")).is_some());
        assert_eq!(place(&format!("sftp://{user}u@nas/x")), None);
        assert!(place(&format!("rest:http://{user}u@nas/x")).is_some());
    }

    /// bko-backup's setup takes the rest-server addresses this opens and no
    /// other (backup/src/config.rs, `rescue_opens`), by the same table.
    #[test]
    fn addresses_bko_backup_takes() {
        // autorewritten
        let holt = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../holt/tests/rest-addresses.txt"
        );
        let table = match std::fs::read_to_string(holt) {
            Ok(t) => t,
            Err(e) => {
                return eprintln!(
                    "{holt}: {e}: the addresses aren't compared (build from a repo-shaped tree with holt/tests to)"
                );
            }
        };
        for l in table.lines().filter(|l| !l.starts_with('#')) {
            let (opens, url) = l.split_once(' ').unwrap();
            assert_eq!(place(url).is_some(), opens == "yes", "{l}");
        }
    }

    #[test]
    fn an_sftp_address_for_opendal() {
        // autorewritten
        assert_eq!(
            sftp("sftp://bko@nas.local:2222/backotter/lovelace"),
            Some(Sftp {
                user: Some("bko".into()),
                host: "nas.local".into(),
                port: 2222,
                root: "/backotter/lovelace".into()
            })
        );
        let s = sftp(" sftp://nas.local//srv//bko/").unwrap();
        assert_eq!(s.root, "/srv//bko/", "from / either way");
        assert_eq!(s.user, None);
        for other in ["rest:http://h/x", "/srv/x", "sftp://nas/"] {
            assert_eq!(sftp(other), None, "{other}");
        }
    }

    /// The run `cat config` on URL.
    fn cat_config(url: &str, key: Option<&str>, login: Option<&str>) -> Cmd {
        // autorewritten
        cmd(
            Path::new("/r"),
            url,
            Path::new("/run/s/password"),
            &["cat", "config"],
            10,
            key.map(Path::new),
            login.map(Path::new),
        )
    }

    /// Its variables, as `NAME=VALUE`.
    fn env(c: &Cmd) -> Vec<String> {
        c.env.iter().map(|(k, v)| format!("{k}={v}")).collect()
    }

    #[test]
    fn the_command_line() {
        // autorewritten
        let c = cat_config("sftp://nas.local/backotter/lovelace", None, None);
        assert_eq!(
            c.line(),
            "/r --repository opendal:sftp --password-file /run/s/password --no-progress cat config"
        );
        assert_eq!(
            env(&c),
            [
                "OPENDAL_ENDPOINT=ssh://nas.local:22",
                "OPENDAL_ROOT=/backotter/lovelace",
                "OPENDAL_KNOWN_HOSTS_STRATEGY=strict",
                "OPENDAL_USER=root"
            ]
        );
        assert_eq!(
            (c.stdout_max, c.timeout_ms, c.repo_file),
            (10, 300_000, None)
        );
        // A bare IPv6 address: opendal's ssh takes the port after the last
        // colon, so the port is always written.
        let c = cat_config("sftp://bko@[fd00::5]/x", Some("/run/k/ssh-key"), None);
        assert_eq!(
            env(&c),
            [
                "OPENDAL_ENDPOINT=ssh://fd00::5:22",
                "OPENDAL_ROOT=/x",
                "OPENDAL_KNOWN_HOSTS_STRATEGY=strict",
                "OPENDAL_USER=bko",
                "OPENDAL_KEY=/run/k/ssh-key"
            ]
        );
        // Anything else as it was, even one `place` refuses, no variables.
        for url in ["rest:https://b.example/x", "/srv/x", " s3:x "] {
            let c = cat_config(url, Some("/k"), None);
            assert_eq!(
                c.line(),
                format!(
                    "/r --repository {url} --password-file /run/s/password --no-progress cat config"
                )
            );
            assert!(c.env.is_empty(), "{url}");
        }
    }

    #[test]
    fn with_a_login_file_no_address_is_in_the_arguments() {
        let c = cat_config("rest:https://m@b.example/x", None, Some("/run/s/login"));
        assert_eq!(
            c.line(),
            "/r --password-file /run/s/password --no-progress cat config"
        );
        assert_eq!(c.repo_file.as_deref(), Some(Path::new("/run/s/login")));
        assert!(c.env.is_empty());
    }

    /// A run that ended with exit CODE and STDERR.
    fn ended(code: i32, stderr: &str) -> Output {
        Output {
            code: Some(code),
            stderr: stderr.as_bytes().to_vec(),
            ..Output::default()
        }
    }

    #[test]
    fn why_a_login_failed() {
        // autorewritten
        for (stderr, why) in [
            (
                "failed to connect to the remote host: No ED25519 host key is known for nas.local and you have requested strict checking.\nHost key verification failed.",
                LoginWhy::KeyUnknown,
            ),
            ("Host key is known for", LoginWhy::KeyUnknown),
            ("Host key verification failed.", LoginWhy::KeyUnknown),
            (
                "@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@\nHost key verification failed.",
                LoginWhy::KeyChanged,
            ),
            (
                "Host key for nas.local has changed and you have requested strict checking.\nHost key verification failed.",
                LoginWhy::KeyChanged,
            ),
            // Half of those words isn't it.
            ("The configuration has changed", LoginWhy::Other),
            ("Offending host key for nas.local", LoginWhy::Other),
            (
                "failed to connect to the remote host: bko@nas.local: Permission denied (publickey,password).",
                LoginWhy::Refused,
            ),
            ("Authentication failed.", LoginWhy::Refused),
            ("Too many authentication failures", LoginWhy::Refused),
            (
                "Permission denied\nHost key verification failed.",
                LoginWhy::KeyUnknown,
            ),
            ("no matching host key type found", LoginWhy::Other),
            ("ssh error", LoginWhy::Other),
        ] {
            assert_eq!(login_why(&ended(1, stderr)), why, "{stderr}");
        }
    }

    #[test]
    fn what_rustic_said() {
        // autorewritten
        for (stderr, code) in [
            (
                "[ERROR] The password that has been entered, seems to be incorrect. No suitable key found for the given password. [C002]",
                Code::WrongPassword,
            ),
            ("error [C002]", Code::WrongPassword),
            ("No suitable key found", Code::WrongPassword),
            ("incorrect password", Code::WrongPassword),
            ("Host key verification failed.", Code::LoginFailed),
            (
                "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!",
                Code::LoginFailed,
            ),
            ("bko@nas: Permission denied (publickey).", Code::LoginFailed),
            ("Authentication failed.", Code::LoginFailed),
            ("Too many authentication failures", Code::LoginFailed),
            (
                "no matching host key type found. Their offer: ssh-rsa",
                Code::LoginFailed,
            ),
            (
                "ssh: connect to host nas.local port 22: Connection refused",
                Code::Unreachable,
            ),
            ("No route to host", Code::Unreachable),
            ("Network is unreachable", Code::Unreachable),
            ("Connection timed out", Code::Unreachable),
            ("ssh: Could not resolve hostname nas", Code::Unreachable),
            ("nas: Name or service not known", Code::Unreachable),
            ("Temporary failure in name resolution", Code::Unreachable),
            ("nodename nor servname provided", Code::Unreachable),
            (
                "No repository config file found for `x`. Please check the repository.",
                Code::NotFound,
            ),
            ("No such file or directory (os error 2)", Code::NotFound),
            ("404 Not Found", Code::NotFound),
            ("thread 'main' panicked", Code::Error),
            ("", Code::Error),
            // More than one: the first in `MARKERS`, not in the text.
            ("not found: Connection refused", Code::Unreachable),
            ("Connection refused. Permission denied", Code::LoginFailed),
            ("Permission denied. [C002]", Code::WrongPassword),
        ] {
            assert_eq!(classify(&ended(1, stderr)), Some(code), "{stderr}");
            let signal = Output {
                code: None,
                ..ended(1, stderr)
            };
            assert_eq!(classify(&signal), Some(code), "by a signal: {stderr}");
        }
    }

    #[test]
    fn how_a_run_ended_goes_before_what_it_said() {
        // autorewritten
        let refused = "Permission denied";
        assert_eq!(classify(&ended(0, "")), None);
        let done = Output {
            timed_out: true,
            ..ended(0, refused)
        };
        assert_eq!(classify(&done), None, "it was done all the same");
        let late = Output {
            code: None,
            timed_out: true,
            too_big: true,
            ..ended(1, refused)
        };
        assert_eq!(classify(&late), Some(Code::Unreachable));
        for exit in [0, 1] {
            let too_big = Output {
                too_big: true,
                ..ended(exit, refused)
            };
            assert_eq!(classify(&too_big), Some(Code::Error), "exit {exit}");
        }
        assert_eq!(
            classify(&Output::failed_to_start("No such file".into())),
            Some(Code::Error),
            "a missing rustic-bko isn't a missing repository"
        );
        let never = Output {
            not_started: Some(String::new()),
            ..ended(0, refused)
        };
        assert_eq!(classify(&never), Some(Code::Error));
    }

    #[test]
    fn code_names() {
        // autorewritten
        for (code, name) in [
            (Code::Unreachable, "repo_unreachable"),
            (Code::NotFound, "repo_not_found"),
            (Code::LoginFailed, "repo_login_failed"),
            (Code::WrongPassword, "wrong_password"),
            (Code::IdMismatch, "repo_id_mismatch"),
            (Code::Error, "repo_error"),
        ] {
            assert_eq!(code.name(), name);
        }
    }

    #[test]
    fn the_repositorys_id() {
        // autorewritten
        assert_eq!(
            config_id(br#"{"version":2,"id":"FB1E7EC987523D2C0000","chunker_polynomial":"1"}"#)
                .as_deref(),
            Some("fb1e7ec987523d2c0000")
        );
        for none in ["", "{}", r#"{"id":7}"#] {
            assert_eq!(config_id(none.as_bytes()), None, "{none}");
        }
        assert_eq!(config_id(b"{\"id\":\"fb1e7ec9\",\"x\":\"\xff\"}"), None);
        let of = |id: &str| config_id(format!(r#"{{"id":"{id}"}}"#).as_bytes());
        for id in ["a3f90000".to_string(), "a".repeat(128)] {
            assert_eq!(of(&id), Some(id));
        }
        for bad in ["a3f9", "a3f9000", "a3f9000g", " a3f90000", &"a".repeat(129)] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_sticks_id_against_the_repositorys() {
        // autorewritten
        let r = Some("fb1e7ec987523d2c0000");
        for (stick, repo, found) in [
            (Some("fb1e7ec987523d2c"), r, IdCheck::Matches),
            (Some(" FB1E7EC9\u{a0}"), r, IdCheck::Matches),
            (r, r, IdCheck::Matches),
            (Some("deadbeef"), r, IdCheck::Differs),
            // Longer than the repository's, or not from its start.
            (Some("fb1e7ec987523d2c00000"), r, IdCheck::Differs),
            (Some("87523d2c"), r, IdCheck::Differs),
            // Too short to say, or no ID: fails closed.
            (Some("a3f9"), r, IdCheck::CantCheck),
            (Some("fb1e7ec"), r, IdCheck::CantCheck),
            (Some("not-hex-at-all"), r, IdCheck::CantCheck),
            // No readable id in the repository's config.
            (Some("fb1e7ec987523d2c"), None, IdCheck::CantCheck),
            (None, r, IdCheck::NoneKept),
            (Some(""), None, IdCheck::NoneKept),
            (Some(" \n"), r, IdCheck::NoneKept),
        ] {
            assert_eq!(id_check(stick, repo), found, "{stick:?} {repo:?}");
        }
    }

    /// A backup with these TAGS.
    fn tagged(tags: &[&str]) -> Snap {
        // autorewritten
        Snap {
            id: "ab".into(),
            time: 0,
            offset: 0,
            hostname: "x".into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            bytes: None,
            path: Some("/".into()),
            original: None,
        }
    }

    #[test]
    fn what_a_backups_tags_say_it_lacks() {
        // autorewritten
        for (tag, gap, mark) in [
            ("partial:3", Gap::Partial(Some(3)), "incomplete"),
            // No count it can read: partial all the same.
            ("partial:x", Gap::Partial(None), "incomplete"),
            ("partial:", Gap::Partial(None), "incomplete"),
            ("partial:3:4", Gap::Partial(None), "incomplete"),
            ("excluded:/home", Gap::LeftOut("/home".into()), "incomplete"),
            (
                "unlisted:boot-environments",
                Gap::Unlisted("boot environments".into()),
                "incomplete",
            ),
            (
                "excluded:/srv/a:b",
                Gap::LeftOut("/srv/a:b".into()),
                "incomplete",
            ),
            (
                "excluded:vg0/scratch",
                Gap::LeftOut("vg0/scratch".into()),
                "incomplete",
            ),
            (
                "left-empty:sda3",
                Gap::Chosen("the partition sda3".into()),
                "incomplete",
            ),
            ("restore-refused", Gap::Refused, "incomplete"),
            ("restore-asks", Gap::Asks, "incomplete"),
            ("degraded:md0", Gap::Degraded("md0".into()), "degraded"),
        ] {
            let x = tagged(&["weekly", tag]);
            assert_eq!((x.gaps(), x.mark()), (vec![gap], Some(mark)), "{tag}");
        }
        for tag in [
            "weekly",
            "partial",
            "degraded",
            "excluded",
            "bko-unchecked",
            "restore-other",
            "restore-refused:x",
            "x:partial:3",
        ] {
            let x = tagged(&[tag]);
            assert_eq!((x.gaps(), x.mark()), (vec![], None), "{tag}");
        }
        // What the person left out, and what wasn't open when it was made.
        // A backup from before 2027 doesn't say which its paths were.
        assert_eq!(
            tagged(&["excluded:/home", "excluded:/data"]).gaps(),
            [Gap::LeftOut("/home".into()), Gap::LeftOut("/data".into())]
        );
        assert_eq!(
            tagged(&[
                "excluded:/home",
                "chosen:/home",
                "excluded:/data",
                "not-open:/data",
                "excluded:pve/vm",
                "chosen:pve/vm",
                "excluded:zroot/vm",
            ])
            .gaps(),
            [
                Gap::Chosen("/home".into()),
                Gap::LeftOut("/data".into()),
                Gap::Chosen("pve/vm".into()),
                Gap::LeftOut("zroot/vm".into()),
            ]
        );
        // Files missing outweigh the array.
        let both = tagged(&["degraded:md0", "partial:1"]);
        assert_eq!(both.mark(), Some("incomplete"));
        assert_eq!(
            both.gaps(),
            [Gap::Degraded("md0".into()), Gap::Partial(Some(1))],
            "in the tags' order"
        );
        assert_eq!(
            tagged(&["degraded:md0", "degraded:tank"]).mark(),
            Some("degraded")
        );
    }

    /// A repository's text: no control character reaches a screen, and no
    /// name fills it.
    #[test]
    fn names_in_tags_are_cleaned() {
        // autorewritten
        assert_eq!(
            tagged(&["excluded:/a\u{1b}[31mb", "degraded:a\u{1b}b"]).gaps(),
            [Gap::LeftOut("/a?[31mb".into()), Gap::Degraded("a?b".into())]
        );
        let (fits, cut) = ("x".repeat(40), format!("{}>", "x".repeat(39)));
        assert_eq!(
            tagged(&[&format!("excluded:{fits}"), &format!("excluded:{fits}x")]).gaps(),
            [Gap::LeftOut(fits), Gap::LeftOut(cut)]
        );
    }

    #[test]
    fn unchecked_and_short_id() {
        // autorewritten
        assert!(tagged(&["weekly", "bko-unchecked"]).unchecked());
        assert!(!tagged(&["weekly", "bko-unchecked2"]).unchecked());
        for (id, short) in [
            ("a7f3c90100", "a7f3c901"),
            ("ab", "ab"),
            ("é\u{1b}3456789", "é?345678"),
        ] {
            let x = Snap {
                id: id.into(),
                ..tagged(&[])
            };
            assert_eq!(x.short_id().as_str(), short);
        }
    }

    #[test]
    fn snapshot_lists() {
        // autorewritten
        let grouped = br#"[{"group_key":{"hostname":"lovelace"},"snapshots":[
            {"time":"2026-11-21T02:00:00.5+01:00","hostname":"lovelace","tags":[],"id":"3be04d2a11","summary":{"total_bytes_processed":61000000000}},
            {"time":"2026-11-22T02:00:00+01:00","hostname":"lovelace","tags":["weekly"],"id":"A7f3c90100","original":"0c"},
            {"time":"bad","id":"00"}]},
            {"time":"2026-11-20T00:00:00Z","id":"ab"}, 7, {"snapshots":7}]"#;
        let (s, bad) = snapshots(grouped).unwrap();
        assert_eq!((s.len(), bad), (3, 3), "one group's, and one by itself");
        assert_eq!(
            s[0],
            Snap {
                id: "A7f3c90100".into(),
                time: 1_795_309_200,
                offset: 3600,
                hostname: "lovelace".into(),
                tags: vec!["weekly".into()],
                bytes: None,
                path: None,
                original: Some("0c".into()),
            },
            "newest first"
        );
        assert_eq!(s[1].bytes, Some(61_000_000_000));
        assert_eq!((s[2].id.as_str(), s[2].hostname.as_str()), ("ab", ""));
        for (stdout, why) in [
            (&b"[\xff]"[..], "not UTF-8"),
            (
                b"",
                r#"not JSON: ParseError { offset: 0, message: "unexpected end" }"#,
            ),
            (b"{}", "not a list"),
        ] {
            assert_eq!(snapshots(stdout), Err(why.to_string()));
        }
    }

    /// Newest first by the instant, not the local time; then by ID; then as
    /// listed.
    #[test]
    fn the_order_of_the_list() {
        // autorewritten
        let list = br#"[
            {"time":"2026-11-22T09:00:00+09:00","id":"01"},
            {"time":"2026-11-22T01:00:00Z","id":"cc","hostname":"second"},
            {"time":"2026-11-22T02:00:00+01:00","id":"cc","hostname":"first"},
            {"time":"2026-11-22T01:00:00Z","id":"bb"},
            {"time":"2026-11-22T01:00:00Z","id":"DD"}]"#;
        let (s, _) = snapshots(list).unwrap();
        let order: Vec<_> = s.iter().map(|x| (&*x.id, &*x.hostname)).collect();
        assert_eq!(
            order,
            [
                ("DD", ""),
                ("bb", ""),
                ("cc", "second"),
                ("cc", "first"),
                ("01", "")
            ]
        );
        // Enough of them that an unstable sort would mix them.
        let entry = |i: usize| {
            let id = i % 2;
            format!(r#"{{"time":"2026-11-22T01:00:00Z","id":"{id}","hostname":"{i}"}}"#)
        };
        let many: Vec<String> = (0..64).map(entry).collect();
        let (s, _) = snapshots(format!("[{}]", many.join(",")).as_bytes()).unwrap();
        let order: Vec<usize> = s.iter().map(|x| x.hostname.parse().unwrap()).collect();
        let evens_then_odds: Vec<usize> = (0..64).step_by(2).chain((1..64).step_by(2)).collect();
        assert_eq!(order, evens_then_odds);
    }

    #[test]
    fn a_snapshots_id_and_tags() {
        // autorewritten
        let list = |id: &str, tags: &str| {
            let json = format!(r#"[{{"time":"2026-11-22T01:00:00Z","id":"{id}","tags":{tags}}}]"#);
            snapshots(json.as_bytes()).unwrap()
        };
        for (id, ones) in [
            ("a".to_string(), 1),
            ("a".repeat(128), 1),
            ("a".repeat(129), 0),
            (String::new(), 0),
            ("xy".to_string(), 0),
        ] {
            let (s, bad) = list(&id, "[]");
            assert_eq!((s.len(), bad), (ones, 1 - ones), "{id}");
        }
        for (tags, want) in [
            (r#"["a","",7,"b,c"]"#, &["a", "", "b,c"][..]),
            // One string of them.
            (r#""a,,b, c""#, &["a", "b", " c"]),
            (r#""""#, &[]),
            ("7", &[]),
        ] {
            assert_eq!(list("ab", tags).0[0].tags, want, "{tags}");
        }
    }

    /// A snapshot of PATHS (JSON) with LABEL, as `snapshots --json` lists it.
    fn listed(paths: &str, label: &str) -> (Vec<Snap>, usize) {
        snapshots(format!(r#"[{{"time":"2026-12-22T01:00:00Z","label":"{label}","paths":{paths},"hostname":"x","tags":["bko-unchecked"],"id":"ab"}}]"#).as_bytes()).unwrap()
    }

    #[test]
    fn where_a_snapshots_system_is() {
        // autorewritten
        for (paths, want) in [
            (r#"["/"]"#, Some("/")),
            (r#"["/mnt/bko-src"]"#, Some("/mnt/bko-src")),
            // What bko-stick-backup merges in.
            (r#"["/","/run/bko-esp"]"#, Some("/")),
            (r#"["/","/run/bko-be"]"#, Some("/")),
            (
                r#"["/","/.bko-holt/raw","/.bko-holt/raw/pve/vm-101-disk-0.img","/.bko-holt/rawpart/x.img","/run/bko-be","/run/bko-esp"]"#,
                Some("/"),
            ),
            (r#"["/run/bko-esp","/"]"#, Some("/")),
            // Any other mix.
            (r#"["/","/home"]"#, None),
            (r#"["/","/home","/run/bko-esp"]"#, None),
            (r#"["/","/run/bko-espx"]"#, None),
            (r#"["/","/run"]"#, None),
            (r#"["/mnt/bko-src","/run/bko-esp"]"#, None),
            (r#"["/","/run/bko-esp",7]"#, None),
            ("[]", None),
            ("null", None),
            // One that can't be a folder's.
            (r#"["home"]"#, None),
            (r#"["/a\nb"]"#, None),
        ] {
            let (s, bad) = listed(paths, "");
            assert_eq!((s.len(), bad), (1, 0), "{paths}");
            assert_eq!(s[0].path.as_deref(), want, "{paths}");
        }
    }

    #[test]
    fn what_a_stopped_backup_left_is_no_backup() {
        // autorewritten
        for (paths, label) in [
            (r#"["/.bko-holt/raw/pve/vm-101-disk-0.img"]"#, "bko-raw"),
            // By its label alone too.
            (r#"["/"]"#, "bko-raw"),
            (r#"["/run/bko-esp"]"#, ""),
            (r#"["/run/bko-be"]"#, ""),
            (r#"["/run/bko-be","/.bko-holt/raw"]"#, ""),
        ] {
            assert_eq!(listed(paths, label), (Vec::new(), 0), "{paths} {label}");
        }
        assert_eq!(listed(r#"["/"]"#, "bko-rawx").0.len(), 1);
        // One that wouldn't parse isn't counted either.
        let (none, bad) = snapshots(br#"[{"label":"bko-raw","id":"?"}]"#).unwrap();
        assert_eq!((none.len(), bad), (0, 0));
    }
}
