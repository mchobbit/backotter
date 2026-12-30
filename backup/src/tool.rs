//! Runs the system's own tools (mount, zpool, zfs, lvs, btrfs,
//! clr-boot-manager, systemd-detect-virt) as children, and bko-holt the same
//! way.  The tools are looked for in the system's own directories only, never
//! in the caller's `PATH`.
//!
//! A child's environment is its own: `PATH` (those directories) and
//! `LC_ALL=C`, since its output is parsed.  Like rustic-bko (rustic/exec.rs),
//! it has an empty standard input and a timeout, and gets a SIGTERM should
//! bko-backup die first (Linux).  It runs in bko-backup's mount namespace:
//! what it mounts, only bko-backup and its children see.

use crate::program::Program;
use crate::rustic::exec::{self, Call, End};
use crate::rustic::redact::Redactor;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the system's tools are looked for, in this order.
pub const DIRS: &[&str] = &["/usr/sbin", "/usr/bin", "/sbin", "/bin"];

/// The children's `PATH`: `DIRS`.
pub const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// NAME's path in the first of `DIRS` that has it as a program: a regular
/// file, or a link to one, that someone may execute.  An absolute NAME is that
/// path, whatever the directory.
pub fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    DIRS.iter().map(|dir| Path::new(dir).join(name)).find(|at| {
        std::fs::metadata(at).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// What a tool gave.
#[derive(Debug)]
pub struct Out {
    pub end: End,
    /// Its standard output, with U+FFFD for what isn't UTF-8: what came before
    /// it was stopped, if it was, but empty after `End::TooMuch` (more than
    /// 64 MiB).
    pub stdout: String,
    /// Its standard error, with U+FFFD too: the last `exec::KEEP_LINES` lines.
    pub stderr: String,
}

impl Out {
    /// Whether it ended by itself, with status 0.
    pub fn ok(&self) -> bool {
        self.end == End::Exit(0)
    }

    /// Why it failed, for a message: SHOWN (its command line, see `shown`),
    /// how it ended, and the last three lines of its standard error, if any:
    /// `` `SHOWN` exited 1: LINE / LINE / LINE ``.
    pub fn why(&self, shown: &str) -> String {
        let mut last: Vec<&str> = self.stderr.lines().rev().take(3).collect();
        last.reverse();
        let ended = format!("`{shown}` {}", self.end);
        if last.is_empty() {
            ended
        } else {
            format!("{ended}: {}", last.join(" / "))
        }
    }
}

/// Runs EXE with ARGS, stopped after TIMEOUT.
///
/// # Errors
///
/// It couldn't be started.
pub fn run(exe: &Program, args: &[String], timeout: Duration) -> Result<Out, String> {
    run_stoppable(exe, args, &[], timeout, None)
}

/// `run`, MORE added to its environment, stopped too when STOP is set (the
/// run's SIGTERM, SIGINT or SIGHUP): the child is stopped as a timeout
/// stops it.
///
/// # Errors
///
/// It couldn't be started.
pub fn run_stoppable(
    exe: &Program,
    args: &[String],
    more: &[(&str, &str)],
    timeout: Duration,
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Out, String> {
    run_with(exe, args, more, timeout, stop, true)
}

/// `system`, stopped only by a SIGTERM at TIMEOUT and then waited for,
/// however long it takes: never `SIGKILL`ed (lvcreate and lvremove, which
/// may hold a device suspended until they end).
///
/// # Errors
///
/// It isn't installed, or couldn't be started.
pub fn system_term_only(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
    let exe = which(name).ok_or_else(|| format!("{name} isn't installed (in {PATH})"))?;
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    run_with(&exe.into(), &args, &[], timeout, None, false)
}

fn run_with(
    exe: &Program,
    args: &[String],
    more: &[(&str, &str)],
    timeout: Duration,
    stop: Option<&std::sync::atomic::AtomicBool>,
    kill: bool,
) -> Result<Out, String> {
    let mut env = vec![
        ("PATH".to_string(), PATH.to_string()),
        ("LC_ALL".to_string(), "C".to_string()),
    ];
    env.extend(
        more.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
    );
    let redactor = Redactor::new();
    let ran = exec::run(
        &Call {
            exe,
            argv: args,
            env: &env,
            stdout_max: 64 << 20,
            timeout: Some(timeout),
            redactor: &redactor,
            stop,
            halt: None,
            log: None,
            kill,
        },
        &mut |_| {},
    )
    .map_err(|e| format!("{}: {e}", exe.name().display()))?;
    Ok(Out {
        end: ran.end,
        stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
        stderr: ran.stderr.join("\n"),
    })
}

/// Runs the system's tool NAME (`which`) with ARGS.
///
/// # Errors
///
/// It isn't installed, or couldn't be started.
pub fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
    let exe = which(name).ok_or_else(|| format!("{name} isn't installed (in {PATH})"))?;
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    run(&exe.into(), &args, timeout)
}

/// The command line as said: `NAME ARG...`.
pub fn shown(name: &str, args: &[&str]) -> String {
    std::iter::once(name)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_runs() {
        let Some(sh) = which("sh") else {
            return;
        };
        let o = run(
            &sh.into(),
            &["-c".into(), "echo $PATH; echo oops >&2; exit 3".into()],
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(o.end, End::Exit(3));
        assert_eq!(o.stdout.trim(), PATH);
        assert!(!o.ok());
        assert_eq!(o.why("sh -c x"), "`sh -c x` exited 3: oops");
        assert!(which("no-such-tool-here").is_none());
        assert!(
            system("no-such-tool-here", &[], Duration::from_secs(1))
                .unwrap_err()
                .contains("isn't installed")
        );
        assert_eq!(shown("mount", &["-t", "zfs"]), "mount -t zfs");
    }
}
