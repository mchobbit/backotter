//! `bko-rescue --ui=pipe` as a process, on its real fds (docs/design/ui.md,
//! "bko-rescue-gui: the pipe protocol and the skin", "Errors and endings"):
//! the hello, a wrong version's bye and exit 3, a closed stdin as a
//! hang-up (129), SIGTERM to its own pid (bye `signal`, 143), the bye only
//! once the session's files are gone, and nothing but JSON lines on
//! stdout.  The app runs on testvm/rescue's fakes, in a dry run.

#![cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use bko_rescue::json::{self, Value};

const HELLO: &str = r#"{"bko_rescue_ui":1,"type":"hello","program":"bko-rescue-gui","version":"0.1.0"}"#;
const WAIT: Duration = Duration::from_secs(60);

fn fakes() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testvm/rescue")
}

/// A directory with a `python3` in it, for the fakes' `#!/usr/bin/env
/// python3` under the PATH `Run` gives: the BSDs package python3.12 and
/// the like in /usr/local/bin (NetBSD: /usr/pkg/bin), with no python3 on
/// /usr/bin:/bin.  A link to the first python3, else python3.N, on this
/// test's own PATH or in those two.
fn python_dir(dir: &Path) -> PathBuf {
    let pb = dir.join("python-bin");
    fs::create_dir_all(&pb).unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).chain(["/usr/local/bin", "/usr/pkg/bin"].map(PathBuf::from)).collect();
    let names = std::iter::once("python3".to_string()).chain((11..=20).rev().map(|n| format!("python3.{n}")));
    for name in names {
        if let Some(p) = dirs.iter().map(|d| d.join(&name)).find(|p| p.is_file()) {
            std::os::unix::fs::symlink(p, pb.join("python3")).unwrap();
            break;
        }
    }
    pb
}

/// One bko-rescue on the fakes, in a directory of its own.
struct Run {
    dir: PathBuf,
    run_dir: PathBuf,
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    /// Every stdout line, as read.
    seen: Vec<String>,
    stderr: Option<JoinHandle<Vec<u8>>>,
}

impl Run {
    fn start(name: &str) -> Run {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("bko-rescue-pipe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("holt-run")).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(dir.join("holt-run"), fs::Permissions::from_mode(0o700)).unwrap();
        let run_dir = dir.join("run");
        let f = fakes();
        let path = format!(
            "{}:{}:{}:/usr/bin:/bin",
            f.join("fake-ssh").display(),
            f.join("fake-bin").display(),
            python_dir(&dir).display()
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_bko-rescue"))
            .arg("--ui=pipe")
            .arg("--dry-run")
            .arg("--holt")
            .arg(f.join("fake-bko-holt"))
            .arg("--rustic")
            .arg(f.join("fake-rustic-bko"))
            .env_clear()
            .env("LANG", "C.UTF-8")
            // Not UTF-8, as in a directory of an old disk: every child's
            // environment is made with it here.
            .env("PWD", std::ffi::OsStr::from_bytes(b"/mnt/B\xfcro"))
            .env("PATH", path)
            .env("BKO_RESCUE_RUN_DIR", &run_dir)
            .env("FAKE_BKO_HOLT_SCENARIO", f.join("scenarios/app-dry"))
            .env("FAKE_BKO_RUSTIC_SCENARIO", f.join("rustic/lovelace"))
            .env("FAKE_BKO_HOLT_LOG", dir.join("fake.log"))
            .env("FAKE_BKO_HOLT_RUN_DIR", dir.join("holt-run"))
            .env("FAKE_BKO_HOLT_STATE", dir.join("state"))
            .env("BKO_RESCUE_ASSUME_REACHABLE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for l in BufReader::new(out).split(b'\n') {
                let Ok(l) = l else { break };
                let _ = tx.send(String::from_utf8(l).map_err(|_| "<not utf-8>".to_string()));
            }
        });
        let mut err = child.stderr.take().unwrap();
        let stderr = Some(thread::spawn(move || {
            let mut v = Vec::new();
            let _ = err.read_to_end(&mut v);
            v
        }));
        let stdin = child.stdin.take();
        Run { dir, run_dir, child, stdin, lines, seen: Vec::new(), stderr }
    }

    /// The next stdout line, a JSON object; None at EOF.
    fn next(&mut self) -> Option<Value> {
        let l = match self.lines.recv_timeout(WAIT) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(e) => panic!("no line from bko-rescue in {WAIT:?}: {e}; so far {:?}", self.seen),
        };
        let l = l.unwrap_or_else(|e| panic!("stdout: {e}"));
        let v = json::parse(&l).unwrap_or_else(|e| panic!("stdout holds a line that isn't JSON ({e:?}): {l:?}"));
        assert!(matches!(v, Value::Obj(_)), "not an object: {l}");
        self.seen.push(l);
        Some(v)
    }

    fn send(&mut self, line: &str) {
        let s = self.stdin.as_mut().unwrap();
        s.write_all(line.as_bytes()).unwrap();
        s.write_all(b"\n").unwrap();
        s.flush().unwrap();
    }

    /// The handshake, then messages until the first dialog's.
    fn to_first_dialog(&mut self) -> Value {
        let h = self.next().expect("a hello");
        assert_eq!((h.get_str("type"), h.get_u64("bko_rescue_ui"), h.get_bool("dry_run")), (Some("hello"), Some(1), Some(true)));
        self.send(HELLO);
        loop {
            let m = self.next().expect("a dialog before EOF");
            if m.get("chrome").is_some() {
                return m;
            }
        }
    }

    /// The exit status: its code, or 128 + the signal that ended it.
    fn wait(&mut self) -> i32 {
        self.stdin.take();
        let st = self.child.wait().unwrap();
        st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))
    }

    fn stderr(&mut self) -> String {
        String::from_utf8_lossy(&self.stderr.take().unwrap().join().unwrap()).into_owned()
    }

    /// What is left of the session's directory under BKO_RESCUE_RUN_DIR.
    fn left(&self) -> Vec<String> {
        fs::read_dir(&self.run_dir).map_or_else(|_| Vec::new(), |rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Our own child only, by its pid.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn an_odd_argument_and_a_gone_terminal_end_in_no_panic() {
    let exe = env!("CARGO_BIN_EXE_bko-rescue");
    let o = Command::new(exe).arg("--holt").arg(std::ffi::OsStr::from_bytes(b"/mnt/B\xfcro/bko-holt")).output().unwrap();
    let e = String::from_utf8(o.stderr).unwrap();
    assert_eq!(o.status.code(), Some(2), "{e}");
    assert!(e.starts_with("bko-rescue: /mnt/B?ro/bko-holt: not UTF-8 text\nusage: bko-rescue"), "{e}");
    // Standard output and error on a stream whose reader has gone.
    for (args, code) in [(&["--version"][..], 0), (&["--frobnicate"], 2)] {
        let gone = || {
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            drop(theirs);
            std::os::fd::OwnedFd::from(ours)
        };
        let s = Command::new(exe).args(args).stdout(gone()).stderr(gone()).status().unwrap();
        assert_eq!(s.code(), Some(code), "{args:?}");
    }
}

#[test]
fn another_version_is_a_bye_and_exit_3() {
    let mut r = Run::start("version");
    let h = r.next().expect("a hello");
    assert_eq!(h.get_str("type"), Some("hello"));
    r.send(&HELLO.replace(":1,", ":2,"));
    let b = r.next().expect("a bye");
    assert_eq!((b.get_str("type"), b.get_str("why"), b.get_u64("code")), (Some("bye"), Some("version"), Some(3)));
    assert!(r.next().is_none(), "nothing after the bye: {:?}", r.seen);
    assert_eq!(r.wait(), 3);
    let e = r.stderr();
    assert!(e.contains("the GUI speaks another version"), "{e}");
}

#[test]
fn a_closed_stdin_is_a_hang_up_and_the_bye_follows_the_wipe() {
    let mut r = Run::start("eof");
    r.to_first_dialog();
    assert!(!r.left().is_empty(), "the session's directory is there while it runs");
    r.stdin.take();
    let b = loop {
        let m = r.next().expect("a bye");
        if m.get_str("type") == Some("bye") {
            break m;
        }
    };
    // Read before the process is reaped: its files are gone already.
    assert_eq!(r.left(), Vec::<String>::new(), "the session's files are wiped before the bye");
    assert_eq!((b.get_str("why"), b.get_u64("code")), (Some("quit"), Some(129)));
    assert!(r.next().is_none(), "nothing after the bye: {:?}", r.seen);
    assert_eq!(r.wait(), 129);
}

#[test]
fn sigterm_to_its_pid_is_bye_signal_and_143() {
    let mut r = Run::start("term");
    r.to_first_dialog();
    let pid = r.child.id().to_string();
    let st = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(st.success());
    let b = loop {
        let m = r.next().expect("a bye");
        if m.get_str("type") == Some("bye") {
            break m;
        }
    };
    assert_eq!((b.get_str("why"), b.get_u64("code")), (Some("signal"), Some(143)));
    assert_eq!(r.left(), Vec::<String>::new());
    assert_eq!(r.wait(), 143);
}

#[test]
fn a_quit_ends_it_with_0() {
    let mut r = Run::start("quit");
    let d = r.to_first_dialog();
    r.send(&format!(r#"{{"id":{},"answer":"quit"}}"#, d.get_u64("id").unwrap()));
    let b = loop {
        let m = r.next().expect("a bye");
        if m.get_str("type") == Some("bye") {
            break m;
        }
    };
    assert_eq!((b.get_str("why"), b.get_u64("code")), (Some("quit"), Some(0)));
    assert_eq!(r.wait(), 0);
    let e = r.stderr();
    assert!(!e.contains("panicked"), "{e}");
}
