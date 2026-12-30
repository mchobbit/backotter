//! The password in a repository's address: what load and report-bug hide of
//! an address they were given.  Where a password ends is no guess: it is all
//! from the `:` after the login name to the last `@` (to the address's end
//! where an `item` is in it), so a folder with an `@` after a port goes with it
//! (`https://nas:80/me@home`).  An address in the text of others, which may be
//! anyone's, is `load::plan::text_repo_redacted`'s.

/// The kinds of repository that may have a login name right after them.
const KINDS: [&str; 6] = ["rest", "s3", "sftp", "https", "http", "ssh"];
/// The kinds of a folder, a remote or a bucket: after them a login name is
/// only in a URL.
const NO_LOGIN: [&str; 7] = ["local", "rclone", "b2", "opendal", "swift", "azure", "gs"];

/// The first item with a secret in TEXT, a `NAME=VALUE` with `pass` or
/// `secret` in its NAME, in any case: where that word begins, and where the
/// VALUE does.  With nothing after its `=` it is none.
pub(crate) fn item(text: &str) -> Option<(usize, usize)> {
    // autorewritten
    const WORDS: [&str; 2] = ["pass", "secret"];
    let low = text.to_ascii_lowercase();
    // Most texts have neither: no need to look at each `=`.
    if !WORDS.iter().any(|word| low.contains(word)) {
        return None;
    }
    low.match_indices('=').find_map(|(equals, _)| {
        let before = &low[..equals];
        let others = before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let name = &before[others.len()..];
        let word = WORDS.iter().filter_map(|word| name.find(word)).min()?;
        let value = equals + 1;
        (value < low.len()).then_some((others.len() + word, value))
    })
}

/// Where in REPO its password is, from and to, and before that where its key
/// begins, which says that it is one: the `:`, or the `pass` or `secret` of an
/// `item` (a remote's).  With an `item` all to REPO's end is hidden, from
/// whichever of the two is first.
fn password(repo: &str) -> Option<(usize, usize, usize)> {
    let login = login_password(repo);
    let Some(item) = item(repo) else {
        return login;
    };
    let (key_at, from) = login.map_or(item, |(colon, from, _)| item.min((colon, from)));
    Some((key_at, from, repo.len()))
}

/// Whether REPO is an sftp address load takes, with a login name: it has no
/// password, whatever is in its folder.
pub(crate) fn is_plain_sftp(repo: &str) -> bool {
    // (`parse` gives a login name where REPO has none.)
    match crate::sftp::parse(repo) {
        Some(Ok(sftp)) => repo.starts_with(&format!("sftp://{}@", sftp.user)),
        _ => false,
    }
}

/// `password`, of the one after a login name.
fn login_password(repo: &str) -> Option<(usize, usize, usize)> {
    // autorewritten
    if is_plain_sftp(repo) {
        return None;
    }
    // As long as REPO, so a place in it is the same place in REPO.
    let low = repo.to_ascii_lowercase();
    let mut address = low.as_str();
    while let Some(rest) = after_kind(address, &KINDS) {
        address = rest;
    }
    let no_login = after_kind(address, &NO_LOGIN).is_some();
    let url = address.split_once("://");
    let login = match url {
        None if no_login || low.starts_with(['/', '.']) => return None,
        // (After a kind with no login name, its own `:` is in SCHEME.)
        Some((scheme, rest)) if no_login || !scheme.contains([':', '@']) => rest,
        // (After a `:` or an `@`, the `://` may be in the password.)
        _ => address,
    };
    let (_, after) = login.split_once(':')?;
    // `sftp:HOST:/FOLDER`.
    if url.is_none() && after.starts_with('/') {
        return None;
    }
    let from = low.len() - after.len();
    let to = from + after.rfind('@')?;
    Some((from - 1, from, to))
}

/// What follows `KIND:` in ADDRESS, where that begins with one of KINDS.  A
/// URL's scheme (`https://`) is none.
fn after_kind<'a>(address: &'a str, kinds: &[&str]) -> Option<&'a str> {
    kinds
        .iter()
        .find_map(|kind| address.strip_prefix(kind)?.strip_prefix(':'))
        .filter(|rest| !rest.starts_with("//"))
}

/// REPO, an address, with its password as `REDACTED`.
pub(crate) fn shown(repo: &str) -> String {
    match password(repo) {
        Some((_, from, to)) => format!("{}REDACTED{}", &repo[..from], &repo[to..]),
        None => repo.to_string(),
    }
}

/// Whether REPO has `REDACTED` for its password, as a run's record has it:
/// it isn't the address the run was given.
pub(crate) fn is_hidden(repo: &str) -> bool {
    repo.match_indices("REDACTED").any(|(at, redacted)| {
        let before = repo[..at].trim_end_matches(['"', '\'']);
        let is_value = before.is_empty() || before.ends_with([':', '=']);
        // A report's name for something is longer: `REDACTED1`.
        let is_whole = !repo[at + redacted.len()..].starts_with(char::is_alphanumeric);
        is_value && is_whole
    })
}

/// A, an argument that load refuses, as its message and a report show it: a
/// flag's name or a .json layout; all else may be a password.
pub(crate) fn refused(a: &str) -> String {
    // autorewritten
    let (flag, value) = match a.split_once('=') {
        Some((flag, _)) => (flag, "=REDACTED"),
        None => (a, ""),
    };
    let is_short = flag.len() == 2 && flag.starts_with('-');
    let is_long = flag
        .strip_prefix("--")
        .is_some_and(|name| name.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'));
    if is_short || is_long {
        return format!("{flag}{value}");
    }

    let extension = std::path::Path::new(a).extension();
    let is_layout = extension.is_some_and(|e| e == "json") && !a.contains(['@', ':']);
    if is_layout { a } else { "REDACTED" }.to_string()
}

/// The passwords of a load run's arguments, to hide in what the run said:
/// each only where it stands as in its address (`:PASSWORD@`), never as a
/// word, which would name it where a server or a folder is the same word.
#[derive(Default)]
pub(crate) struct Known(Vec<(String, String)>);

impl Known {
    pub(crate) fn of(args: &[String]) -> Self {
        let json = |s: &str| {
            let mut j = String::new();
            crate::json::escape(s, &mut j);
            j[1..j.len() - 1].to_string()
        };
        let mut all = Vec::new();
        for (i, a) in args.iter().enumerate() {
            // `--key-file secret=/FILE` has no password.
            if i > 0 && args[i - 1] == "--key-file" {
                continue;
            }
            // A flag's value: `--repo=ADDRESS`, `-rADDRESS`.
            let value = a.split_once('=').map(|(_, v)| v).or(a.get(2..));
            let mut rest = value.filter(|_| a.starts_with('-')).unwrap_or(a);
            // On from each `:`, as an archiver leaves out the kind.
            while let Some((k, from, to)) = password(rest) {
                let (key, password) = (&rest[k..from], &rest[from..to]);
                let end = if to < rest.len() { "@" } else { "" };
                // Go quotes a URL to its `#` only.
                let cut = password.split_once('#').map(|(start, _)| (start, "\""));
                for (password, end) in [(password, end)].into_iter().chain(cut) {
                    if password.is_empty() {
                        continue;
                    }
                    let said = format!("{key}{password}{end}");
                    let hidden = format!("{key}REDACTED{end}");
                    let shell = said.replace('\'', "'\\''");
                    for mut form in [(said, hidden.clone()), (shell, hidden)] {
                        // An error's `{:?}` in an event in an attached file.
                        for _ in 0..4 {
                            all.push(form.clone());
                            form = (json(&form.0), json(&form.1));
                        }
                    }
                }
                rest = &rest[from..];
            }
        }
        Self(all)
    }

    /// TEXT without them.
    pub(crate) fn hide(&self, text: &str) -> String {
        let hide = |t: String, (said, hidden): &(String, String)| t.replace(said, hidden);
        self.0.iter().fold(text.to_string(), hide)
    }
}
