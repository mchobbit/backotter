//! `print!`, `println!` and `eprintln!` for this crate and its program.
//! std's panic when the terminal has gone or the disk they write to is
//! full, and a panic would skip what a run does at its end.  These drop
//! what can't be written: there is nowhere left to say it.
//!
//! They have std's names, so that no use in the crate is std's by mistake:
//! lib.rs declares this module first, and main.rs `use`s them.  The crate's
//! own tests keep std's, whose output the test runner catches.
//!
//! One difference: an empty line is `println!("")`, not `println!()`.
//! Tested in tests/command_line.rs, by the program itself.

use std::fmt::Arguments;
use std::io::{self, Write as _};

/// What `print!` and `println!` call, from any crate that uses them.
#[doc(hidden)]
pub fn to_stdout(text: Arguments<'_>) {
    let _ = io::stdout().lock().write_fmt(text);
}

/// What `eprintln!` calls.
#[doc(hidden)]
pub fn to_stderr(text: Arguments<'_>) {
    let _ = io::stderr().lock().write_fmt(text);
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! print {
    ($($a:tt)*) => { $crate::print::to_stdout(::std::format_args!($($a)*)) };
}

// The newline goes in the same call as the text, under the same lock, so no
// other thread's output comes between them.
#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! println {
    ($($a:tt)*) => { $crate::print::to_stdout(::std::format_args!("{}\n", ::std::format_args!($($a)*))) };
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! eprintln {
    ($($a:tt)*) => { $crate::print::to_stderr(::std::format_args!("{}\n", ::std::format_args!($($a)*))) };
}
