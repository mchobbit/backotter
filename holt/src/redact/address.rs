//! The password in a repository's address: what load and report-bug hide of
//! an address they were given.  No guess at where a password ends: from the
//! `:` after the login name to the last `@`, so a folder with an `@` after a
//! port goes with it (`https://nas:80/me@home`).  An address in the text of
//! others, which may be anyone's, is `load::plan::text_repo_redacted`'s.

/// The kinds of repository that may have a login name after them.
const KINDS: [&str; 6] = ["rest", "s3", "sftp", "https", "http", "ssh"];
/// The kinds of a folder, a remote or a bucket: a login name is only in a
/// URL after them.
const NO_LOGIN: [&str; 7] = ["local", "rclone", "b2", "opendal", "swift", "azure", "gs"];

/// Where in TEXT the first `pass=` or `secret=` item is, its name and its
/// value.
pub(crate) fn item(text: &str) -> Option<(usize, usize)> {
    let low = text.to_ascii_lowercase();
    ["pass", "secret"]
        .iter()
        .flat_map(|key| low.match_indices(key))
        .filter_map(|(k, _)| {
            let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let eq = k + low[k..].find(|c| !name(c))?;
            (low[eq..].starts_with('=') && eq + 1 < low.len()).then_some((k, eq + 1))
        })
        .min()
}

/// Where in REPO its password is, and before that where what says it is one
/// begins: the `:`, or a remote's `item`, which is hidden to REPO's end.
fn password(repo: &str) -> Option<(usize, usize, usize)> {
    let login = login_password(repo, &repo.to_ascii_lowercase());
    let Some(item) = item(repo) else {
        return login;
    };
    let (k, from) = login.map_or(item, |(k, from, _)| item.min((k, from)));
    Some((k, from, repo.len()))
}

/// Whether REPO is an sftp address load takes, with a login name: it has no
/// password, whatever is in its folder.
pub(crate) fn is_plain_sftp(repo: &str) -> bool {
    let sftp = crate::sftp::parse(repo).and_then(Result::ok);
    sftp.is_some_and(|s| repo.starts_with(&format!("sftp://{}@", s.user)))
}

/// `password`, of the one after a login name.  LOW is REPO in lower case.
fn login_password(repo: &str, low: &str) -> Option<(usize, usize, usize)> {
    if is_plain_sftp(repo) {
        return None;
    }
    let begins = |at: usize, kind: &str| {
        let rest = low[at..].strip_prefix(kind)?.strip_prefix(':')?;
        (!rest.starts_with("//")).then_some(at + kind.len() + 1)
    };
    let mut at = 0;
    while let Some(next) = KINDS.iter().find_map(|kind| begins(at, kind)) {
        at = next;
    }
    let remote = NO_LOGIN.iter().any(|kind| begins(at, kind).is_some());
    let is_url = low[at..].contains("://");
    if !is_url && (remote || low.starts_with(['/', '.'])) {
        return None;
    }
    // Not a `://` in the password.
    let scheme = low[at..].find("://").map(|k| at + k);
    if let Some(sep) = scheme.filter(|&sep| remote || !low[at..sep].contains([':', '@'])) {
        at = sep + 3;
    }
    let colon = at + repo[at..].find(':')?;
    let last = repo.rfind('@').filter(|&last| last > colon)?;
    // `sftp:HOST:/FOLDER`.
    let folder = !is_url && repo[colon + 1..].starts_with('/');
    (!folder).then_some((colon, colon + 1, last))
}

/// REPO, an address, with its password as `REDACTED`.
pub(crate) fn shown(repo: &str) -> String {
    password(repo).map_or_else(
        || repo.to_string(),
        |(_, from, to)| format!("{}REDACTED{}", &repo[..from], &repo[to..]),
    )
}

/// Whether REPO has `REDACTED` for its password, as a run's record has it:
/// it isn't the address the run was given.
pub(crate) fn is_hidden(repo: &str) -> bool {
    repo.match_indices("REDACTED").any(|(k, hidden)| {
        let before = repo[..k].trim_end_matches(['"', '\'']);
        // (Not a report's name for something, `REDACTED1`.)
        let word = !repo[k + hidden.len()..].starts_with(char::is_alphanumeric);
        word && (before.is_empty() || before.ends_with([':', '=']))
    })
}

/// A, an argument that load refuses, as its message and a report show it: a
/// flag's name or a .json layout; all else may be a password.
pub(crate) fn refused(a: &str) -> String {
    let (flag, value) = a.split_once('=').map_or((a, ""), |(f, _)| (f, "=REDACTED"));
    let long = flag
        .strip_prefix("--")
        .is_some_and(|name| name.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'));
    let json = std::path::Path::new(a)
        .extension()
        .is_some_and(|e| e == "json");
    if long || flag.len() == 2 && flag.starts_with('-') {
        format!("{flag}{value}")
    } else if json && !a.contains(['@', ':']) {
        a.to_string()
    } else {
        "REDACTED".into()
    }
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
