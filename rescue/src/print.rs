//! `print!`, `println!` and `eprintln!` for this crate and its program:
//! std's panic when the terminal has gone or the disk they write to is
//! full, which would skip what a run does at its end.  These ignore that:
//! there is nowhere left to say it.  They have std's names, so that no use
//! in the crate is std's (lib.rs declares this module first); main.rs
//! `use`s them.  The crate's own tests keep std's, whose output the test
//! runner catches.

use std::fmt::Arguments;
use std::io::Write as _;

#[doc(hidden)]
pub fn to_stdout(text: Arguments<'_>) {
    let _ = std::io::stdout().lock().write_fmt(text);
}

#[doc(hidden)]
pub fn to_stderr(text: Arguments<'_>) {
    let _ = std::io::stderr().lock().write_fmt(text);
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
    ($($a:tt)*) => { $crate::print::to_stdout(::std::format_args!("{}\n", ::std::format_args!($($a)*))) };
}

#[cfg(not(test))]
#[doc(hidden)]
#[macro_export]
macro_rules! eprintln {
    ($($a:tt)*) => { $crate::print::to_stderr(::std::format_args!("{}\n", ::std::format_args!($($a)*))) };
}
