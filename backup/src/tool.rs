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
use std::sync::atomic::AtomicBool;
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

/// Runs EXE with ARGS.  At TIMEOUT it gets a SIGTERM, and a SIGKILL if it is
/// still there `exec::GRACE` later.
///
/// # Errors
///
/// It couldn't be started, or waited for.  One that failed, or was stopped, is
/// no error here: see `Out`.
pub fn run(exe: &Program, args: &[String], timeout: Duration) -> Result<Out, String> {
    run_stoppable(exe, args, &[], timeout, None)
}

/// `run`, with MORE added to the environment (of two values for one name, the
/// later counts), and stopped as at TIMEOUT once STOP is set (by bko-backup's
/// own SIGTERM, SIGINT or SIGHUP).  If STOP is set already, it isn't started:
/// no error either (`End::Stopped`).
///
/// # Errors
///
/// It couldn't be started, or waited for.
pub fn run_stoppable(
    exe: &Program,
    args: &[String],
    more: &[(&str, &str)],
    timeout: Duration,
    stop: Option<&AtomicBool>,
) -> Result<Out, String> {
    run_with(exe, args, more, timeout, stop, true)
}

/// Runs the system's tool NAME (`which`) with ARGS, as `run` does.
///
/// # Errors
///
/// It isn't installed, or couldn't be started or waited for.
pub fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
    system_with(name, args, timeout, true)
}

/// `system`, but never a SIGKILL: after the SIGTERM at TIMEOUT the tool is
/// waited for, however long it takes.  For lvcreate and lvremove, which may
/// hold a device suspended until they end.
///
/// # Errors
///
/// It isn't installed, or couldn't be started or waited for.
pub fn system_term_only(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
    system_with(name, args, timeout, false)
}

/// `system`; KILL is `Call::kill`.
fn system_with(name: &str, args: &[&str], timeout: Duration, kill: bool) -> Result<Out, String> {
    let exe = which(name).ok_or_else(|| format!("{name} isn't installed (in {PATH})"))?;
    let args: Vec<String> = args.iter().copied().map(String::from).collect();
    run_with(&exe.into(), &args, &[], timeout, None, kill)
}

/// `run_stoppable`; KILL is `Call::kill`.
fn run_with(
    exe: &Program,
    args: &[String],
    more: &[(&str, &str)],
    timeout: Duration,
    stop: Option<&AtomicBool>,
    kill: bool,
) -> Result<Out, String> {
    // autorewritten
    // MORE comes last, so that it can replace one of ours.
    let env: Vec<(String, String)> = [("PATH", PATH), ("LC_ALL", "C")]
        .iter()
        .chain(more)
        .map(|&(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let call = Call {
        exe,
        argv: args,
        env: &env,
        stdout_max: 64 << 20,
        timeout: Some(timeout),
        // It knows no secret, as these children are given none.  bko-holt's
        // own scrubs still see each line of standard error.
        redactor: &Redactor::new(),
        stop,
        halt: None,
        log: None,
        kill,
    };
    let ran =
        exec::run(&call, &mut |_| {}).map_err(|e| format!("{}: {e}", exe.name().display()))?;
    Ok(Out {
        end: ran.end,
        stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
        stderr: ran.stderr.join("\n"),
    })
}

/// The command line, for a message: NAME and ARGS with a space between, none
/// quoted.
pub fn shown(name: &str, args: &[&str]) -> String {
    let mut words = vec![name];
    words.extend(args);
    words.join(" ")
}

#[cfg(test)]
mod tests {
    // These need sh, env, sleep, head and mkfifo in `DIRS`.

    use super::{DIRS, Out, PATH, run, run_stoppable, shown, system, system_term_only, which};
    use crate::program::Program;
    use crate::rustic::exec::{End, GRACE};
    use bko_holt::testutil::TempDir;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// For a child that ends by itself: never reached.
    const T: Duration = Duration::from_secs(600);

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().copied().map(String::from).collect()
    }

    /// What the system's tool NAME gives, run in each of the four ways at
    /// once: none may be stopped before TIMEOUT.
    fn each_way(name: &str, args: &[&str], timeout: Duration) -> [(&'static str, Out); 4] {
        // autorewritten
        let (exe, owned) = (which(name).unwrap().into(), strings(args));
        let unset = AtomicBool::new(false);
        let ways: [(_, &(dyn Fn() -> Result<Out, String> + Sync)); 4] = [
            ("run", &|| run(&exe, &owned, timeout)),
            ("run_stoppable", &|| {
                run_stoppable(&exe, &owned, &[], timeout, Some(&unset))
            }),
            ("system", &|| system(name, args, timeout)),
            ("system_term_only", &|| {
                system_term_only(name, args, timeout)
            }),
        ];
        std::thread::scope(|s| {
            let started = ways.map(|(way, ran)| {
                let timed = move || {
                    let start = Instant::now();
                    let o = ran().unwrap();
                    let early = o.end == End::TimedOut && start.elapsed() < timeout;
                    assert!(!early, "{way}: stopped too early");
                    o
                };
                (way, s.spawn(timed))
            });
            started.map(|(way, child)| (way, child.join().expect(way)))
        })
    }

    fn sorted_lines(text: &str) -> Vec<&str> {
        let mut lines: Vec<_> = text.lines().collect();
        lines.sort_unstable();
        lines
    }

    #[test]
    fn the_first_directory_that_has_it() {
        // autorewritten
        assert_eq!(DIRS, ["/usr/sbin", "/usr/bin", "/sbin", "/bin"]);
        assert_eq!(PATH, "/usr/sbin:/usr/bin:/sbin:/bin");
        // With a merged /usr, sh is in at least two of them.
        for name in ["sh", "env", "../bin/sh", "mount"] {
            let mut all = DIRS.iter().map(|dir| format!("{dir}/{name}"));
            let first = all.find(|at| Path::new(at).is_file());
            assert_eq!(which(name), first.map(PathBuf::from), "{name}");
        }
        for name in ["", "..", "/", "no-such-tool", "sh/", " sh", "sh ", "s\0h"] {
            assert_eq!(which(name), None, "{name:?}");
        }
    }

    /// An absolute name is looked at where it is, so files of any kind can be
    /// tried.
    #[test]
    fn what_counts_as_a_program() {
        // autorewritten
        let t = TempDir::new("bkob-tool-which");
        let t = fs::canonicalize(t.path()).unwrap();
        let Some(folder) = t.to_str() else {
            return; // A name is a str, so no file here has one.
        };
        for mode in [0o100, 0o010, 0o001, 0o644, 0o666] {
            let at = t.join(format!("{mode:o}"));
            fs::write(&at, "").unwrap();
            fs::set_permissions(&at, Permissions::from_mode(mode)).unwrap();
        }
        fs::create_dir(t.join("folder")).unwrap();
        let fifo = format!("{folder}/fifo");
        assert!(system("mkfifo", &["-m", "755", &fifo], T).unwrap().ok());
        for to in ["1", "644", "folder", "none"] {
            symlink(to, t.join(format!("to-{to}"))).unwrap();
        }
        for (name, is_one) in [
            ("100", true),
            ("10", true),
            ("1", true),
            ("644", false),
            ("666", false),
            ("folder", false),
            ("fifo", false),
            ("to-1", true),
            ("to-644", false),
            ("to-folder", false),
            ("to-none", false),
        ] {
            let at = format!("{folder}/{name}");
            // The link itself is what is found, not what it leads to.
            assert_eq!(which(&at), is_one.then(|| at.into()), "{name}");
        }
    }

    #[test]
    fn why_it_failed() {
        // autorewritten
        let exit = End::Exit(3);
        for (end, stderr, want) in [
            (exit, "", "`x -y` exited 3"),
            (exit, "a", "`x -y` exited 3: a"),
            (exit, "a\nb\n", "`x -y` exited 3: a / b"),
            (exit, "a\r\nb\r\n", "`x -y` exited 3: a / b"),
            (exit, "a\nb\nc", "`x -y` exited 3: a / b / c"),
            (exit, "a\nb\nc\nd", "`x -y` exited 3: b / c / d"),
            (exit, "a\nb\nc\nd\ne", "`x -y` exited 3: c / d / e"),
            // A blank line counts as one.
            (exit, "\n", "`x -y` exited 3: "),
            (exit, "a\n\n b \n\n", "`x -y` exited 3:  /  b  / "),
            (End::Exit(0), "a", "`x -y` exited 0: a"),
            (End::Signal(9), "", "`x -y` was killed by signal 9"),
            (
                End::TimedOut,
                "a",
                "`x -y` took too long and was stopped: a",
            ),
        ] {
            let stdout = "not said".to_string();
            let stderr = stderr.to_string();
            let o = Out {
                end,
                stdout,
                stderr,
            };
            assert_eq!(o.why("x -y"), want, "{o:?}");
            assert_eq!(o.ok(), end == End::Exit(0), "{o:?}");
            let fields = format!("{end:?}, stdout: {:?}, stderr: {:?}", o.stdout, o.stderr);
            assert_eq!(format!("{o:?}"), format!("Out {{ end: {fields} }}"));
        }
    }

    /// The arguments arrive as they are, standard input is empty, and what
    /// the child writes comes back whole.
    #[test]
    fn in_and_out() {
        // autorewritten
        let script = r#"
            cat; printf '<%s>' "$@"; printf 'o\377\n\n'
            printf 'a\377\n\nb\n' >&2; exit 3"#;
        let given = ["", " two  words ", "*$x", "new\nline", "\u{e9}"];
        let args = [&["-c", script, "sh"][..], &given].concat();
        for (way, o) in each_way("sh", &args, T) {
            assert_eq!(o.end, End::Exit(3), "{way}");
            let want = "<>< two  words ><*$x><new\nline><\u{e9}>o\u{fffd}\n\n";
            assert_eq!(o.stdout, want, "{way}");
            assert_eq!(o.stderr, "a\u{fffd}\n\nb", "{way}");
        }
        // It is called by the path found.
        let own = format!("{}\n", which("sh").unwrap().display());
        for (way, o) in each_way("sh", &["-c", "echo \"$0\"; kill -9 $$"], T) {
            assert_eq!((o.end, o.stdout), (End::Signal(9), own.clone()), "{way}");
        }
    }

    #[test]
    fn the_whole_environment() {
        // autorewritten
        let path = format!("PATH={PATH}");
        for (way, o) in each_way("env", &[], T) {
            assert_eq!(sorted_lines(&o.stdout), ["LC_ALL=C", &path], "{way}");
        }
        // The last of a name counts, ours too.
        let env = which("env").unwrap().into();
        let more = [
            ("B", "x=y z"),
            ("A", "1"),
            ("LC_ALL", "D"),
            ("PATH", "/p"),
            ("C", ""),
            ("A", "2"),
        ];
        let o = run_stoppable(&env, &[], &more, T, None).unwrap();
        let want = ["A=2", "B=x=y z", "C=", "LC_ALL=D", "PATH=/p"];
        assert_eq!(sorted_lines(&o.stdout), want);
    }

    #[test]
    fn at_most_64_mib() {
        for (bytes, end, len) in [
            ("67108864", End::Exit(0), 64 << 20),
            ("67108865", End::TooMuch, 0),
        ] {
            let script = "exec head -c $0 /dev/zero";
            let o = system("sh", &["-c", script, bytes], T).unwrap();
            assert_eq!((o.end, o.stdout.len()), (end, len));
        }
    }

    #[test]
    fn what_cant_be_run() {
        // autorewritten
        let sh = which("sh").unwrap();
        let sh = sh.display();
        for (way, system) in [
            ("system", system as fn(&_, &_, _) -> _),
            ("system_term_only", system_term_only),
        ] {
            let ran: Result<Out, String> = system("no-such-tool-here", &[], T);
            assert_eq!(
                ran.unwrap_err(),
                "no-such-tool-here isn't installed (in /usr/sbin:/usr/bin:/sbin:/bin)",
                "{way}"
            );
            // No argument can hold a NUL: refused before there is a child.
            let e = system("sh", &["a\0b"], T).unwrap_err();
            let want = format!("{sh}: {sh} couldn't be started: ");
            assert!(e.starts_with(&want), "{way}: {e}");
        }
        let none = "/nonexistent/tool".into();
        let why = std::io::Error::from_raw_os_error(2);
        let want = format!("/nonexistent/tool: /nonexistent/tool couldn't be started: {why}");
        assert_eq!(run(&none, &[], T).unwrap_err(), want);
        let ran = run_stoppable(&none, &[], &[], T, None);
        assert_eq!(ran.unwrap_err(), want);
        // A checked copy (program.rs) goes by its program's name.
        let t = TempDir::new("bkob-tool-copy");
        let name = Path::new("/nonexistent/tool");
        let copy = Program::copied(name, b"#!/nonexistent/sh\n", t.path()).unwrap();
        let e = run(&copy, &[], T).unwrap_err();
        let want = "/nonexistent/tool: /nonexistent/tool (its checked copy, ";
        assert!(e.starts_with(want), "{e}");
    }

    #[test]
    fn the_timeout() {
        for (way, o) in each_way("sleep", &["20"], Duration::from_millis(300)) {
            assert_eq!(o.end, End::TimedOut, "{way}");
        }
    }

    #[test]
    fn the_stop_flag() {
        // autorewritten
        // Set already: nothing is started, so nothing is missed.
        let stop = AtomicBool::new(true);
        let o = run_stoppable(&"/nonexistent/tool".into(), &[], &[], T, Some(&stop)).unwrap();
        assert_eq!((o.end, &*o.stdout, &*o.stderr), (End::Stopped, "", ""));

        // Set while it runs.
        let stop = AtomicBool::new(false);
        let sleep = which("sleep").unwrap().into();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::SeqCst);
            });
            let o = run_stoppable(&sleep, &strings(&["20"]), &[], T, Some(&stop));
            assert_eq!(o.unwrap().end, End::Stopped);
        });
    }

    /// A child that puts the SIGTERM off gets a SIGKILL `GRACE` later, but
    /// from `system_term_only` never: a kill there can leave a device
    /// suspended.  Takes some 12 s, all spent waiting.
    #[test]
    fn only_term_only_never_kills() {
        // autorewritten
        // sh runs its trap only when sleep, which gets no signal, has ended.
        // A killed sh leaves sleep behind, but it has the pipes open, so it
        // is waited for all the same.
        let script = "trap 'echo term' TERM; echo ready; sleep $0; echo done";
        let want = [
            ("run", End::TimedOut, "ready\n"),
            ("run_stoppable", End::TimedOut, "ready\n"),
            ("system", End::TimedOut, "ready\n"),
            ("system_term_only", End::TimedOut, "ready\nterm\ndone\n"),
        ];
        // On a slow machine the SIGTERM can come before the trap is set, or
        // the SIGKILL after sleep's end: then once more, with more time for
        // both.  A wrong signal is wrong each time.
        let tries = [1, 4, 12].map(|n| {
            let timeout = Duration::from_millis(500 * n);
            let secs = (timeout + GRACE).as_secs() + 2 * n;
            (timeout, secs.to_string())
        });
        let mut got = Vec::new();
        for (timeout, secs) in tries {
            let ran = each_way("sh", &["-c", script, &secs], timeout);
            if ran.each_ref().map(|(way, o)| (*way, o.end, &*o.stdout)) == want {
                return;
            }
            got.push(ran);
        }
        panic!("{got:#?}");
    }

    #[test]
    fn the_command_line_shown() {
        for (name, args, want) in [
            ("mount", &["-t", "zfs"][..], "mount -t zfs"),
            ("lvs", &[], "lvs"),
            ("", &["", "a b", ""], "  a b "),
            ("a", &["b"; 12], "a b b b b b b b b b b b b"),
        ] {
            assert_eq!(shown(name, args), want);
        }
    }
}
