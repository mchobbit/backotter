//! An sftp repository as rustic-bko reads one (holt-json.md's open
//! question 49, approved by the user 2026-12-10).
//!
//! rustic-bko has no `sftp:` backend of its own.  An `sftp://` address goes
//! to opendal's sftp service: `--repository opendal:sftp`, with its options
//! in `OPENDAL_*` variables (rustic's `process_config` reads them): the
//! endpoint, the root, the login name, the key file (`--ssh-key`) and the
//! strict known-hosts check.  bko-rescue makes the same translation for its
//! own runs (rescue/src/app/repo.rs, `sftp_env`).
//!
//! - Keys only: no password login.  The key stays in its file; only its
//!   path is passed.
//! - The server's key must be in root's `known_hosts` already (bko-rescue's
//!   host-key screen puts it there, in RAM).  bko-holt adds none and asks
//!   nothing: an unknown key fails.
//! - The path is always from `/` (opendal's root is absolute), not from the
//!   login's home as restic's `sftp:` takes it (backup-store.md,
//!   stick-config.md).
//! - The login name is the address's (`sftp://USER@HOST/...`), else root.
//! - When opendal connects, it makes each folder of the root that isn't
//!   there (left so: no fork patch).  So a path typed wrong leaves empty
//!   folders on the server, and then no repository is found there.
//!
//! restic-bko keeps its own `sftp:` backend: it is given an address as it
//! is, and `--ssh-key` is refused.

/// rustic-bko's repository for an sftp address.
pub const REPOSITORY: &str = "opendal:sftp";

/// The login name when the address names none.
pub const DEFAULT_USER: &str = "root";

/// The port when the address names none.
const DEFAULT_PORT: u16 = 22;

/// The longest address taken, in bytes after its `sftp://` (a line, as
/// bko-rescue's field holds).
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

/// Whether ssh takes WORD as it is: ASCII letters, digits and the characters
/// of MARKS only, at least one of them, and no `-` first, which ssh would
/// read as an option.
fn plain(word: &str, marks: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || marks.contains(c))
}

/// A login name ssh takes as it is, of at most 64 characters (bko-rescue's
/// rule).
fn plain_user(user: &str) -> bool {
    user.len() <= 64 && plain(user, "._-")
}

/// A host name or address (IPv6 too) ssh takes as it is.
fn plain_host(host: &str) -> bool {
    plain(host, "._-:")
}

/// Whether URL is an `sftp://` address, one `parse` takes or not.  White
/// space before it is passed over here, not by `parse`.
pub fn is_sftp(url: &str) -> bool {
    url.trim_start().starts_with("sftp://")
}

/// The parts of `sftp://[USER@]HOST[:PORT]/PATH`.  None for an address that
/// isn't `sftp://`; Err(why) for one bko-holt can't take: no path, a
/// password in it, a login name or host ssh would read as something else,
/// a port that isn't one, white space or a control character.
pub fn parse(url: &str) -> Option<Result<Sftp, String>> {
    url.strip_prefix("sftp://").map(parse_rest)
}

/// `parse` for REST, what follows `sftp://`.
fn parse_rest(rest: &str) -> Result<Sftp, String> {
    address_parts(rest).map_err(|why| {
        format!("an sftp address is sftp://[USER@]HOST[:PORT]/PATH, its path from /{why}")
    })
}

/// The parts of REST, `[USER@]HOST[:PORT]/PATH`, or what is wrong with it:
/// the end of `parse_rest`'s sentence, with the `:` or `,` it starts with.
fn address_parts(rest: &str) -> Result<Sftp, &'static str> {
    // autorewritten
    if rest.len() > URL_MAX || rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(", with no spaces or control characters");
    }

    let (login, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        return Err(": it names no path");
    }

    // At the last @: one before it is the login name's or a password's, and refused.
    let (user, server) = login.rsplit_once('@').unwrap_or((DEFAULT_USER, login));

    // DECISION(sftp-keys-only): sftp works with a key file only. Alternative: ask for a
    // password. User, 2026-12-10.
    if user.contains(':') {
        return Err(
            ": a password goes in no address (bko-holt logs in with a key: --ssh-key FILE)",
        );
    }
    if !plain_user(user) {
        return Err(": the login name is letters, digits, '.', '_' and '-' (not first)");
    }

    // PORT with its colon, or nothing; an IPv6 address is in brackets.
    let (host, port) = if let Some(v6) = server.strip_prefix('[') {
        v6.split_once(']')
            .ok_or(": an IPv6 address's ] is missing")?
    } else {
        server.split_at(server.rfind(':').unwrap_or(server.len()))
    };
    let port = if port.is_empty() {
        DEFAULT_PORT
    } else {
        port.strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .filter(|&p| p != 0)
            .ok_or(": its port isn't a number from 1 to 65535")?
    };
    if !plain_host(host) {
        return Err(": the host is letters, digits, '.', '-', ':' and '_' (not starting with '-')");
    }

    Ok(Sftp {
        user: user.to_string(),
        host: host.to_string(),
        port,
        root: format!("/{path}"),
    })
}

/// The variables opendal's sftp service reads (`OPENDAL_` and the option's
/// name) for S and the key file KEY, as bko-rescue's `sftp_env` gives them.
/// The endpoint always has its port: opendal's ssh takes `ssh://HOST:PORT`,
/// a bare IPv6 address included, the port after its last colon.  KEY is a
/// path, never a secret: the key stays in its file.
pub fn env(s: &Sftp, key: Option<&str>) -> Vec<(String, String)> {
    // autorewritten
    let mut vars = vec![
        ("OPENDAL_ENDPOINT", format!("ssh://{}:{}", s.host, s.port)),
        ("OPENDAL_ROOT", s.root.clone()),
        ("OPENDAL_KNOWN_HOSTS_STRATEGY", "strict".to_string()),
        ("OPENDAL_USER", s.user.clone()),
    ];
    vars.extend(key.map(|k| ("OPENDAL_KEY", k.to_string())));
    vars.into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

/// What ARCHIVER is given for REPO: its repository argument, and the
/// variables it runs with.  For rustic-bko and an `sftp://` address that
/// `parse` takes: `opendal:sftp` and `env`'s.  Anything else goes as it is,
/// with no variables (an address `parse` refuses was refused by `check`
/// first).
pub fn archiver_repo(
    archiver: &str,
    repo: &str,
    key: Option<&str>,
) -> (String, Vec<(String, String)>) {
    // autorewritten
    if !crate::load::rawvol::is_restic(archiver)
        && let Some(Ok(sftp)) = parse(repo)
    {
        return (REPOSITORY.to_string(), env(&sftp, key));
    }
    (repo.to_string(), Vec::new())
}

/// The ssh masters of one archiver run, in a directory of their own.
///
/// opendal's sftp service logs in through the `openssh` crate, which starts
/// `ssh -M -f -N -o ControlPersist=yes` with its control socket in
/// `$XDG_STATE_HOME/.ssh-connectionXXXXXX/master` (else in
/// `~/.local/state`).  That master makes itself a daemon, out of the
/// archiver's process group, and only the end of the session in the
/// archiver (its drop: `ssh -O exit`) ends it.  An archiver that is killed
/// (a dump over its cap, a stop, a panic's SIGKILL), or that exits without
/// that drop, leaves it logged in to the server for good.
///
/// So each run with an sftp repository's variables gets a new private
/// directory as its `XDG_STATE_HOME`.  When the run is done, however it
/// ended, each master's socket in there gets `ssh -O exit`, and the
/// directory goes.
///
/// The directory is made under the `XDG_STATE_HOME` bko-holt was given, so
/// that bko-rescue's sweep finds it when bko-holt itself is killed; without
/// one, in `RUN_DIR` as root, else in the temporary directory.
///
/// The variable is set on the process only, not in the step's `env`: a path
/// new each run would change the plan.
pub struct Masters {
    dir: Option<std::path::PathBuf>,
}

/// The variable `openssh` reads for its control directory.
pub const STATE_VAR: &str = "XDG_STATE_HOME";

/// How long `ssh -O exit` may take on one socket.
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl Masters {
    /// For a run with ENV: a directory when ENV is an sftp repository's
    /// (`OPENDAL_ENDPOINT` is in it), else none.  A relative
    /// `XDG_STATE_HOME` counts as none given.
    pub fn for_env(env: &[(String, String)]) -> Masters {
        // autorewritten
        if !env.iter().any(|(name, _)| name == "OPENDAL_ENDPOINT") {
            return Masters { dir: None };
        }
        let given = std::env::var_os(STATE_VAR).map(std::path::PathBuf::from);
        let base = match given {
            Some(dir) if dir.is_absolute() => dir,
            _ if crate::sys::euid() == 0 => crate::load::RUN_DIR.into(),
            _ => std::env::temp_dir(),
        };
        Masters::in_base(&base)
    }

    /// With a new directory, mode 0700, in BASE (which is made too, 0700,
    /// when missing).  Without one when it can't be made: the run goes on.
    fn in_base(base: &std::path::Path) -> Masters {
        // autorewritten
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        const TRIES: u32 = 100;

        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).recursive(true);
        if !base.is_dir() {
            // A failure shows below, where the directory in it fails too.
            let _ = private.create(base);
        }
        // From here a directory that is there already is an error.
        private.recursive(false);
        // A name may be taken: left by a killed bko-holt that had this pid.
        for _ in 0..TRIES {
            // Short: the socket's path, with the suffix ssh itself adds
            // while it binds, must fit in a sockaddr_un's 108 bytes.
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("h{}.{n}", std::process::id()));
            match private.create(&dir) {
                Ok(()) => return Masters { dir: Some(dir) },
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => break,
            }
        }
        Masters { dir: None }
    }

    /// The directory, to give the run as `STATE_VAR`.
    pub fn dir(&self) -> Option<&std::path::Path> {
        self.dir.as_deref()
    }

    /// Gives COMMAND the directory as `STATE_VAR`, if there is one.
    pub fn set(&self, command: &mut std::process::Command) {
        if let Some(dir) = &self.dir {
            command.env(STATE_VAR, dir);
        }
    }
}

impl Drop for Masters {
    fn drop(&mut self) {
        let Some(dir) = &self.dir else { return };
        if let Some(ssh) = ssh_program() {
            end_masters(dir, &ssh);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The ssh the archiver ran: the first on PATH, else in `SYSTEM_PATH`.
/// Only absolute directories count.
fn ssh_program() -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .chain(crate::sys::SYSTEM_PATH.split(':'))
        .filter(|dir| dir.starts_with('/'))
        .map(|dir| std::path::Path::new(dir).join("ssh"))
        .find(|ssh| ssh.is_file())
}

/// The masters' sockets in DIR, sorted: each socket named `master` in a
/// `.ssh-connection*` directory.  Those directories are looked for at most
/// three levels down (a nested bko-holt has its own directory in DIR), and
/// not inside one another.  Links are never followed.
pub fn master_sockets(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    // autorewritten
    use std::os::unix::fs::FileTypeExt;
    const LEVELS: usize = 3;

    let mut sockets = Vec::new();
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..LEVELS {
        let mut next_level = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                // The entry's own type: a link to a directory isn't one.
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let name = entry.file_name();
                if !name.to_string_lossy().starts_with(".ssh-connection") {
                    next_level.push(entry.path());
                    continue;
                }
                let master = entry.path().join("master");
                if std::fs::symlink_metadata(&master).is_ok_and(|m| m.file_type().is_socket()) {
                    sockets.push(master);
                }
            }
        }
        level = next_level;
    }
    sockets.sort();
    sockets
}

/// Runs `SSH -S SOCKET -O exit` for each master's socket in DIR, one after
/// the other; one that takes `EXIT_WAIT` is killed.
pub fn end_masters(dir: &std::path::Path, ssh: &std::path::Path) {
    // autorewritten
    use std::process::{Command, Stdio};
    for socket in master_sockets(dir) {
        let spawned = Command::new(ssh)
            .arg("-S")
            .arg(&socket)
            // ssh wants a host name; with -S it isn't used.
            .args(["-O", "exit", "bko-master"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = spawned else { continue };
        let started = std::time::Instant::now();
        while matches!(child.try_wait(), Ok(None)) {
            if started.elapsed() >= EXIT_WAIT {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// The longest `archiver_cause` and `archiver_message`, in characters: a
/// longer one is cut there, and a `…` follows.
const CAUSE_MAX: usize = 400;

/// LINES joined with a space, every URL's password redacted.  To be called
/// before `cut`, which could leave a password's start that the redaction no
/// longer sees (ext-audit 006).
fn joined_redacted(lines: &[&str]) -> String {
    crate::load::plan::text_repo_redacted(&lines.join(" ")).into_owned()
}

/// TEXT, cut as `CAUSE_MAX` says; None when it is empty.
fn cut(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(CAUSE_MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    })
}

/// Why the archiver failed, from its standard error ERR, for when its last
/// lines don't say.  It is taken from one of these:
///
/// - rustic-bko: the last `Source:` block of an opendal error.  rustic-bko
///   logs each failed opendal operation with one, and for the sftp service
///   it holds ssh's own words (a refused key, an unknown host key, a closed
///   port), while rustic's `Message:` and its last lines only say that the
///   backend failed.
/// - restic-bko: its `subprocess ssh: ` lines, as its sftp backend passes
///   on ssh's standard error.  Only looked for when there is no `Source:`.
///
/// Lines repeated in a row count once.  At most the last 3 lines, joined
/// with a space, every URL's password redacted, periods at the very end
/// dropped, at most `CAUSE_MAX` characters.  None when nothing is left, or
/// ERR has neither.
pub fn archiver_cause(err: &str) -> Option<String> {
    // autorewritten
    let lines: Vec<&str> = err.lines().map(str::trim).collect();
    let last_source = lines.iter().enumerate().rev().find_map(|(i, line)| {
        let first = line.strip_prefix("Source:")?;
        Some((first.trim(), &lines[i + 1..]))
    });
    let mut said: Vec<&str> = match last_source {
        Some((first, below)) => {
            // The block ends at an empty line or the next part's heading.
            let block = below
                .iter()
                .copied()
                .take_while(|l| !matches!(*l, "" | "Backtrace:" | "Context:"));
            std::iter::once(first).chain(block).collect()
        }
        None => lines
            .iter()
            .filter_map(|l| l.strip_prefix("subprocess ssh:"))
            .map(str::trim)
            .collect(),
    };
    said.retain(|l| !l.is_empty());
    said.dedup();
    let text = joined_redacted(&said[said.len().saturating_sub(3)..]);
    cut(text.trim_end_matches('.').trim_end())
}

/// What rustic-bko's own error says, from its standard error ERR: the
/// paragraph after its last `Message:` line.  That is rustic's summary, e.g.
/// `No repository config file found for opendal:sftp:. Please check the
/// repository.`; it sits above the `Some additional details` and backtrace
/// lines, so a failure's last lines leave it out.  At most the paragraph's
/// first 3 lines, joined with a space, every URL's password redacted, at
/// most `CAUSE_MAX` characters.  None when ERR has none, or an empty one.
pub fn archiver_message(err: &str) -> Option<String> {
    // autorewritten
    let lines: Vec<&str> = err.lines().map(str::trim).collect();
    let heading = lines.iter().rposition(|l| *l == "Message:")?;
    let paragraph: Vec<&str> = lines[heading + 1..]
        .iter()
        .copied()
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty())
        .take(3)
        .collect();
    cut(joined_redacted(&paragraph).trim())
}

/// The files rustic-bko could not restore the contents of, from its standard
/// error ERR: the PATH of each `[ERROR] restore PATH: contents not restored:
/// ...` line (its exit 1, "the contents of N files could not be restored"),
/// as written there, in that order, each once.  Empty when ERR has none.
pub fn archiver_lost_files(err: &str) -> Vec<String> {
    // autorewritten
    let mut seen = std::collections::HashSet::new();
    err.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("[ERROR] restore ")?;
            let (path, _) = rest.split_once(": contents not restored")?;
            Some(path.trim())
        })
        .filter(|path| !path.is_empty() && seen.insert(*path))
        .map(str::to_string)
        .collect()
}

/// The checks of `--ssh-key KEY` with `--repo REPO` and ARCHIVER, shared by
/// load, luks-headers and snapshot-layout: why they don't go together, or
/// None.  An `sftp://` address for rustic-bko must be one `parse` takes;
/// restic-bko's own address isn't looked at.  A key must be an absolute path,
/// and goes with rustic-bko and an `sftp://` address only.
pub fn check(archiver: &str, repo: Option<&str>, key: Option<&str>) -> Option<String> {
    // autorewritten
    // The order counts, as only the first fault is told: the address, the
    // key's form, then whether they go together.
    let restic = crate::load::rawvol::is_restic(archiver);
    if !restic && let Some(Err(why)) = repo.and_then(parse) {
        return Some(format!("--repo: {why}"));
    }
    let key = key?;
    if !key.starts_with('/') {
        return Some(format!("--ssh-key {key}: not an absolute path"));
    }
    match repo {
        None => Some("--ssh-key is for an sftp repository: give --repo sftp://... too".into()),
        Some(url) if !is_sftp(url) => {
            Some("--ssh-key is for an sftp repository (--repo sftp://...)".into())
        }
        Some(_) if restic => Some(format!(
            "--ssh-key is for rustic-bko's sftp; {archiver} logs in with ssh's own keys"
        )),
        Some(_) => None,
    }
}

/// `check`, and under --json (JSON) also the checks of the key file itself,
/// the ones load's key files get (holt-json.md, "Secrets" 4): why not, or
/// None.  For luks-headers and snapshot-layout, which refuse their arguments
/// with it.
pub(crate) fn args_refused(
    archiver: &str,
    repo: Option<&str>,
    key: Option<&str>,
    json: bool,
) -> Option<String> {
    // autorewritten
    if let Some(why) = check(archiver, repo, key) {
        return Some(why);
    }
    let key = key.filter(|_| json)?;
    let (_, why) = crate::load::plan::key_file_unsafe(&crate::sys::Sys::host(), key, false)?;
    Some(format!(
        "--ssh-key {key}: {why}; under --json it must be a private file of bko-holt's own user"
    ))
}

#[cfg(test)]
pub(crate) mod tests {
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

    /// An sftp run's own state directory: made 0700 for an sftp
    /// repository's variables only; each master's socket in it, a nested
    /// bko-holt's too, gets `ssh -S SOCKET -O exit`; the directory goes
    /// when it drops.
    #[test]
    fn an_sftp_runs_masters_are_ended() {
        use std::os::unix::fs::PermissionsExt;
        assert!(Masters::for_env(&[]).dir().is_none());
        assert!(Masters::for_env(&[("OPENDAL_ROOT".into(), "/x".into())]).dir().is_none());
        let t = crate::testutil::TempDir::new("sftp-masters");
        // Short, as a socket's path must be (the test directory may not).
        let short = std::path::PathBuf::from(format!("/tmp/bkoh-sm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&short);
        let base = short.join("state");
        let m = Masters::in_base(&base);
        let d = m.dir().unwrap().to_path_buf();
        assert!(d.starts_with(&base));
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        let mut cmd = std::process::Command::new("/bin/sh");
        m.set(&mut cmd);
        let out = cmd.args(["-c", "printf %s \"$XDG_STATE_HOME\""]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), d.display().to_string());
        // A master's socket, one of a nested run's, and a plain file of
        // that name (no socket: not one).
        let sock = |p: std::path::PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::os::unix::net::UnixListener::bind(&p).unwrap()
        };
        let _a = sock(d.join(".ssh-connectionAb12Cd/master"));
        let _b = sock(d.join("h9.0/.ssh-connectionEf34Gh/master"));
        std::fs::create_dir_all(d.join(".ssh-connectionX")).unwrap();
        std::fs::write(d.join(".ssh-connectionX/master"), "").unwrap();
        let found = master_sockets(&d);
        assert_eq!(
            found,
            [d.join(".ssh-connectionAb12Cd/master"), d.join("h9.0/.ssh-connectionEf34Gh/master")]
        );
        let said = t.path().join("said");
        let ssh = t.path().join("ssh");
        std::fs::write(&ssh, format!("#!/bin/sh\necho \"$@\" >> {}\n", said.display())).unwrap();
        crate::testutil::executable(&ssh);
        end_masters(&d, &ssh);
        let said = std::fs::read_to_string(&said).unwrap();
        let want: Vec<String> = found
            .iter()
            .map(|s| format!("-S {} -O exit bko-master", s.display()))
            .collect();
        assert_eq!(said.lines().collect::<Vec<_>>(), want);
        // Two at once: two directories.
        let m2 = Masters::in_base(&base);
        assert_ne!(m2.dir(), m.dir());
        drop((_a, _b));
        std::fs::remove_file(d.join(".ssh-connectionAb12Cd/master")).unwrap();
        std::fs::remove_file(d.join("h9.0/.ssh-connectionEf34Gh/master")).unwrap();
        drop(m);
        assert!(!d.exists());
        drop(m2);
        let _ = std::fs::remove_dir_all(&short);
    }

    /// rustic-bko's standard error for a refused key, as the real-sftp test
    /// saw it: opendal's logged error, then rustic's own, whose `Message:`
    /// and last lines only say the backend failed.
    pub(crate) const RUSTIC_REFUSED: &str = "\
[INFO] using no config file
[ERROR] service=sftp name=: stat failed Unexpected (temporary) at stat => failed to connect to the remote host

Context:
   service: sftp
   path: config

Source:
   failed to connect to the remote host: bkosftpusr@otterhost-sftp: Permission denied (publickey).

error: `rustic_core` experienced an error related to `backend`.

Message:
Checking for the presence of `config` in the backend failed.

We believe this is a bug, please report it by opening an issue at:
https://github.com/rustic-rs/rustic_core/issues/new/choose


Some additional details ...

Caused by:
Unexpected (temporary) at stat, context: { service: sftp, path: config } => failed to connect to the remote host, source: failed to connect to the remote host
 : (source: failed to connect to the remote host)

Backtrace:
disabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)
";

    #[test]
    fn the_cause_is_ssh_s_reason() {
        assert_eq!(
            archiver_cause(RUSTIC_REFUSED).as_deref(),
            Some("failed to connect to the remote host: bkosftpusr@otterhost-sftp: Permission denied (publickey)")
        );
        // An unknown host key: ssh's two lines (\r\n, as ssh writes them),
        // the last of several retries' blocks.
        let unknown = "Source:\n   failed to connect to the remote host: old\n\n[ERROR] x\n\nSource:\n   failed to connect to the remote host: No ED25519 host key is known for [otterhost-unknown]:2299 and you have requested strict checking.\r\nHost key verification failed.\r\n\nBacktrace:\nx\n";
        assert_eq!(
            archiver_cause(unknown).as_deref(),
            Some("failed to connect to the remote host: No ED25519 host key is known for [otterhost-unknown]:2299 and you have requested strict checking. Host key verification failed")
        );
        // restic-bko's sftp: ssh's lines, passed on.
        let restic = "subprocess ssh: u@nas: Permission denied (publickey).\nFatal: unable to open repository at sftp:u@nas:/r: unable to start the sftp session, error: EOF\n";
        assert_eq!(archiver_cause(restic).as_deref(), Some("u@nas: Permission denied (publickey)"));
        // Nothing of either: none (a wrong password, a missing path).
        assert_eq!(archiver_cause("Fatal: wrong password or no key found\n"), None);
        assert_eq!(archiver_cause("Message:\nx\n\nSource:\n\n"), None);
        // At most the last 3 lines, at most CAUSE_MAX characters.
        let long = format!("Source:\n a\n b\n c\n d\n {}\n", "x".repeat(500));
        let c = archiver_cause(&long).unwrap();
        assert!(c.starts_with("c d xxx"), "{c}");
        assert_eq!(c.chars().count(), CAUSE_MAX + 1);
        // A URL's password redacted before the cut, even one the cut
        // would split.
        let pad = "y".repeat(CAUSE_MAX - 20);
        let c = archiver_cause(&format!("Source:\n {pad} https://me:s3cretpassword@nas/r\n")).unwrap();
        assert!(!c.contains("s3cr"), "{c}");
        assert!(c.starts_with(&format!("{pad} https://me:RE")), "{c}");
    }

    /// rustic-bko's standard error for an sftp repository path that does
    /// not exist, as the real-sftp test (case 3) saw it: opendal's logged
    /// NotFound with no `Source:` block, then rustic's own error, whose
    /// `Message:` says so above its last 5 lines.
    pub(crate) const RUSTIC_NO_CONFIG: &str = "\
[INFO] using no config file
[WARN] service=sftp name=: stat failed NotFound (permanent) at stat => Sftp server reported error kind NoSuchFile
error: `rustic_core` experienced an error related to `repository`.

Message:
No repository config file found for opendal:sftp:. Please check the repository.


Some additional details ...

Backtrace:
disabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)
";

    #[test]
    fn the_message_is_rustic_s_summary() {
        assert_eq!(archiver_cause(RUSTIC_NO_CONFIG), None);
        assert_eq!(
            archiver_message(RUSTIC_NO_CONFIG).as_deref(),
            Some("No repository config file found for opendal:sftp:. Please check the repository.")
        );
        assert_eq!(
            archiver_message(RUSTIC_REFUSED).as_deref(),
            Some("Checking for the presence of `config` in the backend failed.")
        );
        // None: no `Message:`, or nothing after it.
        assert_eq!(archiver_message("Fatal: wrong password or no key found\n"), None);
        assert_eq!(archiver_message("Message:\n\n\n"), None);
        // The last `Message:`; at most 3 lines of its paragraph; at most
        // CAUSE_MAX characters; a URL's password redacted.
        assert_eq!(
            archiver_message("Message:\nold\n\nMessage:\n a\n b\n c\n d\n\ne\n").as_deref(),
            Some("a b c")
        );
        let c = archiver_message(&format!("Message:\n{}\n", "x".repeat(500))).unwrap();
        assert_eq!(c.chars().count(), CAUSE_MAX + 1);
        let c = archiver_message("Message:\nno config at https://me:s3cretpassword@nas/r\n").unwrap();
        assert!(!c.contains("s3cr"), "{c}");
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
