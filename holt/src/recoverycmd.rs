//! `bko-holt recovery-words OUT --json`: the recovery key screen's check
//! (holt-json.md, "bko-holt-recovery"; J21).  The words come on standard
//! input, a pipe from bko-rescue; recovery.rs's `check` reads them and
//! `password` makes the repository key's password from them, which goes to
//! OUT, a new 0600 file in a directory of our own, when they are a recovery
//! key.  The document says what's wrong by the words' positions, never the
//! words themselves nor the password.  It writes no disk, so the dry-run
//! lock (`BKO_HOLT_NO_COMMIT`) allows it.

use crate::json::{Obj, Value};
use crate::load::jsonout::{self, ErrorCode};
use crate::recovery::{self, Problem};
use std::io::{IsTerminal, Read, Write};
use std::os::fd::AsFd;

pub const USAGE: &str = "Usage: bko-holt recovery-words OUT --json

Checks a BackOtter recovery key, its 12 words typed on standard input (a
pipe, at most 1 KiB: any case and spacing, each word in full or its first
4 letters), and writes one JSON document (`bko-holt-recovery`,
docs/design/holt-json.md) on standard output: whether they are a recovery
key, how many words there were, and which aren't on the list, by their
place.  When they are, the repository key's password they stand for goes
to OUT, a new file (mode 0600) in a directory of bko-holt's own user that
no one else may enter.  For bko-rescue; neither the words nor the password
are ever in what it prints.

  --json          the document (the only form there is)
  -h, --help      show this help

Exit status: 0 when the words are a recovery key and OUT was written, 1
when they aren't (nothing written) or OUT couldn't be written, 2 for bad
arguments or an OUT that isn't a new file in a private directory.
";

/// The most standard input read: the words as typed.
pub const STDIN_MAX: usize = 1024;

/// The most suggestions a word gets in the document.
pub const SUGGEST_MAX: usize = 3;

/// Why the words weren't judged at all: the error document's code, and the
/// line on standard error, without the command's name.  The line never
/// quotes an argument that may be a word of the key.
type Refusal = (ErrorCode, String);

/// `bko-holt recovery-words ARGS`: the exit status.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    if jsonout::asks_for_help(args, &[]) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, &[]).is_some();
    answer(args, json).unwrap_or_else(|(code, why)| {
        let line = format!("bko-holt recovery-words: {why}");
        if json {
            jsonout::write_stdout(&jsonout::error_doc(2, code, &line));
        }
        eprintln!("{line}");
        2
    })
}

/// Judges the words on standard input, as ARGS ask, and writes the document:
/// the exit status.  JSON is whether --json is among ARGS.
fn answer(args: &[String], json: bool) -> Result<u8, Refusal> {
    // autorewritten
    let out = only_argument(args)?;
    if !json {
        // Without --json there is no document, so the usage goes with the line.
        eprint!(
            "bko-holt recovery-words: say --json: it writes its verdict as JSON, for bko-rescue\n\n{USAGE}"
        );
        return Ok(2);
    }
    let out = good_out(out)?;
    // No core dumps: this process holds the words and the password they
    // stand for (Secrets, item 10), whatever limit its parent set.
    crate::sys::no_core_dumps();
    let mut text = typed_words()?;
    let (doc, status) = verdict(&text, out);
    recovery::zeroize_string(&mut text);
    jsonout::write_stdout(&jsonout::line(&doc));
    Ok(status)
}

/// The one argument ARGS have beside --json: OUT, not looked at yet.
fn only_argument(args: &[String]) -> Result<&str, Refusal> {
    // autorewritten
    if let Some(why) = jsonout::schema_error(args, &[]) {
        return refused(ErrorCode::SchemaUnknown, why);
    }
    let others: Vec<&String> = args.iter().filter(|a| !jsonout::is_json_flag(a)).collect();
    match others[..] {
        [out] if !out.starts_with('-') => Ok(out),
        // Not echoed: a word given as an argument would be in what this prints.
        _ => refused(
            ErrorCode::BadArgs,
            "give the file to write, then --json; the words go on standard input",
        ),
    }
}

/// OUT's path, when it can be written.
fn good_out(out: &str) -> Result<&std::path::Path, Refusal> {
    // autorewritten
    // It is echoed only once it's absolute: a word typed in its place
    // (`recovery-words legal --json`) would be in what this prints.
    let path = std::path::Path::new(out);
    if !path.is_absolute() {
        return refused(
            ErrorCode::OutUnsafe,
            "OUT isn't an absolute path (the words go on standard input, never as an argument)",
        );
    }
    match out_unsafe(out) {
        Some(why) => refused(ErrorCode::OutUnsafe, format!("{out}: {why}")),
        None => Ok(path),
    }
}

/// The words as typed, from standard input: at most `STDIN_MAX` bytes.
/// They are a secret, which the caller wipes.
fn typed_words() -> Result<String, Refusal> {
    // autorewritten
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return refused(
            ErrorCode::BadArgs,
            "the words go on standard input, a pipe: it asks nothing",
        );
    }
    // Room for all of it at once: a buffer that grows would leave unwiped
    // copies of the words behind in the memory it freed.  Read through a
    // copy of descriptor 0, not Stdin, whose buffer would keep them.  The
    // one byte more tells too many from just enough.
    let mut raw = Vec::with_capacity(STDIN_MAX + 1);
    let read = stdin.as_fd().try_clone_to_owned().and_then(|fd| {
        let mut input = std::fs::File::from(fd).take(STDIN_MAX as u64 + 1);
        input.read_to_end(&mut raw)
    });
    let text = read.map(|len| {
        let fits = len <= STDIN_MAX;
        fits.then(|| lossy_text(&raw))
    });
    // Whatever came of it: a failed read may have left some of the words.
    recovery::zeroize_bytes(&mut raw);
    match text {
        Ok(Some(text)) => Ok(text),
        Ok(None) => refused(
            ErrorCode::BadArgs,
            format!("more than {STDIN_MAX} bytes on standard input"),
        ),
        Err(_) => refused(ErrorCode::BadArgs, "standard input can't be read"),
    }
}

/// RAW as `String::from_utf8_lossy` reads it, but in one buffer: that one's
/// grows when RAW isn't UTF-8, and leaves unwiped copies of the words behind.
fn lossy_text(raw: &[u8]) -> String {
    // What isn't UTF-8 becomes 3 bytes, for one byte or more.
    let mut text = String::with_capacity(3 * raw.len());
    for chunk in raw.utf8_chunks() {
        text.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            text.push(char::REPLACEMENT_CHARACTER);
        }
    }
    text
}

/// The refusal with CODE and WHY.
fn refused<T>(code: ErrorCode, why: impl Into<String>) -> Result<T, Refusal> {
    Err((code, why.into()))
}

/// Why OUT can't be written: not absolute, there already, or in a directory
/// that isn't a real one of our own with no group or other bits.  None when
/// it can.
pub fn out_unsafe(out: &str) -> Option<String> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let path = std::path::Path::new(out);
    if !path.is_absolute() {
        return Some("not an absolute path".into());
    }
    // Not `exists`: it follows links, and would miss one that leads nowhere.
    if std::fs::symlink_metadata(path).is_ok() {
        return Some("is there already: OUT must be a new file".into());
    }
    let Some(dir) = path.parent() else {
        return Some("has no directory".into());
    };
    let me = crate::sys::euid();
    let shown = dir.display();
    match std::fs::symlink_metadata(dir) {
        Err(e) => Some(format!("{shown}: {e}")),
        Ok(d) if !d.is_dir() => Some(format!(
            "{shown} isn't a directory (a symbolic link is refused)"
        )),
        Ok(d) if d.uid() != me => Some(format!(
            "{shown} is owned by uid {}, not bko-holt's {me}",
            d.uid()
        )),
        Ok(d) if d.mode() & 0o077 != 0 => Some(format!(
            "{shown} has mode {:o}: group or others may reach it",
            d.mode() & 0o7777
        )),
        Ok(_) => None,
    }
}

/// The document for the words TEXT, writing their password to OUT when
/// they are a recovery key; and the exit status.
pub fn verdict(text: &str, out: &std::path::Path) -> (Value, u8) {
    // autorewritten
    let count = recovery::typed_count(text);
    let (problem, unknown, checksum_ok, error) = match recovery::check(text) {
        Ok(words) => {
            let wrote = write_password(out, &words);
            let error = wrote.err().map(|e| format!("{}: {e}", out.display()));
            (None, Vec::new(), Some(true), error)
        }
        Err(Problem::Unknown { words, .. }) => {
            let unknown = words.iter().map(unknown_word).collect();
            (Some("unknown_words"), unknown, None, None)
        }
        Err(Problem::Count(_)) => (Some("count"), Vec::new(), None, None),
        Err(Problem::Checksum) => (Some("checksum"), Vec::new(), Some(false), None),
    };
    let ok = problem.is_none();
    let written = ok && error.is_none();
    let doc = jsonout::header("bko-holt-recovery")
        .set("ok", ok)
        .set("words", count)
        .set("expected", recovery::COUNT)
        .set("problem", problem)
        .set("unknown", unknown)
        .set("checksum_ok", checksum_ok)
        .set("written", written)
        .set("error", error);
    (doc.build(), u8::from(!written))
}

/// The document's row for WORD, one `check` couldn't read: where it is and
/// what it may be.  What was typed is part of the key: never shown, and
/// wiped by Unknown's Drop.
fn unknown_word(word: &recovery::Unknown) -> Value {
    let suggest: Vec<&str> = word.suggestions.iter().copied().take(SUGGEST_MAX).collect();
    Obj::new()
        .set("position", word.position)
        .set("short", word.short)
        .set("suggest", suggest)
        .build()
}

/// Writes the password WORDS stand for to OUT, a new file, and wipes its
/// copy here, written or not.
fn write_password(out: &std::path::Path, words: &recovery::Words) -> std::io::Result<()> {
    let mut password = recovery::password(words);
    let wrote = write_new(out, password.as_bytes());
    recovery::zeroize_string(&mut password);
    wrote
}

/// BYTES in OUT, a new file of mode 0600 (`O_CREAT|O_EXCL`, so neither a
/// file there nor a symbolic link is followed), synced; on a failure after
/// it was made, overwritten with zeros and removed.  Other commands write
/// their new private files with it too.
pub(crate) fn write_new(out: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    // autorewritten
    use std::os::unix::fs::{FileExt, OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(out)?;
    let wrote = file.write_all(bytes).and_then(|()| file.sync_all());
    if wrote.is_err() {
        // Part of BYTES, a password perhaps, may be in it.  Should this fail
        // too, the first error is still the one to tell.
        let _ = file.write_all_at(&vec![0u8; bytes.len()], 0);
        let _ = file.sync_all();
        drop(file);
        let _ = std::fs::remove_file(out);
    }
    wrote
}

#[cfg(test)]
mod tests {
    use super::{STDIN_MAX, USAGE, lossy_text, main, out_unsafe, verdict, write_new};
    use crate::json::{Value, parse};
    use crate::testutil::{TempDir, golden_json};
    use std::fs::{self, File, Permissions};
    use std::io::{ErrorKind, Seek};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// BIP39's first 12-word test vector (entropy 7f7f...7f).
    const GOOD: &str =
        "legal winner thank year wave sausage worth useful legal winner thank yellow";
    /// GOOD as someone may type it.
    const TYPED: &str =
        "1. LEGAL winner, than year\nwave sausage worth useful\nlegal winner thank yell";
    const ELEVEN: &str = "legal winner thank year wave sausage worth useful legal winner thank";

    const THERE: &str = "is there already: OUT must be a new file";

    fn chmod(path: impl AsRef<Path>, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    fn private_dir() -> TempDir {
        let dir = TempDir::new("recovery");
        chmod(dir.path(), 0o700);
        dir
    }

    /// What is in the file at PATH; None when there is none.
    fn held(path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    /// DOC is the golden NAME, but for `dry_run`: these tests may run under
    /// the dry-run lock or not.
    fn assert_golden(name: &str, doc: &Value) {
        let mut doc = doc.clone();
        *doc.get_mut("dry_run").unwrap() = false.into();
        golden_json("recovery-json", name, &doc);
    }

    /// DOC's text after its header, which the goldens show.
    fn after_header(doc: &Value) -> String {
        let text = doc.compact();
        text[text.find(r#""ok":"#).unwrap()..].to_string()
    }

    /// The whole document of each verdict, its keys in their order, and what
    /// is in OUT after it.  No word typed is in a golden.
    #[test]
    fn each_verdict_is_its_golden() {
        let dir = private_dir();
        let out = dir.path().join("pw");
        for (golden, typed, status, password) in [
            (
                "unknown",
                "legal winner thank year wave sausage ribbx useful legal winner thank yellow",
                1,
                None,
            ),
            // Swapped: all on the list, the checksum wrong.
            (
                "checksum",
                "winner legal thank year wave sausage worth useful legal winner thank yellow",
                1,
                None,
            ),
            ("count", ELEVEN, 1, None),
            ("ok", TYPED, 0, Some(GOOD)),
        ] {
            let (doc, said) = verdict(typed, &out);
            assert_golden(golden, &doc);
            assert_eq!(said, status, "{golden}");
            assert_eq!(held(&out).as_deref(), password, "{golden}");
            // Its numbers are of the kind they are read back as, which ==
            // doesn't tell from the other.
            let read_back = parse(&doc.compact()).unwrap();
            assert_eq!(format!("{doc:?}"), format!("{read_back:?}"), "{golden}");
        }
        assert_eq!(fs::metadata(&out).unwrap().mode() & 0o7777, 0o600);
    }

    /// What the goldens don't show: the fields that vary, for other texts.
    #[test]
    fn wrong_words_are_told_by_their_places() {
        let dir = private_dir();
        let out = dir.path().join("pw");
        let row = |position: usize, short: bool, suggest: &str| {
            format!(r#"{{"position":{position},"short":{short},"suggest":[{suggest}]}}"#)
        };
        for (typed, words, problem, unknown) in [
            (String::new(), 0, "count", String::new()),
            ("1. 2) ,\n".into(), 0, "count", String::new()),
            (format!("{GOOD} legal"), 13, "count", String::new()),
            // Too short to tell, and too many begin so.
            (
                GOOD.replacen("legal", "ab", 1),
                12,
                "unknown_words",
                row(1, true, ""),
            ),
            // Four begin so: the first three are shown.
            (
                GOOD.replacen("legal", "abs", 1),
                12,
                "unknown_words",
                row(1, true, r#""absent","absorb","abstract""#),
            ),
            // Three of them, one not ASCII; the count is wrong too.
            (
                format!("légal {ELEVEN} zzzzzz qqqqqq"),
                14,
                "unknown_words",
                [
                    row(1, false, r#""legal""#),
                    row(13, false, ""),
                    row(14, false, ""),
                ]
                .join(","),
            ),
        ] {
            let (doc, status) = verdict(&typed, &out);
            let want = format!(
                r#""ok":false,"words":{words},"expected":12,"problem":"{problem}","unknown":[{unknown}],"checksum_ok":null,"written":false,"error":null}}"#
            );
            assert_eq!((after_header(&doc), status), (want, 1), "{typed:?}");
            assert!(!out.exists(), "{typed:?}");
        }
    }

    /// The words are right, but OUT was made after it was looked at.
    #[test]
    fn a_password_not_written_is_told() {
        let dir = private_dir();
        let out = dir.path().join("pw");
        fs::write(&out, "another's").unwrap();
        let why = File::create_new(&out).unwrap_err();
        let (doc, status) = verdict(GOOD, &out);
        let want = format!(
            r#""ok":true,"words":12,"expected":12,"problem":null,"unknown":[],"checksum_ok":true,"written":false,"error":"{}: {why}"}}"#,
            out.display()
        );
        assert_eq!((after_header(&doc), status), (want, 1));
        assert_eq!(held(&out).as_deref(), Some("another's"));
    }

    #[test]
    fn out_must_be_new_in_a_private_directory() {
        let dir = private_dir();
        let at = |name: &str| format!("{}/{name}", dir.path().display());
        fs::write(at("file"), "").unwrap();
        fs::create_dir(at("sub")).unwrap();
        symlink(dir.path(), at("link")).unwrap();
        symlink(at("gone"), at("dangling")).unwrap();
        let gone = fs::symlink_metadata(at("gone")).unwrap_err();
        let there = || Some(THERE.to_string());
        let relative = || Some("not an absolute path".to_string());
        let no_dir = |name: &str| {
            Some(format!(
                "{} isn't a directory (a symbolic link is refused)",
                at(name)
            ))
        };
        for (out, why) in [
            (at("pw"), None),
            (at("pw/"), None),
            (at("p\u{e9} w"), None),
            (String::new(), relative()),
            ("pw".into(), relative()),
            ("./pw".into(), relative()),
            ("/".into(), there()),
            ("//".into(), there()),
            (at("file"), there()),
            (at("sub"), there()),
            (at("sub/.."), there()),
            // Neither is followed.
            (at("dangling"), there()),
            (at("link/pw"), no_dir("link")),
            (at("file/pw"), no_dir("file")),
            (at("gone/pw"), Some(format!("{}: {gone}", at("gone")))),
            (at("gone/.."), Some(format!("{}: {gone}", at("gone")))),
        ] {
            assert_eq!(out_unsafe(&out), why, "{out:?}");
        }
        // Each bit of the group's and others' is refused, and no other.
        for mode in [0o1500, 0o701, 0o702, 0o704, 0o710, 0o720, 0o1740] {
            chmod(at("sub"), mode);
            let why = format!(
                "{} has mode {mode:o}: group or others may reach it",
                at("sub")
            );
            let why = (mode != 0o1500).then_some(why);
            assert_eq!(out_unsafe(&at("sub/pw")), why, "{mode:o}");
        }
    }

    /// The root directory; where that is ours (root's), one given away.  Its
    /// owner is told, not its mode, which others may enter too.
    #[test]
    fn out_is_refused_in_another_users_directory() {
        let dir = TempDir::new("recovery");
        chmod(dir.path(), 0o755);
        let owner = |dir: &Path| fs::metadata(dir).unwrap().uid();
        let me = owner(dir.path());
        let mut other = Path::new("/");
        if owner(other) == me {
            other = dir.path();
            chown(other, Some(me + 1), None).unwrap();
        }
        let why = format!(
            "{} is owned by uid {}, not bko-holt's {me}",
            other.display(),
            owner(other)
        );
        let out = other.join("bko-holt-pw");
        assert_eq!(out_unsafe(out.to_str().unwrap()), Some(why));
    }

    #[test]
    fn write_new_makes_a_private_file_and_follows_nothing() {
        let dir = private_dir();
        let [new, link, gone] = ["new", "link", "gone"].map(|name| dir.path().join(name));
        write_new(&new, b"one\n").unwrap();
        assert_eq!(fs::metadata(&new).unwrap().mode() & 0o7777, 0o600);
        symlink(&gone, &link).unwrap();
        for there in [&new, &link] {
            let e = write_new(there, b"two").unwrap_err();
            assert_eq!(e.kind(), ErrorKind::AlreadyExists, "{there:?}");
        }
        assert_eq!(held(&new).as_deref(), Some("one\n"));
        assert!(link.is_symlink() && !gone.exists());
        let e = write_new(&gone.join("pw"), b"").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
    }

    /// NAME, a test of this module, in a process of its own: by SH, a shell
    /// script that ends in `exec "$@"`.
    fn alone(name: &str, sh: &str) -> Command {
        let (_, module) = module_path!().split_once("::").unwrap();
        let mut child = Command::new("/bin/sh");
        child
            .args(["-c", sh, "sh"])
            .arg(std::env::current_exe().unwrap())
            .args([&format!("{module}::{name}"), "--exact", "--nocapture"]);
        child
    }

    /// SIGXFSZ, which a write at the limit on a file's size (`ulimit -f`)
    /// sends before it fails: in its handler the file still holds what was
    /// written, and a second name given it there shows what became of that.
    /// Linux only: the signal's number and which thread gets it are Linux's.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_write_is_wiped_and_removed() {
        use std::os::raw::c_int;
        /// The test's directory, in its child.
        const LIMITED: &str = "BKO_HOLT_RECOVERYCMD_LIMITED";
        const SIGXFSZ: c_int = 25;
        // SAFETY: signal(2)'s signature on Linux, the handlers as numbers.
        unsafe extern "C" {
            fn signal(sig: c_int, handler: usize) -> usize;
        }
        fn names() -> [PathBuf; 2] {
            let dir = PathBuf::from(std::env::var_os(LIMITED).unwrap());
            ["pw", "kept"].map(|name| dir.join(name))
        }
        extern "C" fn keep(_: c_int) {
            let [out, kept] = names();
            let _ = fs::hard_link(out, kept);
        }

        if std::env::var_os(LIMITED).is_some() {
            // SAFETY: the one regular file this process writes is `write_new`'s,
            // so `keep` runs in this thread, as a write(2) that holds no lock
            // ends: it may allocate and read the environment.
            unsafe { signal(SIGXFSZ, keep as extern "C" fn(c_int) as usize) };
            let [out, kept] = names();
            let e = write_new(&out, &[b'x'; 4096]).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::FileTooLarge);
            assert!(!out.exists(), "OUT is still there");
            let left = fs::read(kept).unwrap();
            assert!(!left.is_empty() && left.iter().all(|&b| b == 0), "{left:?}");
            println!("WIPED");
            return;
        }
        let dir = private_dir();
        let ran = alone(
            "a_failed_write_is_wiped_and_removed",
            "ulimit -f 1; exec \"$@\"",
        )
        .env(LIMITED, dir.path())
        .output()
        .unwrap();
        assert!(
            String::from_utf8_lossy(&ran.stdout).contains("WIPED\n"),
            "{ran:?}"
        );
    }

    /// `main`'s arguments in `main_alone`'s process, a new line after each.
    const ARGS: &str = "BKO_HOLT_RECOVERYCMD_ARGS";
    /// On standard output before the core limit as `main` finds it, before
    /// what `main` writes, and before the limit as it leaves it.
    const MARK: &str = "\n@@@@\n";

    /// This process's limit on core dumps, as Linux shows it; "" elsewhere.
    fn core_limit() -> String {
        let limits = fs::read_to_string("/proc/self/limits").unwrap_or_default();
        let core = limits
            .lines()
            .find_map(|l| l.strip_prefix("Max core file size"));
        core.unwrap_or_default().trim().to_string()
    }

    /// Not a test by itself: `main` in the process `run_main` starts.
    #[test]
    fn main_alone() {
        let Ok(args) = std::env::var(ARGS) else {
            return;
        };
        let args: Vec<String> = args.split_terminator('\n').map(str::to_string).collect();
        print!("{MARK}{}{MARK}", core_limit());
        let status = main(&args);
        print!("{MARK}{}", core_limit());
        std::process::exit(status.into());
    }

    fn main_command(args: &[&str], stdin: &File) -> Command {
        let mut child = alone("main_alone", "exec \"$@\"");
        child
            .env(
                ARGS,
                args.iter().flat_map(|a| [a, "\n"]).collect::<String>(),
            )
            .stdin(stdin.try_clone().unwrap());
        child
    }

    /// What `main` did.
    struct Ran {
        status: Option<i32>,
        stdout: String,
        stderr: String,
        /// How much of standard input it read, where that is a file.
        read: u64,
    }

    /// `main` with ARGS and STDIN.  It turns core dumps off when GUARDED, and
    /// leaves their limit alone when not (which shows only where these tests
    /// may dump core).
    fn run_main(args: &[&str], mut stdin: File, guarded: bool) -> Ran {
        let ran = main_command(args, &stdin).output().unwrap();
        let text = String::from_utf8(ran.stdout).unwrap();
        let [_, before, stdout, after] = text.split(MARK).collect::<Vec<_>>()[..] else {
            panic!("{args:?}: {text}\n{}", String::from_utf8_lossy(&ran.stderr));
        };
        if guarded && !after.is_empty() {
            let limits: Vec<&str> = after.split_whitespace().collect();
            assert_eq!(limits, ["0", "0", "bytes"], "{args:?}");
        } else {
            assert_eq!(after, before, "{args:?}");
        }
        Ran {
            status: ran.status.code(),
            stdout: stdout.to_string(),
            stderr: String::from_utf8(ran.stderr).unwrap(),
            // A terminal and a socket have no position.
            read: stdin.stream_position().unwrap_or(0),
        }
    }

    impl Ran {
        /// Refused: WHY on standard error, and with a CODE the error document
        /// as the one line on standard output.
        fn assert_refused(&self, code: Option<&str>, why: &str, read: u64) {
            let line = format!("bko-holt recovery-words: {why}");
            assert_eq!(self.stderr, format!("{line}\n"));
            assert_eq!((self.status, self.read), (Some(2), read), "{line}");
            let Some(code) = code else {
                assert_eq!(self.stdout, "", "{line}");
                return;
            };
            let doc = self.document();
            assert_eq!(doc.get_str("format"), Some("bko-holt-error"), "{line}");
            assert_eq!(doc.get_u64("exit"), Some(2), "{line}");
            assert_eq!(doc.get_str("code"), Some(code), "{line}");
            assert_eq!(doc.get_str("text"), Some(line.as_str()));
        }

        /// Standard output's one line.
        fn document(&self) -> Value {
            assert_eq!(
                self.stdout.find('\n'),
                Some(self.stdout.len() - 1),
                "{}",
                self.stdout
            );
            parse(&self.stdout).unwrap()
        }
    }

    /// A file in DIR that holds BYTES, open for standard input.
    fn typed(dir: &TempDir, bytes: &[u8]) -> File {
        let path = dir.path().join("typed");
        fs::write(&path, bytes).unwrap();
        File::open(path).unwrap()
    }

    #[test]
    fn main_shows_the_help() {
        // What it promises is what the code holds to.
        for promise in [
            format!("its {} words", crate::recovery::COUNT),
            format!("at most {} KiB", STDIN_MAX / 1024),
        ] {
            assert!(USAGE.contains(&promise), "{promise}");
        }
        let dir = private_dir();
        for args in [
            &["-h"][..],
            &["--json", "-h"],
            &["--json=2", "a", "b", "--help"],
        ] {
            let ran = run_main(args, typed(&dir, GOOD.as_bytes()), false);
            assert_eq!(
                (ran.stdout.as_str(), ran.stderr.as_str()),
                (USAGE, ""),
                "{args:?}"
            );
            assert_eq!((ran.status, ran.read), (Some(0), 0), "{args:?}");
        }
    }

    /// Bad arguments and a bad OUT, in the order they are looked at: each is
    /// refused before a word is read, and a word among them isn't echoed.
    #[test]
    fn main_refuses_before_it_reads() {
        const ONE_FILE: &str =
            "give the file to write, then --json; the words go on standard input";
        const NOT_ABSOLUTE: &str =
            "OUT isn't an absolute path (the words go on standard input, never as an argument)";
        let dir = private_dir();
        let there = dir.path().join("typed").display().to_string();
        let no_json = format!(
            "say --json: it writes its verdict as JSON, for bko-rescue\n\n{}",
            USAGE.strip_suffix('\n').unwrap()
        );
        for (args, code, why) in [
            (
                &["legal", "winner", "--json", "--json=2"][..],
                Some("schema_unknown"),
                "--json=2: this bko-holt writes schema 1 of its JSON documents only",
            ),
            (&["legal", "winner", "--json"], Some("bad_args"), ONE_FILE),
            (&["--json", "-legal"], Some("bad_args"), ONE_FILE),
            (&[&there, "--json", "--new"], Some("bad_args"), ONE_FILE),
            (&["legal", "winner"], None, ONE_FILE),
            (&["--", "--json"], None, ONE_FILE),
            (&[], None, ONE_FILE),
            (&["legal"], None, &no_json),
            (&["legal", "--json"], Some("out_unsafe"), NOT_ABSOLUTE),
            (&["", "--json=1"], Some("out_unsafe"), NOT_ABSOLUTE),
            (
                &["--json", &there],
                Some("out_unsafe"),
                &format!("{there}: {THERE}"),
            ),
        ] {
            run_main(args, typed(&dir, GOOD.as_bytes()), false).assert_refused(code, why, 0);
        }
    }

    /// The document is out before the line on standard error.
    #[test]
    fn main_writes_a_refusals_document_first() {
        let dir = private_dir();
        let both = dir.path().join("both");
        let log = File::create_new(&both).unwrap();
        main_command(&["--json"], &typed(&dir, b""))
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .status()
            .unwrap();
        let both = held(&both).unwrap();
        let said = both.split(MARK).nth(2).unwrap();
        let lines: Vec<&str> = said.lines().collect();
        assert!(
            matches!(lines[..], [doc, line] if doc.starts_with('{') && line.starts_with("bko-holt ")),
            "{both}"
        );
    }

    /// OUT is good, standard input isn't: nothing is written.
    #[test]
    fn main_refuses_what_it_cannot_read() {
        const O_NONBLOCK: i32 = 0o4000;
        let dir = private_dir();
        let out = dir.path().join("pw");
        let args = [out.to_str().unwrap(), "--json"];
        let refused = |stdin: File, why: &str, read: u64| {
            run_main(&args, stdin, true).assert_refused(Some("bad_args"), why, read);
            assert!(!out.exists(), "{why}");
        };
        // One byte too many, and no more read of what is longer still.
        for length in [1025, 2000] {
            let stdin = typed(&dir, format!("{GOOD:length$}").as_bytes());
            refused(stdin, "more than 1024 bytes on standard input", 1025);
        }
        let directory = File::open(dir.path()).unwrap();
        refused(directory, "standard input can't be read", 0);
        // A new terminal's own end is one too, on Linux.  Read all the same,
        // it would fail, not wait.
        let mut terminal = File::options();
        terminal.read(true).custom_flags(O_NONBLOCK);
        if cfg!(target_os = "linux")
            && let Ok(terminal) = terminal.open("/dev/ptmx")
        {
            let why = "the words go on standard input, a pipe: it asks nothing";
            refused(terminal, why, 0);
        }
    }

    #[test]
    fn main_judges_what_it_reads() {
        let dir = private_dir();
        let out = dir.path().join("pw");
        let args = ["--json", out.to_str().unwrap()];
        // Spaces that don't break part words too; what isn't UTF-8 is a
        // mistake in its word.
        let pasted = ELEVEN.replace(' ', "\u{a0}");
        let odd =
            b"legal winner thank year wave sausage ribbo\xffn useful legal winner thank yellow";
        for (golden, bytes, status, password) in [
            ("count", pasted.as_bytes(), 1, None),
            ("unknown", odd, 1, None),
            // As much as it takes.
            ("ok", format!("{TYPED:1024}").as_bytes(), 0, Some(GOOD)),
        ] {
            let ran = run_main(&args, typed(&dir, bytes), true);
            assert_golden(golden, &ran.document());
            assert_eq!(
                (ran.status, ran.stderr.as_str()),
                (Some(status), ""),
                "{golden}"
            );
            assert_eq!(ran.read, bytes.len() as u64, "{golden}");
            assert_eq!(held(&out).as_deref(), password, "{golden}");
        }
    }

    /// Every row of up to five of these bytes: letters, and parts of longer
    /// characters, whole, cut short and out of place.
    #[test]
    fn what_isnt_utf8_is_read_as_std_reads_it() {
        let bytes = *b"a\xc3\xa9\xe2\x80\xed\xf0\x9f\xf4\xff";
        let mut rows = vec![Vec::new()];
        for _ in 0..5 {
            let longer = rows
                .iter()
                .flat_map(|row| bytes.map(|b| [&row[..], &[b]].concat()));
            rows = longer.chain([Vec::new()]).collect();
        }
        for row in &rows {
            let text = lossy_text(row);
            assert_eq!(text, String::from_utf8_lossy(row), "{row:x?}");
            // So its buffer never grew.
            assert!(text.len() <= 3 * row.len(), "{row:x?}");
        }
    }

    /// Words that arrive in pieces are read to their end.
    #[test]
    fn main_reads_every_piece() {
        let dir = private_dir();
        let out = dir.path().join("pw");
        // Each read gets one datagram, and the empty one is the end.  One
        // more read would fail, not wait.
        let (sender, stdin) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let timeout = std::time::Duration::from_millis(100);
        stdin.set_read_timeout(Some(timeout)).unwrap();
        for piece in [&GOOD[..20], &GOOD[20..], ""] {
            sender.send(piece.as_bytes()).unwrap();
        }
        let stdin = File::from(std::os::fd::OwnedFd::from(stdin));
        let ran = run_main(&[out.to_str().unwrap(), "--json"], stdin, true);
        assert_eq!((ran.status, held(&out).as_deref()), (Some(0), Some(GOOD)));
    }
}
