//! An sftp repository as rustic-bko reads one (holt-json.md's open
//! question 49, approved 2026-12-10 by the user).
//!
//! rustic-bko has no `sftp:` backend of its own: an `sftp://` address goes
//! to opendal's sftp service, `--repository opendal:sftp`, its options in
//! `OPENDAL_*` variables (rustic's `process_config` reads them): the
//! endpoint, the root, the login name, the key file (`--ssh-key`) and the
//! strict known-hosts check.  bko-rescue makes the same translation for
//! its own runs (rescue/src/app/repo.rs, `sftp_env`).
//!
//! - Keys only: no password login.  The key stays in its file; only its
//!   path is passed.
//! - The server's key must be in root's `known_hosts` already (bko-rescue's
//!   host-key screen puts it there, in RAM): bko-holt adds none and asks
//!   nothing, and an unknown key fails.
//! - The path is always from `/` (opendal's root is absolute), not from the
//!   login's home as restic's `sftp:` takes it (backup-store.md,
//!   stick-config.md).
//! - The login name is the address's (`sftp://USER@HOST/...`), else root.
//! - opendal makes each folder of the root that isn't there when it
//!   connects (left so: no fork patch), so a path typed wrong leaves empty
//!   folders on the server and then finds no repository there.
//!
//! restic-bko keeps its own `sftp:` backend: for it an address goes as it
//! is, and `--ssh-key` is refused.

/// rustic-bko's repository for an sftp address.
pub const REPOSITORY: &str = "opendal:sftp";

/// The login name when the address names none.
pub const DEFAULT_USER: &str = "root";

/// The longest address taken (a line, as bko-rescue's field holds).
const URL_MAX: usize = 4096;

/// An sftp address's parts, as opendal's sftp service takes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sftp {
    pub user: String,
    pub host: String,
    pub port: u16,
    /// The folder, from `/`.
    pub root: String,
}

/// A login name ssh takes as it is: letters, digits, `.`, `_`, `-`, not
/// first (bko-rescue's rule).
fn plain_user(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 64
        && !u.starts_with('-')
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A host name or address ssh takes as it is: letters, digits, `.`, `-`,
/// `:` and `_`, not starting with `-`.
fn plain_host(h: &str) -> bool {
    !h.is_empty()
        && !h.starts_with('-')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
}

/// Whether URL is an `sftp://` address (taken or not by `parse`).
pub fn is_sftp(url: &str) -> bool {
    url.trim_start().starts_with("sftp://")
}

/// `sftp://[USER@]HOST[:PORT]/PATH`'s parts.  None for an address that
/// isn't `sftp://`; Err(why) for one bko-holt can't take: no path, a
/// password in it, a login name or host ssh would read as something else,
/// a port that isn't one, white space or a control character.
pub fn parse(url: &str) -> Option<Result<Sftp, String>> {
    let rest = url.strip_prefix("sftp://")?;
    Some(parse_rest(rest))
}

fn parse_rest(rest: &str) -> Result<Sftp, String> {
    const FORM: &str = "an sftp address is sftp://[USER@]HOST[:PORT]/PATH, its path from /";
    if rest.len() > URL_MAX || rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!("{FORM}, with no spaces or control characters"));
    }
    let Some((auth, path)) = rest.split_once('/') else {
        return Err(format!("{FORM}: it names no path"));
    };
    if path.trim_matches('/').is_empty() {
        return Err(format!("{FORM}: it names no path"));
    }
    let (user, hostport) = match auth.rsplit_once('@') {
        Some((u, _)) if u.contains(':') => {
            return Err(format!(
                "{FORM}: a password goes in no address (bko-holt logs in with a key: --ssh-key FILE)"
            ));
        }
        Some((u, _)) if !plain_user(u) => {
            return Err(format!(
                "{FORM}: the login name is letters, digits, '.', '_' and '-' (not first)"
            ));
        }
        Some((u, hp)) => (u.to_string(), hp),
        None => (DEFAULT_USER.to_string(), auth),
    };
    let bad_port = || format!("{FORM}: its port isn't a number from 1 to 65535");
    let (host, port) = match hostport.strip_prefix('[') {
        Some(v6) => {
            let Some((h, after)) = v6.split_once(']') else {
                return Err(format!("{FORM}: an IPv6 address's ] is missing"));
            };
            let port = match after.strip_prefix(':') {
                Some(p) => p.parse().map_err(|_| bad_port())?,
                None if after.is_empty() => 22,
                None => return Err(bad_port()),
            };
            (h.to_string(), port)
        }
        None => match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().map_err(|_| bad_port())?),
            None => (hostport.to_string(), 22),
        },
    };
    if port == 0 {
        return Err(bad_port());
    }
    if !plain_host(&host) {
        return Err(format!(
            "{FORM}: the host is letters, digits, '.', '-', ':' and '_' (not starting with '-')"
        ));
    }
    Ok(Sftp {
        user,
        host,
        port,
        root: format!("/{}", path.trim_start_matches('/')),
    })
}

/// The variables opendal's sftp service reads (`OPENDAL_` and the
/// option's name), as bko-rescue's `sftp_env` gives them: the endpoint with
/// its port always (opendal's ssh takes `ssh://HOST:PORT`, a bare IPv6
/// address included, the port after its last colon), the root, strict
/// known-hosts checking, the login name and the key file.  A path, never a
/// secret: the key stays in its file.
pub fn env(s: &Sftp, key: Option<&str>) -> Vec<(String, String)> {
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
        ("OPENDAL_USER".to_string(), s.user.clone()),
    ];
    if let Some(k) = key {
        v.push(("OPENDAL_KEY".to_string(), k.to_string()));
    }
    v
}

/// What ARCHIVER is given for REPO: its repository argument, and the
/// variables it runs with.  rustic-bko and an `sftp://` address that
/// `parse` takes: `opendal:sftp` and `env`; anything else as it is, with
/// none (an address `parse` refuses was refused by `check` first).
pub fn archiver_repo(archiver: &str, repo: &str, key: Option<&str>) -> (String, Vec<(String, String)>) {
    if crate::load::rawvol::is_restic(archiver) {
        return (repo.to_string(), Vec::new());
    }
    match parse(repo) {
        Some(Ok(s)) => (REPOSITORY.to_string(), env(&s, key)),
        _ => (repo.to_string(), Vec::new()),
    }
}

/// The checks of `--ssh-key KEY` with `--repo REPO` and ARCHIVER, shared by
/// load, luks-headers and snapshot-layout: why they don't go together, or
/// None.  An `sftp://` address rustic-bko reads must be one `parse` takes;
/// a key is for such an address only, an absolute path.
pub fn check(archiver: &str, repo: Option<&str>, key: Option<&str>) -> Option<String> {
    let restic = crate::load::rawvol::is_restic(archiver);
    if let Some(r) = repo {
        if !restic {
            if let Some(Err(why)) = parse(r) {
                return Some(format!("--repo: {why}"));
            }
        }
    }
    let k = key?;
    if !k.starts_with('/') {
        return Some(format!("--ssh-key {k}: not an absolute path"));
    }
    let Some(r) = repo else {
        return Some("--ssh-key is for an sftp repository: give --repo sftp://... too".into());
    };
    if !is_sftp(r) {
        return Some("--ssh-key is for an sftp repository (--repo sftp://...)".into());
    }
    if restic {
        return Some(format!(
            "--ssh-key is for rustic-bko's sftp; {archiver} logs in with ssh's own keys"
        ));
    }
    None
}

/// `check`, and under --json (JSON) the key file's checks, as load's key
/// files are checked (holt-json.md, "Secrets" 4): why not, or None.  For
/// luks-headers and snapshot-layout, which refuse their arguments with it.
pub(crate) fn args_refused(
    archiver: &str,
    repo: Option<&str>,
    key: Option<&str>,
    json: bool,
) -> Option<String> {
    if let Some(why) = check(archiver, repo, key) {
        return Some(why);
    }
    let k = key.filter(|_| json)?;
    crate::load::plan::key_file_unsafe(&crate::sys::Sys::host(), k, false).map(|(_, why)| {
        format!("--ssh-key {k}: {why}; under --json it must be a private file of bko-holt's own user")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(url: &str) -> Sftp {
        parse(url).unwrap().unwrap()
    }

    #[test]
    fn addresses_taken_apart() {
        assert_eq!(
            ok("sftp://bko@nas.local:2222/srv/bko/lovelace"),
            Sftp {
                user: "bko".into(),
                host: "nas.local".into(),
                port: 2222,
                root: "/srv/bko/lovelace".into()
            }
        );
        // No login name: root.  The path from /, a doubled / or not.
        let s = ok("sftp://nas/bko");
        assert_eq!((s.user.as_str(), s.port, s.root.as_str()), ("root", 22, "/bko"));
        assert_eq!(ok("sftp://nas//srv/x").root, "/srv/x");
        let v6 = ok("sftp://bko@[fd00::5]/x");
        assert_eq!((v6.host.as_str(), v6.port), ("fd00::5", 22));
        assert_eq!(ok("sftp://[fd00::5]:23/x").port, 23);
        assert!(parse("rest:https://nas/x").is_none());
        assert!(parse("/srv/r").is_none());
        for bad in [
            "sftp://nas",
            "sftp://nas/",
            "sftp://u:pw@nas/x",
            "sftp://-oProxyCommand=x/y",
            "sftp://-u@nas/x",
            "sftp://u$x@nas/x",
            "sftp://nas:0/x",
            "sftp://nas:99999/x",
            "sftp://nas:x/x",
            "sftp://[fd00::5/x",
            "sftp://[fd00::5]x/x",
            "sftp://nas/a b",
            "sftp://n;as/x",
        ] {
            assert!(parse(bad).unwrap().is_err(), "{bad}");
        }
    }

    /// The same variables bko-rescue gives rustic-bko (rescue's repo.rs
    /// test `sftp_through_opendal`), the login name always.
    #[test]
    fn the_variables_as_bko_rescues() {
        let (repo, env) = archiver_repo(
            "rustic-bko",
            "sftp://bko@[fd00::5]/x",
            Some("/run/k/ssh-key"),
        );
        assert_eq!(repo, "opendal:sftp");
        let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(
            env,
            [
                "OPENDAL_ENDPOINT=ssh://fd00::5:22",
                "OPENDAL_ROOT=/x",
                "OPENDAL_KNOWN_HOSTS_STRATEGY=strict",
                "OPENDAL_USER=bko",
                "OPENDAL_KEY=/run/k/ssh-key"
            ]
        );
        let (_, env) = archiver_repo("/usr/local/bin/rustic-bko", "sftp://nas/bko", None);
        assert_eq!(env[3], ("OPENDAL_USER".into(), "root".into()));
        assert_eq!(env.len(), 4);
        // Any other address, or restic-bko: as it is.
        assert_eq!(archiver_repo("rustic-bko", "/srv/r", None), ("/srv/r".into(), vec![]));
        assert_eq!(
            archiver_repo("restic-bko", "sftp://nas/bko", None),
            ("sftp://nas/bko".into(), vec![])
        );
    }

    #[test]
    fn the_key_goes_with_an_sftp_repository() {
        let r = Some("sftp://nas/bko");
        assert_eq!(check("rustic-bko", r, Some("/k")), None);
        assert_eq!(check("rustic-bko", r, None), None);
        assert_eq!(check("rustic-bko", Some("/srv/r"), None), None);
        assert!(check("rustic-bko", r, Some("k")).unwrap().contains("absolute"));
        assert!(check("rustic-bko", None, Some("/k")).unwrap().contains("--repo"));
        assert!(check("rustic-bko", Some("/srv/r"), Some("/k")).unwrap().contains("sftp"));
        assert!(check("restic-bko", r, Some("/k")).unwrap().contains("restic-bko"));
        // An sftp address rustic-bko can't be given; restic-bko's own.
        assert!(check("rustic-bko", Some("sftp://nas"), None).unwrap().starts_with("--repo: "));
        assert_eq!(check("restic-bko", Some("sftp://nas"), None), None);
    }
}
