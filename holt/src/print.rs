//! `print!`, `println!`, `eprint!` and `eprintln!` for this crate and its
//! programs: std's panic when what they write to is a pipe nobody reads any
//! more or a file on a full disk, which would cost a finished restore its
//! exit status.  These go on, and `lost` tells at the end why standard
//! output didn't take everything.  They have std's names, so that no use in
//! the crate is std's (lib.rs declares this module first); a program `use`s
//! them.  The crate's own tests keep std's, whose output the test runner
//! catches.

use std::fmt::Arguments;
use std::io::Write as _;
use std::sync::OnceLock;

/// Standard output's first failed write.
static LOST: OnceLock<std::io::Error> = OnceLock::new();

/// What `print!` and `println!` call.
#[doc(hidden)]
pub fn to_stdout(text: Arguments<'_>) {
    if let Err(e) = std::io::stdout().lock().write_fmt(text) {
        keep(e);
    }
}

/// What `eprint!` and `eprintln!` call.
#[doc(hidden)]
pub fn to_stderr(text: Arguments<'_>) {
    // There is nowhere left to say that it failed.
    let _ = std::io::stderr().lock().write_fmt(text);
}

/// E, a write to standard output that failed: `lost` tells the first one.
pub fn keep(e: std::io::Error) {
    let _ = LOST.set(e);
}

/// Why standard output didn't take everything written to it (`print!`,
/// `println!`, a JSON document, a dump), if it didn't: for a program's end,
/// as it writes out what is still buffered.
pub fn lost() -> Option<&'static std::io::Error> {
    if let Err(e) = std::io::stdout().lock().flush() {
        keep(e);
    }
    LOST.get()
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! print {
    ($($a:tt)*) => { $crate::print::to_stdout(::std::format_args!($($a)*)) };
}

// Here and in eprintln!, the newline goes with the text, under the same lock:
// no other thread's output comes between them.
#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($a:tt)*) => { $crate::print!("{}\n", ::std::format_args!($($a)*)) };
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! eprint {
    ($($a:tt)*) => { $crate::print::to_stderr(::std::format_args!($($a)*)) };
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! eprintln {
    () => { $crate::eprint!("\n") };
    ($($a:tt)*) => { $crate::eprint!("{}\n", ::std::format_args!($($a)*)) };
}

#[cfg(test)]
mod tests {
    //! The functions alone: a test build has no macros of ours.  Those, and
    //! the exit status, are in tests/cli.rs (`output_that_cant_be_written`).

    use super::*;
    use std::io::{BufRead as _, BufReader, Error, ErrorKind, Read as _};
    use std::process::{Command, Stdio};

    /// Runs WRITES in a program of its own, where nothing is lost yet and
    /// nobody reads standard output any more; standard error is STDERR.  It
    /// is TEST, which calls this, again, and so is a second one between them
    /// that reads until then: a pipe of this one's could be held open for a
    /// moment by whatever another test starts.
    fn unread(test: &str, stderr: Stdio, writes: fn()) {
        // autorewritten
        const ROLE: &str = "BKO_PRINT_UNREAD";
        const FIRST: &str = "standard output still works";
        const SENT: &str = "and that was to_stdout";
        let again = |role: &str| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--exact", &format!("print::tests::{test}")])
                .arg("--nocapture")
                .env(ROLE, role);
            c
        };
        let role = std::env::var(ROLE).unwrap_or_default();
        if role == "writer" {
            to_stdout(format_args!("\n{FIRST}\n"));
            assert!(lost().is_none());
            // std's own: it comes, and nobody waits for ever, if ours is broken.
            println!("\n{SENT}");
            // It ends once the reader of standard output has gone.
            std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
            writes();
            std::process::exit(0);
        }
        if role == "reader" {
            let mut writer = again("writer")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(stderr)
                .spawn()
                .unwrap();
            let stdout = BufReader::new(writer.stdout.take().unwrap());
            let lines = stdout.lines().map(|l| l.unwrap());
            let sent: Vec<String> = lines.take_while(|l| l != SENT).collect();
            drop(writer.stdin.take());
            assert!(writer.wait().unwrap().success());
            assert!(sent.iter().any(|l| l == FIRST), "{sent:?}");
            return;
        }
        let o = again("reader").output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout);
        let why = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success() && said.contains(" 1 passed"), "{why}");
    }

    #[test]
    fn a_failed_write_is_kept() {
        unread("a_failed_write_is_kept", Stdio::inherit(), || {
            // With its newline std drops it: a later flush has no error.
            to_stdout(format_args!("a line\n"));
            assert_eq!(lost().unwrap().kind(), ErrorKind::BrokenPipe);
        });
    }

    #[test]
    fn what_is_still_buffered_can_be_lost_too() {
        unread(
            "what_is_still_buffered_can_be_lost_too",
            Stdio::inherit(),
            || {
                to_stdout(format_args!("no newline"));
                assert_eq!(lost().unwrap().kind(), ErrorKind::BrokenPipe);
            },
        );
    }

    #[test]
    fn the_first_error_is_the_one_told() {
        unread("the_first_error_is_the_one_told", Stdio::inherit(), || {
            keep(Error::other("the first"));
            keep(Error::other("the second"));
            to_stdout(format_args!("a line\n"));
            assert_eq!(lost().unwrap().to_string(), "the first");
        });
    }

    #[test]
    fn a_lost_stderr_is_no_panic_and_no_lost_output() {
        // autorewritten
        let (_, dead) = std::io::pipe().unwrap();
        unread(
            "a_lost_stderr_is_no_panic_and_no_lost_output",
            dead.into(),
            || {
                to_stderr(format_args!("no newline"));
                assert!(lost().is_none());
            },
        );
    }
}
