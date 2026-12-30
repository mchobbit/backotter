//! bko-recovery-words, the program to try recovery keys with: what it takes,
//! what it writes on which stream, its exit status
//! (src/recovery.rs has the module's own tests).

use bko_holt::recovery;
use std::ffi::{CStr, OsStr};
use std::fmt::Debug;
use std::fs::File;
use std::io::{Error, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_bko-recovery-words");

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

/// One of BIP39's test vectors, and what `check` says to it.
const KEY: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";
const OK: &str =
    "OK: legal winner thank year wave sausage worth useful legal winner thank yellow\n";
const NO_WORDS: &str = "bko-recovery-words: no words: a recovery key has 12\n";
const TOO_MANY: &str = "bko-recovery-words: 13 words: a recovery key has 12\n";
const UNREADABLE: &str = "bko-recovery-words: couldn't read the words from standard input\n";

/// The program with ARGS, its output and errors caught.
fn program<A: AsRef<OsStr>>(args: &[A]) -> Command {
    let mut c = Command::new(PROGRAM);
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// What CHILD wrote, and its exit status.  It's killed, and so has none, if
/// it doesn't end in a time that is long even for a loaded host.
fn end(mut child: Child) -> Output {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(20) {
            child.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    child.wait_with_output().unwrap()
}

/// The program with ARGS and INPUT, all of it, in a pipe.
fn run<A: AsRef<OsStr>>(args: &[A], input: &[u8]) -> Output {
    let mut child = program(args).stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    std::thread::scope(|s| {
        // Beside `end`, whose time limit holds for a child that doesn't read
        // either.  It may end without reading it all: no failure.
        s.spawn(move || pipe.write_all(input));
        end(child)
    })
}

/// CASE's output O is this exit status, standard output and standard error,
/// whole.
#[track_caller]
fn assert_ended(case: impl Debug, o: &Output, status: i32, out: &str, err: &str) {
    let text = String::from_utf8_lossy;
    assert_eq!(
        (o.status.code(), &*text(&o.stdout), &*text(&o.stderr)),
        (Some(status), out, err),
        "{case:?}"
    );
}

#[test]
fn new_prints_a_key_and_its_numbered_words() {
    // autorewritten
    let keys = [(); 2].map(|()| {
        let o = run(&["new"], b"");
        let shown = String::from_utf8_lossy(&o.stdout);
        let first = shown.lines().next().unwrap_or_default();
        let key = first.strip_prefix("Recovery key: ");
        let key = key.unwrap_or_else(|| panic!("{o:?}"));
        assert_eq!(recovery::password(&recovery::check(key).unwrap()), key);
        let cells: Vec<String> = (1..)
            .zip(key.split(' '))
            .map(|(n, word)| format!("{n:4} {word:10}"))
            .collect();
        let rows: Vec<String> = cells.chunks(4).map(<[_]>::concat).collect();
        let [a, b, c] = [0, 1, 2].map(|i| rows[i].trim_end());
        let whole = format!(
            "Recovery key: {key}\n\n{a}\n{b}\n{c}\n
Write them down in this order.  Typed back, the first 4 letters of each
word are enough.  Keep them as safe as the passphrase: they open the
repository without it.\n"
        );
        assert_ended("new", &o, 0, &whole, "");
        // It checks out, typed back.
        let o = run(&["check"], key.as_bytes());
        assert_ended(key, &o, 0, &format!("OK: {key}\n"), "");
        key.to_string()
    });
    assert_ne!(keys[0], keys[1]);
}

#[test]
fn help_and_version() {
    // autorewritten
    for args in [
        &["-h"][..],
        &["--help"],
        &["new", "-h"],
        &["new", "--help", "now"],
        &["check", "-h", "legal"],
        &["check", "--help"],
    ] {
        assert_ended(args, &run(args, b""), 0, USAGE, "");
    }
    let version = concat!(
        "bko-recovery-words (bko-holt ",
        env!("CARGO_PKG_VERSION"),
        ")\n"
    );
    for flag in ["-V", "--version"] {
        assert_ended(flag, &run(&[flag], b""), 0, version, "");
    }
}

/// Bad arguments may be the words: they aren't said back.
#[test]
fn bad_arguments() {
    // autorewritten
    let unknown = "unknown arguments: say new or check";
    let no_arguments = "new takes no arguments";
    for (args, why) in [
        (&[][..], "say new or check"),
        (&[&b""[..]], unknown),
        (&[b" new"], unknown),
        (&[b"new", b"now"], no_arguments),
        (&[b"new", b"now", b"-h"], no_arguments),
        (&[b"abandon", b"ability"], unknown),
        (&[b"-h", b"new"], unknown),
        (&[b"--version", b"check"], unknown),
        (&[b"check", b"legal\xfc"], "an argument isn't UTF-8 text"),
    ] {
        let args: Vec<&OsStr> = args.iter().map(|a| OsStr::from_bytes(a)).collect();
        let err = format!("bko-recovery-words: {why}\n\n{USAGE}");
        assert_ended(&args, &run(&args, KEY.as_bytes()), 2, "", &err);
    }
}

/// Words among the arguments: standard input isn't read.
#[test]
fn check_words_given_as_arguments() {
    // autorewritten
    for words in [
        &["lega winn than year wave saus wort usef lega winn than yell"][..],
        &[
            "LEGAL Winner",
            "thank,year wave",
            "sausage worth useful legal",
            "winner thank yellow",
        ],
    ] {
        let o = run(&[&["check"], words].concat(), b"legal");
        assert_ended(words, &o, 0, OK, "");
    }
    for (words, err) in [
        (&[""][..], NO_WORDS),
        (
            &["winner legal thank year wave sausage worth useful legal winner thank yellow"],
            "bko-recovery-words: the 12 words are all on the list, but they don't belong together (their checksum is wrong): one of the words is wrong or the order is swapped\n",
        ),
        // A line for each problem, the words shown as they were typed; and a
        // help flag after a word is a word.
        (
            &["Thnak", "-h", "thank year"],
            "bko-recovery-words: word 1, \"Thnak\", isn't one of the recovery key's words (did you mean thank?)\nbko-recovery-words: word 2, \"-h\", isn't one of the recovery key's words\nbko-recovery-words: and there are 4 words: a recovery key has 12\n",
        ),
    ] {
        let o = run(&[&["check"], words].concat(), KEY.as_bytes());
        assert_ended(words, &o, 1, "", err);
    }
}

#[test]
fn check_words_from_standard_input() {
    // autorewritten
    const LIMIT: usize = 64 * 1024;
    // The last word read ends just at the limit: a byte less makes it too
    // short, a byte more another word.
    let short = KEY.strip_suffix("ow").unwrap();
    let full = " ".repeat(LIMIT - short.len()) + short + "x";
    // A letter cut by the limit.
    let cut = " ".repeat(LIMIT - 1) + "é";
    // An empty line ends nothing here, and nor do 12 words.
    let numbered = "1. lega 2. winn 3. than 4. year\n\n5. wave 6. saus 7. wort 8. usef\n9. lega 10. winn 11. than 12. yell\n";
    let more = format!("{KEY}\nlegal\n");
    for (input, status, out, err) in [
        (KEY.as_bytes(), 0, OK, ""),
        (numbered.as_bytes(), 0, OK, ""),
        (full.as_bytes(), 0, OK, ""),
        (cut.as_bytes(), 1, "", UNREADABLE),
        (b"legal winner\xff", 1, "", UNREADABLE),
        (b"", 1, "", NO_WORDS),
        (more.as_bytes(), 1, "", TOO_MANY),
    ] {
        let case = String::from_utf8_lossy(input.trim_ascii_start());
        assert_ended(case, &run(&["check"], input), status, out, err);
    }
    // A read that fails.
    let folder = File::open("/").unwrap();
    let child = program(&["check"]).stdin(folder).spawn().unwrap();
    assert_ended("a folder", &end(child), 1, "", UNREADABLE);
}

/// A key nobody got to read isn't a new key; and errors nobody reads change
/// no exit status.
#[test]
fn output_that_cant_be_written() {
    // autorewritten
    // Shut down, not only its other end closed: a child that another test
    // starts may hold that one open for a moment.  But shut down first: macOS
    // and FreeBSD refuse to once the other end is closed.
    let broken = || {
        let (ours, _theirs) = UnixStream::pair().unwrap();
        ours.shutdown(Shutdown::Both).unwrap();
        ours
    };
    let stdio = || Stdio::from(OwnedFd::from(broken()));
    let why = broken().write_all(b"x").unwrap_err();
    let lost = format!("bko-recovery-words: standard output: {why}\n");
    for args in [&["new"][..], &["-h"], &["-V"], &["check", KEY]] {
        let mut c = program(args);
        let child = c.stdout(stdio()).spawn().unwrap();
        assert_ended(args, &end(child), 1, "", &lost);
        let child = c.stdout(stdio()).stderr(stdio()).spawn().unwrap();
        assert_ended((args, "no errors"), &end(child), 1, "", "");
    }
    for (args, status) in [(&["check", "legal"][..], 1), (&["now"], 2)] {
        let child = program(args).stderr(stdio()).spawn().unwrap();
        assert_ended(args, &end(child), status, "", "");
    }
}

/// With no file to be opened, there is no random source.  (Standard input,
/// closed, is the loader's one free descriptor; the program then fills it
/// with /dev/null.)
#[cfg(target_os = "linux")]
#[test]
fn new_without_a_random_source() {
    let mut c = Command::new("sh");
    c.args(["-c", "exec <&-; ulimit -n 3; exec \"$0\" new", PROGRAM]);
    let child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let why = Error::from_raw_os_error(24); // EMFILE
    let err =
        format!("bko-recovery-words: can't open /dev/random, the system's random source: {why}\n");
    assert_ended("new", &end(child.unwrap()), 1, "", &err);
}

/// On a terminal: lines until there are 12 words, an empty one, or the end
/// of the input (^D, \x04; after letters it only sends them).
#[cfg(target_os = "linux")]
#[test]
fn check_words_typed_on_a_terminal() {
    // autorewritten
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    unsafe extern "C" {
        safe fn grantpt(fd: i32) -> i32;
        safe fn unlockpt(fd: i32) -> i32;
        fn ptsname_r(fd: i32, name: *mut u8, size: usize) -> i32;
    }
    // O_NOCTTY: the terminal doesn't become the tests' own.
    let open = |path: &OsStr| {
        let mut options = File::options();
        options.read(true).write(true).custom_flags(0o400);
        options.open(path).unwrap()
    };
    let four = b"1. lega 2. winn 3. than 4. year\n";
    let seven = b"wave saus wort usef lega winn than ";
    let last = b"yell\n";
    let four_words = "bko-recovery-words: 4 words: a recovery key has 12\n";
    let unreadable = "bko-recovery-words: couldn't read the words\n";
    for (typed, status, out, err) in [
        (&[&b"\x04"[..]][..], 1, "", NO_WORDS),
        // Neither a number alone nor 11 words end them; what's typed after
        // the 12th isn't read.
        (&[four, b"5.\n", seven, b"\n", last, b"legal\n"], 0, OK, ""),
        (&[four, seven, b"yell act\n", last], 1, "", TOO_MANY),
        (&[four, b" \t\n", seven, last], 1, "", four_words),
        (&[four, b"\x04", seven, last], 1, "", four_words),
        // A word sent in two goes is one word.
        (&[b"lega winn than ye\x04\x04ar ", seven, last], 0, OK, ""),
        (&[four, b"saus\xff\n", seven, last], 1, "", unreadable),
    ] {
        let typed = typed.concat();
        let mut keyboard = open(OsStr::new("/dev/ptmx"));
        let fd = keyboard.as_raw_fd();
        assert_eq!((grantpt(fd), unlockpt(fd)), (0, 0));
        let mut name = [0u8; 64];
        // SAFETY: `name` is valid for writes of the length given.
        assert_eq!(unsafe { ptsname_r(fd, name.as_mut_ptr(), name.len()) }, 0);
        let name = CStr::from_bytes_until_nul(&name).unwrap();
        let terminal = open(OsStr::from_bytes(name.to_bytes()));
        // All typed ahead: nothing here waits for the program's prompt.
        keyboard.write_all(&typed).unwrap();
        let child = program(&["check"]).stdin(terminal).spawn().unwrap();
        let err = format!("Recovery key (12 words, on one line or more): {err}");
        let case = String::from_utf8_lossy(&typed);
        assert_ended(case, &end(child), status, out, &err);
    }
}
