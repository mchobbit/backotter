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

/// The variable of an archiver step that names the key file.
pub const KEY_VAR: &str = "OPENDAL_KEY";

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
    vars.extend(key.map(|k| (KEY_VAR, k.to_string())));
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
    use crate::testutil::{TempDir, executable};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const RUSTIC: &str = "rustic-bko";
    const RESTIC: &str = "/opt/restic-bko";

    #[test]
    fn addresses_taken_apart() {
        // autorewritten
        let user64 = "u".repeat(64);
        let longest = "x".repeat(4096 - "nas/".len());
        #[rustfmt::skip]
        let cases = [
            ("bko@nas.local:2222/srv/bko", "bko", "nas.local", 2222, "/srv/bko"),
            // No login name: root.  No port: 22.
            ("nas/bko", "root", "nas", 22, "/bko"),
            // The path from /, one / or several before it; the rest as it is.
            ("nas///srv//x/", "root", "nas", 22, "/srv//x/"),
            ("nas/a@b:c/[é]%20?x#y", "root", "nas", 22, "/a@b:c/[é]%20?x#y"),
            ("bko@[fd00::5]/x", "bko", "fd00::5", 22, "/x"),
            ("[fd00::5]:23/x", "root", "fd00::5", 23, "/x"),
            // With no [], the port is what follows the last colon.
            ("fd00::5/x", "root", "fd00:", 5, "/x"),
            // Every character a name may have, and the ports' ends.
            (".a_Z-9@_a.Z-9:1/x", ".a_Z-9", "_a.Z-9", 1, "/x"),
            ("9u@nas./x", "9u", "nas.", 22, "/x"),
            ("nas:65535/x", "root", "nas", 65535, "/x"),
            // Rust reads a number with a + too.
            ("nas:+23/x", "root", "nas", 23, "/x"),
            (&format!("{user64}@nas/x"), &user64, "nas", 22, "/x"),
            (&format!("nas/{longest}"), "root", "nas", 22, &format!("/{longest}")),
        ];
        for (url, user, host, port, root) in cases {
            let want = Sftp {
                user: user.into(),
                host: host.into(),
                port,
                root: root.into(),
            };
            assert_eq!(parse_rest(url), Ok(want.clone()), "{url}");
            assert_eq!(parse(&format!("sftp://{url}")), Some(Ok(want)), "{url}");
        }
    }

    /// Each address refused, with its whole reason.  One with two faults
    /// tells which check comes first.
    #[test]
    fn addresses_refused() {
        // autorewritten
        const SPACES: &str = ", with no spaces or control characters";
        const PATH: &str = ": it names no path";
        const PASSWORD: &str =
            ": a password goes in no address (bko-holt logs in with a key: --ssh-key FILE)";
        const LOGIN: &str = ": the login name is letters, digits, '.', '_' and '-' (not first)";
        const BRACKET: &str = ": an IPv6 address's ] is missing";
        const PORT: &str = ": its port isn't a number from 1 to 65535";
        const HOST: &str =
            ": the host is letters, digits, '.', '-', ':' and '_' (not starting with '-')";
        // The length is in bytes: these are 4097 and 4098, the second's
        // characters far fewer.
        let too_long = format!("nas/{}", "x".repeat(4093));
        let too_long_in_bytes = format!("nas/{}", "é".repeat(2047));
        #[rustfmt::skip]
        let cases: [(&str, &[&str]); 7] = [
            (
                SPACES,
                &[
                    "nas/a b", "nas/x ", " nas/x", "nas/\t", "nas/x\n", "nas/\x1b", "nas/\x7f",
                    "nas/\u{90}", "nas/\u{a0}", "nas/\u{3000}", "a b", "u:p w@nas/x",
                    &too_long, &too_long_in_bytes,
                ],
            ),
            (PATH, &["", "nas", "nas/", "nas///", "u:pw@nas", "-u@nas/"]),
            (PASSWORD, &["u:pw@nas/x", "u:@nas/x", ":@nas/x", "-u$:p@w@nas:0/x"]),
            (
                LOGIN,
                &[
                    "-u@nas/x", "u$x@nas/x", "u+x@nas/x", "u%x@nas/x", "é@nas/x", "@nas/x",
                    "a@b@nas/x", "-u@[fd00::5/x", "-u@nas:0/x",
                    &format!("{}@nas/x", "u".repeat(65)),
                ],
            ),
            (BRACKET, &["[fd00::5/x", "[/x", "[-h:0/x"]),
            (
                PORT,
                &[
                    "nas:0/x", "nas:65536/x", "nas:x/x", "nas:-1/x", "nas:/x", "-h:0/x", "-h:x/x",
                    "[fd00::5]x/x", "[fd00::5]22/x", "[fd00::5]:/x", "[fd00::5]:0/x", "[-h]:0/x",
                    "[fd00::5]]/x",
                ],
            ),
            (
                HOST,
                &[
                    "-oProxyCommand/y", "n;as/x", "n+s/x", "näs/x", "nas]/x", "[fe80::1%eth0]/x",
                    "/x", ":22/x", "[]/x", "[-h]/x", "u@/x",
                ],
            ),
        ];
        for (why, urls) in cases {
            for url in urls {
                let want = format!(
                    "an sftp address is sftp://[USER@]HOST[:PORT]/PATH, its path from /{why}"
                );
                assert_eq!(parse(&format!("sftp://{url}")), Some(Err(want)), "{url:?}");
            }
        }
    }

    /// `is_sftp` passes over white space before the address, `parse` doesn't.
    #[test]
    fn which_addresses_are_sftp() {
        // autorewritten
        for (url, is, parsed) in [
            ("sftp://nas/x", true, true),
            ("sftp://", true, true),
            (" \t\nsftp://nas/x", true, false),
            ("sftp:/nas/x", false, false),
            ("SFTP://nas/x", false, false),
            ("sftp:u@nas:/x", false, false),
            ("rest:sftp://nas/x", false, false),
            ("/srv/r", false, false),
            ("", false, false),
        ] {
            assert_eq!(
                (is_sftp(url), parse(url).is_some()),
                (is, parsed),
                "{url:?}"
            );
        }
    }

    /// The same variables bko-rescue gives rustic-bko (rescue's repo.rs
    /// test `sftp_through_opendal`), the login name always.
    #[test]
    fn the_variables_as_bko_rescues() {
        // autorewritten
        let given = |archiver: &str, repo: &str, key: Option<&str>| {
            let (repo, env) = archiver_repo(archiver, repo, key);
            let mut said = vec![repo];
            said.extend(env.iter().map(|(name, value)| format!("{name}={value}")));
            said.join(" ")
        };
        assert_eq!(
            given(RUSTIC, "sftp://bko@[fd00::5]/x", Some("/run/k/ssh-key")),
            "opendal:sftp OPENDAL_ENDPOINT=ssh://fd00::5:22 OPENDAL_ROOT=/x \
             OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=bko OPENDAL_KEY=/run/k/ssh-key"
        );
        // The key's path as it is, even one `check` refuses.
        let no_key = "opendal:sftp OPENDAL_ENDPOINT=ssh://nas:23 OPENDAL_ROOT=/bko \
                      OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=root";
        for (key, more) in [
            (None, ""),
            (Some(""), " OPENDAL_KEY="),
            (Some(" /k "), " OPENDAL_KEY= /k "),
        ] {
            assert_eq!(
                given("/usr/local/bin/rustic-bko", "sftp://nas:23/bko", key),
                format!("{no_key}{more}")
            );
        }
        // Any other address, one `parse` refuses, or restic-bko: as it is.
        for (archiver, repo) in [
            (RUSTIC, "/srv/r"),
            (RUSTIC, " /srv/r "),
            (RUSTIC, "sftp://nas"),
            (RESTIC, "sftp://nas/bko"),
            ("restic-bko", "sftp://nas/bko"),
        ] {
            assert_eq!(given(archiver, repo, Some("/k")), repo, "{archiver}");
        }
    }

    /// A new directory with a short path, as a socket's must be (`TempDir`'s
    /// may be long); gone when it drops.
    struct ShortDir(PathBuf);

    impl ShortDir {
        fn new() -> ShortDir {
            // A name that is there already is somebody else's.
            let dir = (0..100)
                .map(|n| PathBuf::from(format!("/tmp/bkoh-{}-{n}", std::process::id())))
                .find(|dir| std::fs::create_dir(dir).is_ok());
            ShortDir(dir.expect("a new directory in /tmp"))
        }
    }

    impl Drop for ShortDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A socket at PATH, and the directories it is in.  It stays when its
    /// listener is closed.
    fn socket(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        drop(std::os::unix::net::UnixListener::bind(path).unwrap());
    }

    /// An `ssh` in DIR that runs SCRIPT.
    fn fake_ssh(dir: &Path, script: &str) -> PathBuf {
        let ssh = dir.join("ssh");
        std::fs::write(&ssh, format!("#!/bin/sh\n{script}\n")).unwrap();
        executable(&ssh);
        ssh
    }

    /// Set in a child of `run_alone`, to what its test should find.
    const WANT: &str = "BKO_SFTP_TEST_WANT";

    /// Runs the test NAME by itself, in a child process, with ENV (None:
    /// unset), WANT, the working directory DIR and a line to read on its
    /// standard input.  Gives what it printed.
    /// So a test gets an environment, and a count of directories, of its own.
    fn run_alone(
        name: &str,
        dir: &Path,
        env: &[(&str, Option<&std::ffi::OsStr>)],
        want: &Path,
    ) -> String {
        // autorewritten
        let (_crate, module) = module_path!().split_once("::").unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args([&format!("{module}::{name}"), "--exact", "--nocapture"]);
        let input = dir.join("input");
        std::fs::write(&input, "NOISE\n").unwrap();
        child.stdin(std::fs::File::open(input).unwrap());
        child.current_dir(dir).env(WANT, want);
        for (var, value) in env {
            match value {
                Some(v) => child.env(var, v),
                None => child.env_remove(var),
            };
        }
        let out = child.output().unwrap();
        let said = [out.stdout, out.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        assert!(
            out.status.success() && said.contains(" 1 passed"),
            "{env:?}: {said}"
        );
        said
    }

    fn wanted() -> Option<PathBuf> {
        std::env::var_os(WANT).map(PathBuf::from)
    }

    /// Variables for `Masters::for_env`.  Only their names count.
    fn vars(names: &[&str]) -> Vec<(String, String)> {
        names.iter().map(|n| ((*n).into(), String::new())).collect()
    }

    /// Only an sftp repository's variables get a directory: in an absolute
    /// `XDG_STATE_HOME`, else in `RUN_DIR` (root) or the temporary directory.
    #[test]
    fn where_a_runs_directory_is_made() {
        // autorewritten
        if let Some(want) = wanted() {
            let m = Masters::for_env(&vars(&["OPENDAL_ROOT", "OPENDAL_ENDPOINT"]));
            let dir = m.dir().unwrap().to_path_buf();
            assert_eq!(dir.parent(), Some(want.as_path()));
            drop(m);
            assert!(!dir.exists() && want.exists());
            return;
        }
        for names in [
            &[][..],
            &["OPENDAL_ROOT", "OPENDAL_ENDPOINTS", "opendal_endpoint"],
        ] {
            let m = Masters::for_env(&vars(names));
            assert_eq!(m.dir(), None);
            let mut command = Command::new("x");
            m.set(&mut command);
            assert_eq!(command.get_envs().count(), 0);
        }
        let t = TempDir::new("sftp-base");
        let given = t.path().join("not/there");
        let tmp = t.path().join("tmp");
        std::fs::create_dir(&tmp).unwrap();
        let run_dir = Path::new(crate::load::RUN_DIR);
        let had_run_dir = run_dir.exists();
        let fallback = if crate::sys::euid() == 0 {
            run_dir
        } else {
            &tmp
        };
        for (state, want) in [
            (Some(given.as_os_str()), given.as_path()),
            (Some("relative".as_ref()), fallback),
            (Some("".as_ref()), fallback),
            (None, fallback),
        ] {
            // Its end needs no ssh: there may be none, not on PATH anyway.
            let env = [
                ("TMPDIR", Some(tmp.as_os_str())),
                ("XDG_STATE_HOME", state),
                ("PATH", None),
            ];
            run_alone("where_a_runs_directory_is_made", t.path(), &env, want);
        }
        if !had_run_dir {
            // Root's children made it.  It goes only when it is empty.
            let _ = std::fs::remove_dir(run_dir);
        }
    }

    /// The directory and a missing base are private, one that is there stays
    /// as it is; the run is given it; none where none can be made.
    #[test]
    fn a_runs_directory_is_private_and_goes() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt;
        let t = TempDir::new("sftp-dir");
        let base = t.path().join("a/state");
        let m = Masters::in_base(&base);
        let dir = m.dir().unwrap().to_path_buf();
        assert_eq!(dir.parent(), Some(base.as_path()));
        let there = Masters::in_base(t.path());
        for (path, want) in [
            (t.path(), 0o755),
            (&t.path().join("a"), 0o700),
            (&base, 0o700),
            (&dir, 0o700),
            (there.dir().unwrap(), 0o700),
        ] {
            let mode = std::fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, want, "{}", path.display());
        }
        let mut command = Command::new("x");
        command.env("OTHER", "kept");
        m.set(&mut command);
        let set: Vec<_> = command.get_envs().collect();
        assert_eq!(
            set,
            [
                ("OTHER".as_ref(), Some("kept".as_ref())),
                ("XDG_STATE_HOME".as_ref(), Some(dir.as_os_str())),
            ]
        );

        std::fs::create_dir(dir.join("left")).unwrap();
        std::fs::write(dir.join("left/file"), "").unwrap();
        drop(m);
        assert!(!dir.exists() && base.exists());

        let file = t.path().join("file");
        std::fs::write(&file, "").unwrap();
        for base in [&file, &file.join("below")] {
            assert_eq!(Masters::in_base(base).dir(), None, "{}", base.display());
        }
    }

    /// Names already there are passed over, 99 of them but not 100.  Alone:
    /// the numbers are the process's.
    #[test]
    fn a_runs_directory_has_a_new_name() {
        // autorewritten
        let Some(base) = wanted() else {
            let t = TempDir::new("sftp-names");
            run_alone("a_runs_directory_has_a_new_name", t.path(), &[], t.path());
            return;
        };
        let name = |n: u32| base.join(format!("h{}.{n}", std::process::id()));
        let take = |numbers: std::ops::RangeInclusive<u32>| {
            for n in numbers {
                std::fs::create_dir(name(n)).unwrap();
            }
        };
        let first = Masters::in_base(&base);
        assert_eq!(first.dir(), Some(name(0).as_path()));
        take(1..=99);
        assert_eq!(Masters::in_base(&base).dir(), Some(name(100).as_path()));
        take(101..=200);
        assert_eq!(Masters::in_base(&base).dir(), None);
        assert!(name(1).exists() && name(200).exists());
    }

    /// The first `ssh` that is a file, in PATH's absolute directories, then
    /// in `SYSTEM_PATH`'s.
    #[test]
    fn the_ssh_the_archiver_ran() {
        // autorewritten
        use std::os::unix::ffi::OsStrExt;
        if let Some(want) = wanted() {
            assert_eq!(ssh_program().unwrap_or_default(), want);
            return;
        }
        let t = TempDir::new("sftp-path");
        let at = |p: &str| t.path().join(p);
        for dir in ["relative", "none", "dir/ssh", "file", "link"] {
            std::fs::create_dir_all(at(dir)).unwrap();
        }
        // Whether it can be run isn't asked.
        for ssh in ["ssh", "relative/ssh", "file/ssh"] {
            std::fs::write(at(ssh), "").unwrap();
        }
        std::os::unix::fs::symlink("../file/ssh", at("link/ssh")).unwrap();
        let system = crate::sys::SYSTEM_PATH.split(':');
        let system = system
            .map(|d| Path::new(d).join("ssh"))
            .find(|p| p.is_file());
        let system = system.unwrap_or_default();
        let top = t.path().display();
        #[rustfmt::skip]
        let cases = [
            (
                Some(format!("relative:./relative::{top}/none:{top}/dir:{top}/file:{top}/link")),
                at("file/ssh"),
            ),
            (Some(format!("{top}/link:{top}/file")), at("link/ssh")),
            (Some(format!("relative::{top}/none")), system.clone()),
            (Some(String::new()), system.clone()),
            (None, system.clone()),
        ];
        for (path, want) in cases {
            let env = [("PATH", path.as_ref().map(AsRef::as_ref))];
            run_alone("the_ssh_the_archiver_ran", t.path(), &env, &want);
        }
        // A PATH that isn't UTF-8 counts as none.
        let path = [at("file").as_os_str().as_bytes(), b":/\xff"].concat();
        let env = [("PATH", Some(std::ffi::OsStr::from_bytes(&path)))];
        run_alone("the_ssh_the_archiver_ran", t.path(), &env, &system);
    }

    #[test]
    fn which_sockets_are_masters() {
        // autorewritten
        use std::os::unix::fs::{DirBuilderExt, symlink};
        let short = ShortDir::new();
        let at = |p: &str| short.0.join(p);
        let masters = [
            ".ssh-connection/master",
            ".ssh-connectionAb12Cd/master",
            ".ssh-connectionZ/master",
            "h9.0/.ssh-connectionB/master",
            "h9.0/h8.0/.ssh-connectionC/master",
        ];
        // A directory that can't be read (but by root) is passed over.  Made
        // before and after `h9.0`, so that one is listed ahead of it.
        let closed = ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"].map(at);
        let make_closed = |dir| std::fs::DirBuilder::new().mode(0).create(dir).unwrap();
        closed[..4].iter().for_each(make_closed);
        // Made in an order that is not the sorted one, nor its reverse: a
        // directory may list its entries as they came, or the last first.
        for i in [1, 0, 2, 3, 4] {
            socket(&at(masters[i]));
        }
        closed[4..].iter().for_each(make_closed);
        for not_one in [
            "master",
            "h9.0/master",
            "h9.0/h8.0/h7.0/.ssh-connectionD/master",
            ".ssh-connectio/master",
            "x.ssh-connection/master",
            ".ssh-connectionE/other",
            ".ssh-connectionE/.ssh-connectionF/master",
            ".ssh-connectionZ/.ssh-connectionF/master",
        ] {
            socket(&at(not_one));
        }
        for dir in [
            ".ssh-connectionFile",
            ".ssh-connectionLink",
            ".ssh-connectionDir/master",
        ] {
            std::fs::create_dir_all(at(dir)).unwrap();
        }
        std::fs::write(at(".ssh-connectionFile/master"), "").unwrap();
        std::fs::write(at(".ssh-connectionG"), "").unwrap();
        symlink(at(masters[0]), at(".ssh-connectionLink/master")).unwrap();
        symlink(at(".ssh-connection"), at(".ssh-connectionToDir")).unwrap();
        symlink(at("h9.0"), at("linked")).unwrap();
        let found = master_sockets(&short.0);
        // `ShortDir` can't remove these.
        for dir in &closed {
            std::fs::remove_dir(dir).unwrap();
        }
        assert_eq!(found, masters.map(at));
        assert!(master_sockets(&at("not-there")).is_empty());
    }

    /// Each master's socket gets `ssh -S SOCKET -O exit`, one after the
    /// other, each waited for, but not much longer than it takes.
    #[test]
    fn an_sftp_runs_masters_are_ended() {
        // autorewritten
        let t = TempDir::new("sftp-masters");
        let short = ShortDir::new();
        let sockets =
            [".ssh-connectionA", "h9.0/.ssh-connectionB"].map(|d| short.0.join(d).join("master"));
        for s in &sockets {
            socket(s);
        }
        let ssh = fake_ssh(t.path(), "sleep 0.1; echo \"$#\" \"$@\" >> \"$0.said\"");
        let started = std::time::Instant::now();
        end_masters(&short.0, &ssh);
        let took = started.elapsed();
        assert!(took.as_secs() < 4, "{took:?}");
        let want = sockets.map(|s| format!("5 -S {} -O exit bko-master\n", s.display()));
        assert_eq!(
            std::fs::read_to_string(t.path().join("ssh.said")).unwrap(),
            want.concat()
        );
        // An ssh that can't be run is passed over.
        end_masters(&short.0, &t.path().join("not-there"));
    }

    /// An ssh that hangs is killed after `EXIT_WAIT`, and the next one still
    /// has that long for its own socket.  Takes those 5 seconds.
    #[test]
    fn a_hanging_ssh_is_killed() {
        // autorewritten
        assert_eq!(EXIT_WAIT.as_millis(), 5000);
        let t = TempDir::new("sftp-hang");
        let short = ShortDir::new();
        for dir in [".ssh-connectionA", ".ssh-connectionB"] {
            socket(&short.0.join(dir).join("master"));
        }
        let ssh = fake_ssh(
            t.path(),
            "echo $$ >> \"$0.pids\"\n\
             case $2 in *A/master) exec sleep 60;; esac\n\
             sleep 0.3; echo \"$2\" >> \"$0.done\"",
        );
        let started = std::time::Instant::now();
        end_masters(&short.0, &ssh);
        let took = started.elapsed();
        assert!(took >= EXIT_WAIT && took < 3 * EXIT_WAIT, "{took:?}");
        let done = std::fs::read_to_string(t.path().join("ssh.done")).unwrap();
        assert!(
            done.ends_with("B/master\n") && done.lines().count() == 1,
            "{done}"
        );
        let pids = std::fs::read_to_string(t.path().join("ssh.pids")).unwrap();
        assert_eq!(pids.lines().count(), 2);
        for pid in pids.lines() {
            // Not there, not even as a zombie.
            let there = Command::new("/bin/sh")
                .args(["-c", "kill -0 \"$1\"", "sh", pid])
                .output();
            assert!(!there.unwrap().status.success(), "{pid}");
        }
    }

    /// From `for_env` to the drop: PATH's ssh is asked for the run's master
    /// and a nested bko-holt's while their sockets are still there, then the
    /// directory goes.  ssh has nothing to read, and nothing it prints is
    /// seen.
    #[test]
    fn a_drop_ends_the_masters_then_the_directory() {
        // autorewritten
        if let Some(said) = wanted() {
            let m = Masters::for_env(&vars(&["OPENDAL_ENDPOINT"]));
            let dir = m.dir().unwrap().to_path_buf();
            let masters = [".ssh-connectionA", "h9.0/.ssh-connectionB"]
                .map(|connection| dir.join(connection).join("master"));
            for master in &masters {
                socket(master);
            }
            drop(m);
            let want = masters.map(|m| format!("-S {} -O exit bko-master\n", m.display()));
            assert_eq!(std::fs::read_to_string(said).unwrap(), want.concat());
            assert!(!dir.exists() && dir.parent().unwrap().exists());
            return;
        }
        let t = TempDir::new("sftp-drop");
        let short = ShortDir::new();
        fake_ssh(
            t.path(),
            "echo NOISE; echo NOISE >&2\n\
             read -r line && echo \"$line\" >> \"$0.said\"\n\
             test -S \"$2\" && echo \"$@\" >> \"$0.said\"",
        );
        let env = [
            ("PATH", Some(t.path().as_os_str())),
            (STATE_VAR, Some(short.0.as_os_str())),
        ];
        let name = "a_drop_ends_the_masters_then_the_directory";
        let printed = run_alone(name, t.path(), &env, &t.path().join("ssh.said"));
        assert!(!printed.contains("NOISE"), "{printed}");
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

    /// rustic-bko's standard error for an sftp repository path that does
    /// not exist, as the real-sftp test (case 3) saw it: opendal's logged
    /// `NotFound` with no `Source:` block, then rustic's own error, whose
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

    /// SAID, `archiver_cause` or `archiver_message`, gives WANT for each ERR.
    fn assert_said(said: fn(&str) -> Option<String>, cases: &[(&str, Option<&str>)]) {
        for (err, want) in cases {
            assert_eq!(said(err).as_deref(), *want, "{err:?}");
        }
    }

    #[test]
    fn the_cause_is_ssh_s_reason() {
        // autorewritten
        #[rustfmt::skip]
        let cases = [
            (
                RUSTIC_REFUSED,
                Some("failed to connect to the remote host: bkosftpusr@otterhost-sftp: Permission denied (publickey)"),
            ),
            (RUSTIC_NO_CONFIG, None),
            ("Fatal: wrong password or no key found\n", None),
            ("", None),
            // An unknown host key: ssh's two lines (\r\n, as ssh writes
            // them), the last of several retries' blocks.
            (
                "Source:\n   failed: old\n\n[ERROR] x\n\nSource:\n   failed: No ED25519 host key is known.\r\nHost key verification failed.\r\n\nBacktrace:\nx\n",
                Some("failed: No ED25519 host key is known. Host key verification failed"),
            ),
            // Where a block starts and ends.
            ("  Source: a\n b\n\nc", Some("a b")),
            ("Source:\na\nBacktrace:\nb", Some("a")),
            ("Source:\na\n Context: \nb", Some("a")),
            ("Source:\na\nBacktrace: x\nContext\nMessage:", Some("Backtrace: x Context Message:")),
            ("The Source: a\nsource: b\nSource c", None),
            ("Source: a\nerror: b\nc", Some("a error: b c")),
            // The last block counts, even an empty one.
            ("Source:\na\n\nSource:\n\nb\nsubprocess ssh: c", None),
            // restic-bko's lines, wherever they are, when no block is there.
            (
                "subprocess ssh: u@nas: Permission denied (publickey).\nFatal: unable to open repository at sftp:u@nas:/r: EOF\n",
                Some("u@nas: Permission denied (publickey)"),
            ),
            (
                "subprocess ssh:a\nsubprocess ssh: \nx\n\n subprocess ssh:  b \nno subprocess ssh: c",
                Some("a b"),
            ),
            ("subprocess ssh: a\nsubprocess ssh:\nsubprocess ssh: a", Some("a")),
            (
                "subprocess ssh: a\nsubprocess ssh: b\nsubprocess ssh: c\nsubprocess ssh: d",
                Some("b c d"),
            ),
            ("subprocess ssh: a\nSource: b", Some("b")),
            // The last 3 lines, those repeated in a row counted once.
            ("Source: a\nb\nc", Some("a b c")),
            ("Source: a\nb\nc\nd", Some("b c d")),
            ("Source: a\nb\nc\nc", Some("a b c")),
            ("Source: a\nb\na", Some("a b a")),
            // The periods at the very end go, and the space before them.
            ("Source: a.\nb ...", Some("a. b")),
            ("Source: a. .", Some("a.")),
            ("Source: ..a.", Some("..a")),
            ("Source: ...", None),
        ];
        assert_said(archiver_cause, &cases);
    }

    #[test]
    fn the_message_is_rustic_s_summary() {
        // autorewritten
        #[rustfmt::skip]
        let cases = [
            (
                RUSTIC_NO_CONFIG,
                Some("No repository config file found for opendal:sftp:. Please check the repository."),
            ),
            (RUSTIC_REFUSED, Some("Checking for the presence of `config` in the backend failed.")),
            ("Fatal: wrong password or no key found\n", None),
            ("", None),
            // The heading is a line of its own, the last one counts.
            ("Message: a\nThe Message:\nb", None),
            ("Message:\nold\n\n Message: \r\n\r\n \n a \r\nb\n\nc", Some("a b")),
            ("Message:\nold\n\nMessage:\n\n\n", None),
            // The first 3 lines, as they are.
            ("Message:\na\na\nb.", Some("a a b.")),
            ("Message:\na\nb\nc\nd\n\ne", Some("a b c")),
        ];
        assert_said(archiver_message, &cases);
    }

    /// Both are cut after 400 characters (not bytes), once the final period
    /// is off the cause and a URL's password is redacted: the cut would
    /// split it (ext-audit 006).
    #[test]
    fn what_was_said_is_cut_last() {
        // autorewritten
        assert_eq!(CAUSE_MAX, 400);
        let e = |n: usize| "é".repeat(n);
        for (text, cause, message) in [
            (e(400), e(400), e(400)),
            (e(401), e(400) + "…", e(400) + "…"),
            (e(400) + ".", e(400), e(400) + "…"),
            (e(399) + " x", e(399) + " …", e(399) + " …"),
            (
                e(380) + " https://me:s3cretpassword@nas/r",
                e(380) + " https://me:REDACTED…",
                e(380) + " https://me:REDACTED…",
            ),
            (
                "https://me:s3cret@nas/r or https://u:s3cret@h/ then".into(),
                "https://me:REDACTED@nas/r or https://u:REDACTED@h/ then".into(),
                "https://me:REDACTED@nas/r or https://u:REDACTED@h/ then".into(),
            ),
        ] {
            assert_eq!(
                archiver_cause(&format!("Source:\n{text}\n")),
                Some(cause),
                "{text}"
            );
            assert_eq!(
                archiver_message(&format!("Message:\n{text}\n")),
                Some(message),
                "{text}"
            );
        }
    }

    #[test]
    fn the_files_not_restored() {
        // autorewritten
        let err = "\
[INFO] restore /no: contents not restored: x
[ERROR] restore /b c: contents not restored: read error
[ERROR] restore /no: owner not restored
[ERROR] restore /no: contents not restore: x
[ERROR] restore/no: contents not restored: x
  [ERROR] restore  /a : contents not restored\r
[ERROR] restore /d: contents not restored: e: contents not restored: x
[ERROR] restore /b c: contents not restored: again
[ERROR] restore : contents not restored: x
x [ERROR] restore /no: contents not restored: x
[ERROR] restore /e: contents not restored: x
";
        assert_eq!(archiver_lost_files(err), ["/b c", "/a", "/d", "/e"]);
        assert!(archiver_lost_files(RUSTIC_REFUSED).is_empty());
    }

    /// What `check` says; of two faults, the first checked.  `args_refused`
    /// starts with the same.
    #[test]
    fn the_key_goes_with_an_sftp_repository() {
        // autorewritten
        const NO_PATH: &str = "--repo: an sftp address is sftp://[USER@]HOST[:PORT]/PATH, its path from /: it names no path";
        const RELATIVE: &str = "--ssh-key k: not an absolute path";
        const NO_REPO: &str = "--ssh-key is for an sftp repository: give --repo sftp://... too";
        const NOT_SFTP: &str = "--ssh-key is for an sftp repository (--repo sftp://...)";
        const RESTICS: &str =
            "--ssh-key is for rustic-bko's sftp; /opt/restic-bko logs in with ssh's own keys";
        #[rustfmt::skip]
        let cases = [
            (RUSTIC, Some("sftp://nas/bko"), Some("/k"), None),
            (RUSTIC, Some("sftp://nas/bko"), None, None),
            (RUSTIC, Some("/srv/r"), None, None),
            (RUSTIC, None, None, None),
            (RUSTIC, Some("sftp://nas"), None, Some(NO_PATH)),
            (RUSTIC, Some("sftp://nas"), Some("k"), Some(NO_PATH)),
            (RUSTIC, Some("sftp://nas/bko"), Some("k"), Some(RELATIVE)),
            (RUSTIC, Some("/srv/r"), Some("k"), Some(RELATIVE)),
            (RUSTIC, None, Some("k"), Some(RELATIVE)),
            (RUSTIC, None, Some("/k"), Some(NO_REPO)),
            (RUSTIC, Some("/srv/r"), Some("/k"), Some(NOT_SFTP)),
            // Not looked into, for the space before it.
            (RUSTIC, Some(" sftp://nas"), Some("/k"), None),
            // restic-bko's own sftp addresses are its business.
            (RESTIC, Some("sftp://nas"), None, None),
            (RESTIC, Some("sftp://nas"), Some("/k"), Some(RESTICS)),
            (RESTIC, Some("sftp://nas/bko"), Some("k"), Some(RELATIVE)),
            (RESTIC, None, Some("/k"), Some(NO_REPO)),
            (RESTIC, Some("/srv/r"), Some("/k"), Some(NOT_SFTP)),
        ];
        for (archiver, repo, key, want) in cases {
            let said = check(archiver, repo, key);
            assert_eq!(said.as_deref(), want, "{archiver} {repo:?} {key:?}");
            assert_eq!(args_refused(archiver, repo, key, false), said);
            if want.is_some() || key.is_none() {
                assert_eq!(args_refused(archiver, repo, key, true), said);
            }
        }
        for key in ["", "~/k", "k/x"] {
            let want = format!("--ssh-key {key}: not an absolute path");
            assert_eq!(check(RUSTIC, None, Some(key)), Some(want));
        }
    }

    /// The key file itself is looked at under --json only, after `check`.
    #[test]
    fn a_key_file_must_be_private_under_json() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt;
        let t = TempDir::new("sftp-key");
        let set_mode = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set_mode(t.path(), 0o700);
        // Its last newline is no fault: a key isn't typed.
        for (name, mode) in [("private", 0o600), ("open", 0o644)] {
            std::fs::write(t.path().join(name), "a made-up key\n").unwrap();
            set_mode(&t.path().join(name), mode);
        }
        let key = |name: &str| t.path().join(name).display().to_string();
        let sftp = Some("sftp://nas/x");
        let refused = |name: &str, json: bool| args_refused(RUSTIC, sftp, Some(&key(name)), json);
        let because = |name: &str, why: &str| {
            let key = key(name);
            Some(format!(
                "--ssh-key {key}: {why}; under --json it must be a private file of bko-holt's own user"
            ))
        };
        assert_eq!(refused("private", true), None);
        assert_eq!(refused("open", false), None);
        assert_eq!(
            refused("open", true),
            because("open", "has mode 644: group or others may read it")
        );
        assert_eq!(refused("missing", true), because("missing", "isn't there"));
    }
}
