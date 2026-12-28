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
        // DECISION(sftp-keys-only): sftp works with a key file only. Alternative: ask for a
        // password. User, 2026-12-10.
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

/// The ssh masters of one archiver run.  opendal's sftp service logs in
/// through the `openssh` crate, which starts `ssh -M -f -N -o
/// ControlPersist=yes` with its control socket in
/// `$XDG_STATE_HOME/.ssh-connectionXXXXXX/master` (else
/// `~/.local/state`): the master daemonizes, out of the archiver's process
/// group, and only the session's drop (`ssh -O exit`) ends it.  An archiver
/// that is killed (a dump over its cap, a stop, a panic's SIGKILL) or that
/// exits without that drop leaves it logged in to the server for good.
///
/// So each run with an sftp repository's variables gets a new private
/// directory as its `XDG_STATE_HOME` (under the one bko-holt was given,
/// so bko-rescue's sweep finds it when bko-holt itself is killed; else
/// `RUN_DIR` as root, the temporary directory otherwise), and when it is
/// done, however it ended, each master's socket in it gets `ssh -O exit`
/// and the directory goes.  The variable is set on the process only, not
/// in the step's `env`: a path new each run would change the plan.
pub struct Masters {
    dir: Option<std::path::PathBuf>,
}

/// The variable `openssh` reads for its control directory.
pub const STATE_VAR: &str = "XDG_STATE_HOME";

/// How long `ssh -O exit` may take on one socket.
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl Masters {
    /// For a run with ENV: a directory when ENV is an sftp repository's
    /// (`OPENDAL_ENDPOINT` in it), else none.
    pub fn for_env(env: &[(String, String)]) -> Masters {
        if !env.iter().any(|(k, _)| k == "OPENDAL_ENDPOINT") {
            return Masters { dir: None };
        }
        let base = std::env::var_os(STATE_VAR)
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                if crate::sys::euid() == 0 {
                    std::path::PathBuf::from(crate::load::RUN_DIR)
                } else {
                    std::env::temp_dir()
                }
            });
        Masters::in_base(&base)
    }

    /// A new directory 0700 in BASE (made too, 0700, when missing); none
    /// when it can't be made (the run goes on as before).
    fn in_base(base: &std::path::Path) -> Masters {
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        if !base.is_dir() {
            let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(base);
        }
        let pid = std::process::id();
        for _ in 0..100 {
            let n = N.fetch_add(1, Ordering::Relaxed);
            // Short: the socket's path, with ssh's own suffix while it
            // binds, must fit in a sockaddr_un's 108 bytes.
            let d = base.join(format!("h{pid}.{n}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&d) {
                Ok(()) => return Masters { dir: Some(d) },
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

    /// COMMAND given the directory as `STATE_VAR`, if there is one.
    pub fn set(&self, command: &mut std::process::Command) {
        if let Some(d) = &self.dir {
            command.env(STATE_VAR, d);
        }
    }
}

impl Drop for Masters {
    fn drop(&mut self) {
        if let Some(d) = self.dir.take() {
            if let Some(ssh) = ssh_program() {
                end_masters(&d, &ssh);
            }
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}

/// The ssh the archiver ran: the first on PATH, else in `SYSTEM_PATH`.
fn ssh_program() -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .chain(crate::sys::SYSTEM_PATH.split(':'))
        .filter(|d| d.starts_with('/'))
        .map(|d| std::path::Path::new(d).join("ssh"))
        .find(|p| p.is_file())
}

/// The masters' sockets in DIR: each `master` socket in a
/// `.ssh-connection*` directory, at most three levels down, links never
/// followed.
pub fn master_sockets(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    use std::os::unix::fs::FileTypeExt;
    fn walk(d: &std::path::Path, depth: u32, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if !t.is_dir() {
                continue;
            }
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with(".ssh-connection") {
                let m = p.join("master");
                if std::fs::symlink_metadata(&m).is_ok_and(|x| x.file_type().is_socket()) {
                    out.push(m);
                }
            } else if depth > 1 {
                walk(&p, depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 3, &mut out);
    out.sort();
    out
}

/// `SSH -S SOCKET -O exit` for each master's socket in DIR, each given
/// `EXIT_WAIT`.
pub fn end_masters(dir: &std::path::Path, ssh: &std::path::Path) {
    use std::process::{Command, Stdio};
    for s in master_sockets(dir) {
        let Ok(mut child) = Command::new(ssh)
            .arg("-S")
            .arg(&s)
            .args(["-O", "exit", "bko-master"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let t0 = std::time::Instant::now();
        while matches!(child.try_wait(), Ok(None)) {
            if t0.elapsed() >= EXIT_WAIT {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// The longest `archiver_cause`, in characters.
const CAUSE_MAX: usize = 400;

/// Why the archiver failed, from its standard error ERR, where its last
/// lines don't say: the last `Source:` block of an opendal error (rustic-bko
/// logs each failed opendal operation so, and for its sftp service the
/// block holds ssh's own words: a refused key, an unknown host key, a
/// closed port, while rustic's `Message:` and its last lines only say the
/// backend failed), else restic-bko's `subprocess ssh: ` lines (its sftp
/// backend passes ssh's standard error on so).  At most the block's last 3
/// lines, joined with a space, every URL's password redacted, its final
/// period dropped, at most `CAUSE_MAX` characters; None when ERR has
/// neither.
pub fn archiver_cause(err: &str) -> Option<String> {
    let lines: Vec<&str> = err.lines().map(str::trim).collect();
    let block: Vec<&str> = match lines.iter().rposition(|l| l.starts_with("Source:")) {
        Some(i) => std::iter::once(lines[i]["Source:".len()..].trim())
            .chain(
                lines[i + 1..]
                    .iter()
                    .copied()
                    .take_while(|l| !l.is_empty() && !matches!(*l, "Backtrace:" | "Context:")),
            )
            .filter(|l| !l.is_empty())
            .collect(),
        None => lines
            .iter()
            .filter_map(|l| l.strip_prefix("subprocess ssh:"))
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect(),
    };
    let mut block = block;
    block.dedup();
    let last = &block[block.len().saturating_sub(3)..];
    let text = last.join(" ");
    // Every URL's password redacted before the cut, which could leave a
    // password's start the redaction no longer sees (ext-audit 006).
    let text = crate::load::plan::text_repo_redacted(&text);
    let text = text.trim_end_matches('.').trim_end();
    if text.is_empty() {
        return None;
    }
    Some(if text.chars().count() > CAUSE_MAX {
        text.chars().take(CAUSE_MAX).collect::<String>() + "…"
    } else {
        text.to_string()
    })
}

/// What rustic-bko's own error says, from its standard error ERR: the
/// paragraph after its last `Message:` line (rustic's summary, e.g. `No
/// repository config file found for opendal:sftp:. Please check the
/// repository.`), which sits above its `Some additional details` and
/// backtrace lines, so a failure's last lines leave it out.  At most the
/// paragraph's first 3 lines, joined with a space, every URL's password
/// redacted, at most `CAUSE_MAX` characters; None when ERR has none.
pub fn archiver_message(err: &str) -> Option<String> {
    let lines: Vec<&str> = err.lines().map(str::trim).collect();
    let i = lines.iter().rposition(|l| *l == "Message:")?;
    let para: Vec<&str> = lines[i + 1..]
        .iter()
        .copied()
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty())
        .take(3)
        .collect();
    let text = para.join(" ");
    // Redacted before the cut (ext-audit 006).
    let text = crate::load::plan::text_repo_redacted(&text);
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(if text.chars().count() > CAUSE_MAX {
        text.chars().take(CAUSE_MAX).collect::<String>() + "…"
    } else {
        text.to_string()
    })
}

/// The files rustic-bko could not restore the contents of, from its standard
/// error ERR: each `[ERROR] restore PATH: contents not restored: ...` line
/// (its exit 1, "the contents of N files could not be restored"), PATH as
/// written there, in the order given and without a repeat.  Empty when ERR
/// has none.
pub fn archiver_lost_files(err: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in err.lines() {
        let Some(rest) = l.trim().strip_prefix("[ERROR] restore ") else {
            continue;
        };
        let Some((path, _)) = rest.split_once(": contents not restored") else {
            continue;
        };
        let path = path.trim();
        if !path.is_empty() && !out.iter().any(|p| p == path) {
            out.push(path.to_string());
        }
    }
    out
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
