//! bko-rescue as a process: what each mode prints, on which stream, and its
//! exit status.  How the options are read is main.rs's own tests'; the
//! dialogs over `--ui=pipe` are pipe_binary.rs's.
//!
//! No run here gets into a restore, whatever main.rs may do wrong, and so
//! these are harmless as root on a machine with real drives too.  The
//! restore, `--save-pending` and `--ui=pipe` make their session's directory
//! before they look at a drive or start a program, and end where they can't.
//! Every run here is told to make it at `NO_DIR` (on Haiku nothing is
//! mounted for a directory that is named).  Standard input is no terminal
//! and empty, but for the pipe's one hello, so `--check-tty` has no settings
//! to change and `--demo` ends on its first page; `--demo` runs only a
//! bko-holt that `--holt` names, and here it gets none.
//!
//! So these can't be told apart here: the restore and `--save-pending`,
//! which then end in the same words; what the restore gets of its options,
//! but for `--dry-run` in the pipe's hello; and what a terminal alone would
//! show (the screens, the spike's cards, the wait for the output's drain).

use std::ffi::OsStr;
use std::io::Write as _;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

use bko_rescue::app::strings::SESSION_FAILED;
use bko_rescue::json::{self, Value};
use bko_rescue::term::ffi;

/// BKO_RESCUE_RUN_DIR: under a file, the program's own, so nobody can make
/// it, not even root.
const NO_DIR: &str = concat!(env!("CARGO_BIN_EXE_bko-rescue"), "/run");

/// bko-rescue with `args`, to be started: with nothing on its standard
/// input, and none of the caller's own settings for the console.
fn bko_rescue(args: &[&str]) -> Command {
    // Another path would be ignored, and the real directory used.
    assert!(NO_DIR.starts_with('/'), "{NO_DIR}");
    let mut c = Command::new(env!("CARGO_BIN_EXE_bko-rescue"));
    c.args(args).stdin(Stdio::null()).env("BKO_RESCUE_RUN_DIR", NO_DIR);
    for name in ["TERM", "LC_ALL", "LC_CTYPE", "LANG", "BKO_RESCUE_LINES", "BKO_RESCUE_COLOUR"] {
        c.env_remove(name);
    }
    c
}

/// How a run ended: its exit status, standard output and standard error.
type Ended = (Option<i32>, String, String);

/// `c`, started and waited for.
fn ended(mut c: Command) -> Ended {
    let o = c.output().unwrap();
    (o.status.code(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
}

fn run(args: &[&str]) -> Ended {
    ended(bko_rescue(args))
}

/// A run that ended well with `out` on standard output, and no more.
fn fine(out: &str) -> Ended {
    (Some(0), out.to_string(), String::new())
}

#[test]
fn the_help_is_asked_for_on_stdout() {
    let (code, help, err) = run(&["--help"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(help.starts_with("usage: bko-rescue [--plain]"), "{help}");
    assert!(help.ends_with("bko-rescue-gui (docs/design/ui.md)\n"), "{help}");
    assert_eq!(run(&["-h"]), fine(&help));
}

#[test]
fn a_wrong_command_line_is_status_2_and_the_help_on_stderr() {
    let help = run(&["--help"]).1;
    for (args, why) in [
        (&["--bogus"][..], "unknown option --bogus"),
        (&["--plain", "--lines"], "--lines needs utf8, dec or ascii"),
        (&["--version", "--help"], "give one of --abi, --check-tty, --profile, --spike, --demo"),
        // What it quotes can do nothing to the terminal.
        (&["--\u{1b}[31m\n\u{fc}"], "unknown option --?[31m??"),
    ] {
        assert_eq!(run(args), (Some(2), String::new(), format!("bko-rescue: {why}\n{help}\n")), "{args:?}");
    }
    // One that isn't text is told before what the others say.
    let mut c = bko_rescue(&["--bogus"]);
    c.arg(OsStr::from_bytes(b"/B\xfcro"));
    assert_eq!(ended(c), (Some(2), String::new(), format!("bko-rescue: /B?ro: not UTF-8 text\n{help}\n")));
}

#[test]
fn the_version() {
    assert_eq!(run(&["--version"]), fine(concat!("bko-rescue ", env!("CARGO_PKG_VERSION"), "\n")));
}

#[test]
fn the_abi_a_line_each() {
    let lines: String = ffi::abi_lines().iter().map(|l| format!("{l}\n")).collect();
    assert_eq!(run(&["--abi"]), fine(&lines));
}

#[test]
fn check_tty_fails_without_a_terminal() {
    let out = "check-tty: FAIL: standard input is not a terminal\n";
    assert_eq!(run(&["--check-tty"]), (Some(1), out.to_string(), String::new()));
}

#[test]
fn the_profile_with_the_options_and_the_environment() {
    let profile = |args: &[&str], env: &[(&str, &str)]| {
        let mut c = bko_rescue(args);
        c.arg("--profile").envs(env.iter().copied());
        let (code, out, err) = ended(c);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{args:?}");
        assert!(out.starts_with(&format!("os {}\n", ffi::OS)) && out.ends_with('\n'), "{out}");
        out.lines().map(String::from).collect::<Vec<_>>()
    };
    let has = |lines: &[String], want: &str| assert!(lines.iter().any(|l| l == want), "no {want:?} in {lines:#?}");

    let bare = profile(&[], &[]);
    has(&bare, "mode plain (standard input is not a terminal)");
    has(&bare, "size 80x24 (0x0 or unknown, taken as 80x24)");
    has(&bare, "term (none)");
    has(&bare, "locale (none)");

    // An option beats the launcher's variable, which is then not even read.
    let options = profile(&["--plain", "--lines=dec", "--colour=on"], &[("BKO_RESCUE_LINES", "fancy")]);
    has(&options, "mode plain (--plain)");
    has(&options, "lines dec (--lines)");
    has(&options, "colour on (--colour)");
    assert!(!options.iter().any(|l| l.starts_with("ignored ")), "{options:#?}");

    let launcher = profile(&[], &[("BKO_RESCUE_COLOUR", "on"), ("BKO_RESCUE_LINES", "fancy")]);
    has(&launcher, "colour on (BKO_RESCUE_COLOUR)");
    assert_eq!(launcher.last().unwrap(), "ignored BKO_RESCUE_LINES=fancy (not understood)");
    // The help names them.
    let help = run(&["--help"]).1;
    assert!(help.contains("(else BKO_RESCUE_LINES,") && help.contains("(else BKO_RESCUE_COLOUR,"), "{help}");
}

#[test]
fn the_spike_needs_a_terminal() {
    for (args, why) in [
        (&["--spike"][..], "standard input is not a terminal"),
        (&["--spike", "panic"], "standard input is not a terminal"),
        (&["--spike=linger", "--plain"], "--plain"),
    ] {
        let err = format!("bko-rescue --spike needs a full-screen terminal, and this is plain mode: {why}\n");
        assert_eq!(run(args), (Some(2), String::new(), err), "{args:?}");
    }
}

#[test]
fn the_demo_quits_at_its_first_page_when_the_input_ends() {
    let (code, out, err) = run(&["--demo"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(out.starts_with("BackOtter rescue (plain mode)\nWhich machine is this?\n"), "{out}");
    assert_eq!(out.matches("Choose ").count(), 1, "{out}");
}

/// The one line a run ends with that can't make its session's directory;
/// the system's own words for why end it.
fn is_no_session(err: &str) -> bool {
    err.starts_with(&format!("bko-rescue: {SESSION_FAILED}: {NO_DIR}: ")) && err.ends_with('\n') && err.lines().count() == 1
}

#[test]
fn no_directory_for_the_session_is_status_1() {
    for args in [&[][..], &["--ui=tui", "--plain", "--dry-run", "--holt=/h"], &["--save-pending"]] {
        let (code, out, err) = run(args);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{args:?}: {err}");
        assert!(is_no_session(&err), "{args:?}: {err}");
    }
}

#[test]
fn the_pipe_says_hello_then_that_it_has_no_directory() {
    let hello = "{\"bko_rescue_ui\":1,\"type\":\"hello\",\"program\":\"bko-rescue-gui\",\"version\":\"0.1.0\"}\n";
    for (args, dry_run) in [(&["--ui=pipe"][..], false), (&["--ui", "pipe", "--dry-run"], true)] {
        // The GUI's hello is there before the program starts: on a slow
        // machine too it can't come after the 10 s that it is given.
        let (mut gui, stdin) = UnixStream::pair().unwrap();
        gui.write_all(hello.as_bytes()).unwrap();
        let mut c = bko_rescue(args);
        c.stdin(OwnedFd::from(stdin));
        let (code, out, err) = ended(c);
        if !cfg!(any(target_os = "linux", target_os = "macos", target_os = "freebsd")) {
            assert_eq!((code, out.as_str()), (Some(2), ""), "{args:?}: {err}");
            assert!(err.starts_with("bko-rescue: --ui=pipe: Linux only for now\nusage: "), "{err}");
            continue;
        }
        assert_eq!(code, Some(1), "{args:?}: {err}");
        assert!(is_no_session(&err), "{args:?}: {err}");
        let said: Vec<Value> = out.lines().map(|l| json::parse(l).unwrap()).collect();
        let [first, last] = &said[..] else { panic!("{args:?}: not two messages: {out}") };
        assert_eq!((first.get_str("type"), first.get_bool("dry_run")), (Some("hello"), Some(dry_run)), "{out}");
        assert_eq!(
            (last.get_str("type"), last.get_str("why"), last.get_u64("code")),
            (Some("bye"), Some("done"), Some(1)),
            "{out}"
        );
    }
}

#[test]
fn a_gone_reader_is_no_panic() {
    /// A stream whose other end is closed.
    fn gone() -> OwnedFd {
        UnixStream::pair().unwrap().0.into()
    }
    for (args, code) in [
        (&["--help"][..], 0),
        (&["--abi"], 0),
        (&["--profile"], 0),
        (&["--check-tty"], 1),
        (&["--spike"], 2),
        // Its page can't be shown.
        (&["--demo"], 1),
        (&["--save-pending"], 1),
        (&[], 1),
    ] {
        let status = bko_rescue(args).stdout(gone()).stderr(gone()).status().unwrap();
        assert_eq!(status.code(), Some(code), "{args:?}");
    }
}
