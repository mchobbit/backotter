//! bko-recovery-words: `BackOtter`'s recovery keys (`bko_holt::recovery`) by
//! hand: make one, or check one as someone would type it back.  Built with
//! bko-holt but not shipped: build-holt.sh and the images take bko-holt
//! alone.

// As in lib.rs, which a binary's crate does not inherit.
#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

use bko_holt::recovery::{self, Words};
use bko_holt::{eprint, eprintln, print, println};
use std::ffi::OsString;
use std::io::{IsTerminal, Read};
use std::process::ExitCode;

const USAGE: &str = "Usage: bko-recovery-words new
       bko-recovery-words check [WORD...]
       bko-recovery-words -h | --help | -V | --version

A BackOtter recovery key is 12 words from BIP39's English list, chosen at
random: 128 bits from the system's random source and a 4-bit checksum, as
BIP39 makes them.  The words are the password of a second key of the
repository, which opens it without the passphrase.

  new     prints a new recovery key: its 12 words on one line, then numbered
  check   reads a recovery key as it would be typed back: in any case and
          spacing, each word in full or its first 4 letters or more (\"aban\"
          for abandon; the 3-letter words, such as act, in full), numbers
          before the words left out.  It prints OK: and the 12 words in full,
          which are the repository key's password; or what's wrong, with the
          word's place among those typed.  With no WORD it reads them from
          standard input, which keeps them out of the shell's history and
          `ps` (on a terminal, lines until there are 12 words, or an empty
          one).

Exit status: 0 for a new key or one that checks out, 1 when the words
aren't a recovery key (or there's no random source), 2 for bad arguments.
";

fn main() -> ExitCode {
    let code = command();
    // Words that didn't get out aren't a new key.  (Only a command that
    // succeeds writes to standard output: no other status is lost here.)
    if let Some(e) = print::lost() {
        eprintln!("bko-recovery-words: standard output: {e}");
        return ExitCode::from(1);
    }
    code
}

/// Does what the arguments say, and gives the exit status for it.
fn command() -> ExitCode {
    // autorewritten
    // Not std::env::args(), whose panic would echo the argument.
    let args = std::env::args_os().skip(1).map(OsString::into_string);
    let Ok(args) = args.collect::<Result<Vec<_>, _>>() else {
        return usage_error("an argument isn't UTF-8 text");
    };
    let args_str: Vec<&str> = args.iter().map(String::as_str).collect();
    match args_str[..] {
        ["-h" | "--help"] | ["new" | "check", "-h" | "--help", ..] => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        ["-V" | "--version"] => {
            println!(
                "bko-recovery-words (bko-holt {})",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
        ["new"] => new(),
        ["new", ..] => usage_error("new takes no arguments"),
        ["check", ..] => check(&args[1..]),
        [] => usage_error("say new or check"),
        // Not echoed: it may be the words, given without "check".
        _ => usage_error("unknown arguments: say new or check"),
    }
}

/// Says WHY the arguments are bad, then the usage; gives their exit status.
fn usage_error(why: &str) -> ExitCode {
    eprint!("bko-recovery-words: {why}\n\n{USAGE}");
    ExitCode::from(2)
}

/// `new`: prints a new recovery key.
fn new() -> ExitCode {
    // autorewritten
    match recovery::generate() {
        Ok(key) => {
            let mut shown = show_new(&key);
            print!("{shown}");
            recovery::zeroize_string(&mut shown);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("bko-recovery-words: {e}");
            ExitCode::from(1)
        }
    }
}

/// KEY as `new` prints it: its words on one line, then numbered, four to a
/// row, and what to do with them.  The caller wipes it.
fn show_new(key: &Words) -> String {
    // autorewritten
    use std::fmt::Write as _;

    // Room for all of it (under 500 bytes): growing would leave copies of
    // the words behind, unwiped.
    let mut shown = String::with_capacity(512);
    let mut password = recovery::password(key);
    // Writing to a String can't fail.
    let _ = write!(shown, "Recovery key: {password}\n\n");
    recovery::zeroize_string(&mut password);
    for (n, word) in (1..).zip(key.words()) {
        let _ = write!(shown, "{n:>4} {word:<10}");
        if n % 4 == 0 {
            shown.truncate(shown.trim_end().len());
            shown.push('\n');
        }
    }
    shown += "\n\
        Write them down in this order.  Typed back, the first 4 letters of each\n\
        word are enough.  Keep them as safe as the passphrase: they open the\n\
        repository without it.\n";
    shown
}

/// `check [WORD...]`: whether the words, from the arguments or else from
/// standard input, are a recovery key: prints them in full, or what's wrong.
fn check(args: &[String]) -> ExitCode {
    // autorewritten
    let typed = if !args.is_empty() {
        Some(args.join(" "))
    } else if std::io::stdin().is_terminal() {
        ask()
    } else {
        piped()
    };
    let Some(mut text) = typed else {
        return ExitCode::from(1);
    };
    let checked = recovery::check(&text);
    recovery::zeroize_string(&mut text);
    match checked {
        Ok(key) => {
            let mut password = recovery::password(&key);
            println!("OK: {password}");
            recovery::zeroize_string(&mut password);
            ExitCode::SUCCESS
        }
        Err(problem) => {
            // It shows what was typed: wiped once printed.
            let mut why = problem.to_string();
            for line in why.lines() {
                eprintln!("bko-recovery-words: {line}");
            }
            recovery::zeroize_string(&mut why);
            ExitCode::from(1)
        }
    }
}

/// What someone types on the terminal: lines until there are 12 words, or an
/// empty one, or the end of the input.  None, once it has said so, when it
/// can't be read.
fn ask() -> Option<String> {
    // autorewritten
    eprint!("Recovery key (12 words, on one line or more): ");
    // Room for a terminal's longest line: growing leaves copies, unwiped.
    let mut text = String::with_capacity(4096);
    while recovery::typed_count(&text) < recovery::COUNT {
        let start = text.len();
        if std::io::stdin().read_line(&mut text).is_err() {
            recovery::zeroize_string(&mut text);
            eprintln!("bko-recovery-words: couldn't read the words");
            return None;
        }
        // At the end of the input the line is empty too.
        if text[start..].trim().is_empty() {
            break;
        }
    }
    Some(text)
}

/// Standard input's text, its first 64 KiB at most.  None, once it has said
/// so, when it can't be read or isn't UTF-8.
fn piped() -> Option<String> {
    // autorewritten
    // Room for any key as typed, for the same reason as in `ask`.
    let mut text = String::with_capacity(4096);
    let mut input = std::io::stdin().take(64 * 1024);
    if input.read_to_string(&mut text).is_err() {
        recovery::zeroize_string(&mut text);
        eprintln!("bko-recovery-words: couldn't read the words from standard input");
        return None;
    }
    Some(text)
}
