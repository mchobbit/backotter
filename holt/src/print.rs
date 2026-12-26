//! `print!`, `println!`, `eprint!` and `eprintln!` for this crate and its
//! programs: std's panic when what they write to is a pipe nobody reads any
//! more or a file on a full disk, which would cost a finished restore its
//! exit status.  These have std's names, so that no use in the crate is
//! std's (lib.rs declares this module first); a program `use`s them.  The
//! crate's own tests keep std's, whose output the test runner catches.

use std::fmt::Arguments;
use std::io::Write as _;
use std::sync::OnceLock;

/// Standard output's first failed write.
static LOST: OnceLock<std::io::Error> = OnceLock::new();

#[doc(hidden)]
pub fn to_stdout(text: Arguments<'_>) {
    if let Err(e) = std::io::stdout().lock().write_fmt(text) {
        keep(e);
    }
}

/// E, a write to standard output that failed: `lost` tells it.
pub fn keep(e: std::io::Error) {
    let _ = LOST.set(e);
}

#[doc(hidden)]
pub fn to_stderr(text: Arguments<'_>) {
    // There is nowhere left to say that it failed.
    let _ = std::io::stderr().lock().write_fmt(text);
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

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! println {
    () => { $crate::print::to_stdout(::std::format_args!("\n")) };
    ($($a:tt)*) => {
        $crate::print::to_stdout(::std::format_args!("{}\n", ::std::format_args!($($a)*)))
    };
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
    () => { $crate::print::to_stderr(::std::format_args!("\n")) };
    ($($a:tt)*) => {
        $crate::print::to_stderr(::std::format_args!("{}\n", ::std::format_args!($($a)*)))
    };
}
