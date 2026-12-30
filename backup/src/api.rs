//! bko-backup's JSON documents: what they share, and the two that are made
//! here, `bko-backup-api` (`--version --json`) and `bko-backup-error`, which
//! `--json` gives when a command stops before its own document
//! (docs/design/bko-backup.md, "CLI").  Each is one line on standard output,
//! as bko-holt's are (holt/src/load/jsonout.rs).  Here too are the writes to
//! standard output and standard error that don't panic when they fail.

use crate::exit::Stop;
use bko_holt::json::{Obj, Value};
use std::io::Write;

/// The one schema of each document this bko-backup writes.
pub const SCHEMA: u64 = 1;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The documents a command's `--json` gives, each a `bko-backup-NAME`, with
/// the schemas this bko-backup writes of it.  `api` isn't listed: this is
/// what `bko-backup-api` says of the others, and its header has its own
/// schema.
pub const DOCUMENTS: &[(&str, &[u64])] = &[
    ("error", &[SCHEMA]),
    ("run", &[SCHEMA]),
    ("status", &[SCHEMA]),
];

/// The commands this build has, so that a caller can tell before it runs
/// one: any other is a bad argument (exit 2).  `version` and `help` stand
/// for `--version` and `--help`.
pub const BUILT: &[&str] = &[
    "version",
    "help",
    "setup",
    "run",
    "status",
    "check",
    "stick",
    "prune",
    "verify-release",
    "install",
];

/// Whether A is `--json` or `--json=N`, whatever N is (`check_schema`).
pub fn is_json_flag(a: &str) -> bool {
    a == "--json" || a.starts_with("--json=")
}

/// Checks that FLAG, `--json` or `--json=N`, asks for a schema this
/// bko-backup writes.  Plain `--json` means the oldest still written.
///
/// # Errors
///
/// N is another schema, or no number.
pub fn check_schema(flag: &str) -> Result<(), String> {
    match flag.strip_prefix("--json=").map(str::parse::<u64>) {
        None | Some(Ok(SCHEMA)) => Ok(()),
        Some(_) => Err(format!(
            "{flag}: this bko-backup writes schema {SCHEMA} of its JSON documents only"
        )),
    }
}

/// The fields every document starts with.
pub fn header(format: &str) -> Obj {
    Obj::new()
        .set("format", format)
        .set("schema", SCHEMA)
        .set("version", VERSION)
        .set("generated", bko_holt::timestamp())
}

/// Document V as standard output carries it: one line, scrubbed of recovery
/// keys and passwords (a last net: nothing here should hold one).
pub fn line(v: &Value) -> String {
    let text = v.compact();
    let text = bko_holt::redact::scrub_recovery_keys(&text);
    bko_holt::redact::scrub_passwords(&text).into_owned() + "\n"
}

/// The `bko-backup-api` document, `bko-backup --version --json`'s.
pub fn api_doc() -> String {
    // autorewritten
    let mut documents = Obj::new();
    for (name, schemas) in DOCUMENTS {
        documents.put(name, schemas.to_vec());
    }
    let platform = Obj::new()
        .set("os", std::env::consts::OS)
        .set("arch", std::env::consts::ARCH);
    let doc = header("bko-backup-api")
        .set("documents", documents)
        .set("built", BUILT.to_vec())
        .set("platform", platform);
    line(&doc.build())
}

/// The `bko-backup-error` document for STOP, its text without the line ends
/// it may close with.
pub fn error_doc(stop: &Stop) -> String {
    let doc = header("bko-backup-error")
        .set("exit", stop.exit.code())
        .set("code", stop.code)
        .set("text", stop.text.trim_end_matches('\n'));
    line(&doc.build())
}

/// Writes TEXT, all of it, on standard output.
///
/// # Errors
///
/// It couldn't: a full disk, a reader gone.  (std's `print!` would panic.)
pub fn write_stdout(text: &str) -> std::io::Result<()> {
    write_whole(&mut std::io::stdout().lock(), text)
}

/// Writes TEXT to OUT, all of it, and flushes OUT.
///
/// # Errors
///
/// It couldn't: OUT may hold a part of it.
pub fn write_whole(out: &mut impl Write, text: &str) -> std::io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Writes TEXT on standard error, ignoring errors: std's `eprintln!` panics
/// when the write fails (a hung-up terminal after SIGHUP gives EIO, a closed
/// pipe EPIPE), and a panic there would skip the run's exit path (its
/// secrets zeroed, result.json, the log copied).
pub fn write_stderr(text: &str) {
    let _ = write_whole(&mut std::io::stderr().lock(), text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exit::Exit;
    use std::io::{self, BufRead, BufReader, ErrorKind, Read};
    use std::process::{Command, Stdio};

    /// The line of a document made at GENERATED, MEMBERS after its header.
    fn document(format: &str, generated: &str, members: &str) -> String {
        format!(
            r#"{{"format":"{format}","schema":1,"version":"{}","generated":"{generated}",{members}}}"#,
            env!("CARGO_PKG_VERSION")
        ) + "\n"
    }

    /// DOC is the line of a FORMAT document with MEMBERS, whenever made
    /// (`document_from_child` has the time).
    fn assert_document(doc: &str, format: &str, members: &str) {
        let v = bko_holt::json::parse(doc).unwrap();
        let generated = v.get_str("generated").unwrap();
        assert_eq!(doc, document(format, generated, members));
    }

    #[test]
    fn api() {
        // autorewritten
        let platform = format!(
            r#""platform":{{"os":"{}","arch":"{}"}}"#,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let members = [
            r#""documents":{"error":[1],"run":[1],"status":[1]}"#,
            r#""built":["version","help","setup","run","status","check","stick","prune","verify-release","install"]"#,
            &platform,
        ];
        assert_document(&api_doc(), "bko-backup-api", &members.join(","));
    }

    #[test]
    fn errors() {
        // autorewritten
        let is = |exit, text: &str, status: u8, given: &str| {
            let doc = error_doc(&Stop::new(exit, "busy", text));
            let members = format!(r#""exit":{status},"code":"busy","text":"{given}""#);
            assert_document(&doc, "bko-backup-error", &members);
        };
        for (exit, status) in Exit::ALL.into_iter().zip(0..) {
            is(exit, "held", status, "held");
        }
        // Only the line ends after the text go.
        for (text, given) in [
            ("", ""),
            ("held\n", "held"),
            ("\n two\nlines \n\n", r"\n two\nlines "),
            ("held\r\n", r"held\r"),
            (r#"no "a\b""#, r#"no \"a\\b\""#),
            ("password=hunter2\n", "password=<password>"),
        ] {
            is(Exit::Deferred, text, 4, given);
        }
    }

    #[test]
    fn lines() {
        // autorewritten
        let digits = ["01234"; 8].join("-");
        let letters = ["cbdefghi"; 8].join("-");
        for (text, carried) in [
            ("two\nlines\n", r"two\nlines\n"),
            (&format!("key {digits}."), "key <recovery-key>."),
            (&format!("key {letters}."), "key <recovery-key>."),
            ("http://me:hunter2@nas/", "http://me:REDACTED@nas/"),
            ("passphrase=hunter2", "passphrase=<password>"),
        ] {
            let v = Obj::new().set("b", text).set("a", 1_u64).build();
            assert_eq!(line(&v), format!("{{\"b\":\"{carried}\",\"a\":1}}\n"));
        }
    }

    #[test]
    fn json_flags() {
        // autorewritten
        for (flag, is) in [
            ("--json", true),
            ("--json=", true),
            ("--json=7", true),
            ("--json=x", true),
            ("--jsonx", false),
            ("--json1", false),
            ("--json ", false),
            ("--JSON", false),
            ("-json=1", false),
            ("x--json", false),
            ("x--json=1", false),
            ("", false),
        ] {
            assert_eq!(is_json_flag(flag), is, "{flag:?}");
        }
    }

    #[test]
    fn schemas() {
        // autorewritten
        // N as u64's `parse` takes it: a plus sign and zeros before it too.
        // What doesn't start with `--json=` asks for no schema.
        for flag in ["--json", "--json=1", "--json=01", "--json=+1", "x--json=2"] {
            assert_eq!(check_schema(flag), Ok(()), "{flag}");
        }
        let past_u64 = (u128::from(u64::MAX) + 2).to_string(); // 1, if it wrapped
        for n in [
            "", "0", "2", "11", "-1", " 1", "1 ", "1.0", "1=1", "=1", "one", &past_u64,
        ] {
            let flag = format!("--json={n}");
            let why = format!("{flag}: this bko-backup writes schema 1 of its JSON documents only");
            assert_eq!(check_schema(&flag), Err(why));
        }
    }

    /// Takes STEP bytes at a time and ROOM in all, and keeps what it was
    /// asked: the text of each write, and `FLUSH`.
    struct Slow {
        step: usize,
        room: usize,
        flushes: bool,
        asked: Vec<String>,
    }

    const FLUSH: &str = "(flush)";

    impl Write for Slow {
        fn write(&mut self, text: &[u8]) -> io::Result<usize> {
            self.asked.push(String::from_utf8(text.to_vec()).unwrap());
            let taken = text.len().min(self.step).min(self.room);
            self.room -= taken;
            if taken == 0 {
                return Err(ErrorKind::StorageFull.into());
            }
            Ok(taken)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.asked.push(FLUSH.into());
            if self.flushes {
                Ok(())
            } else {
                Err(ErrorKind::BrokenPipe.into())
            }
        }
    }

    #[test]
    fn whole_or_an_error() {
        // autorewritten
        let (full, gone) = (Err(ErrorKind::StorageFull), Err(ErrorKind::BrokenPipe));
        for (text, step, room, flushes, asked, want) in [
            ("", 9, 9, true, &[FLUSH][..], Ok(())),
            ("a\nbc", 9, 9, true, &["a\nbc", FLUSH], Ok(())),
            ("a\nbc", 2, 9, true, &["a\nbc", "bc", FLUSH], Ok(())),
            ("a\nbc", 9, 9, false, &["a\nbc", FLUSH], gone),
            // Full before the end: no flush.
            ("a\nbc", 9, 3, true, &["a\nbc", "c"], full),
        ] {
            let mut out = Slow {
                step,
                room,
                flushes,
                asked: Vec::new(),
            };
            let done = write_whole(&mut out, text).map_err(|e| e.kind());
            assert_eq!(done, want, "{asked:?}");
            assert_eq!(out.asked, asked);
        }
    }

    /// Set in the process of `child`.
    const CHILD: &str = "BKO_BACKUP_TEST_API_CHILD";
    /// `child` writes this twice: on standard output, before all else it
    /// writes; on standard error, when its reader may go.
    const MARK: &str = "\u{2}";
    /// `child`'s exit status when it got to its end.
    const ENDED: i32 = 7;

    /// More than standard output's buffer takes, no line end after it.
    fn long() -> String {
        "a line\n".to_string() + &"and more ".repeat(1000)
    }

    /// Writes on the process's own streams, before and after the end of its
    /// standard input.
    #[test]
    #[ignore = "a helper: the process of child_process"]
    fn child() {
        // autorewritten
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        // The marks and "held" don't go through the functions under test.
        let mut out = io::stdout();
        write!(out, "{MARK}").unwrap();
        out.flush().unwrap();
        write!(out, "held, ").unwrap();
        write_stdout("").unwrap();
        write_stderr("told\n");
        write_stdout(&long()).unwrap();
        write_stderr("told more\n");
        write_stdout(&error_doc(&Stop::new(Exit::Damaged, "damaged", "a pack"))).unwrap();
        write!(io::stderr(), "{MARK}").unwrap();
        io::stdin().read_to_end(&mut Vec::new()).unwrap();
        let _ = write_stdout("last\n");
        write_stderr("last\n");
        std::process::exit(ENDED);
    }

    /// This test program again, for `child` alone, on the second day of 1970.
    fn child_process() -> Command {
        let (_, module) = module_path!().split_once("::").unwrap();
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", &format!("{module}::child"), "--ignored"])
            .args(["--nocapture", "--test-threads", "1"])
            .env(CHILD, "1")
            .env("SOURCE_DATE_EPOCH", "86400");
        c
    }

    /// The document `child` writes.
    fn document_from_child() -> String {
        let members = r#""exit":6,"code":"damaged","text":"a pack""#;
        document("bko-backup-error", "1970-01-02T00:00:00Z", members)
    }

    #[test]
    fn each_stream_gets_its_own() {
        // autorewritten
        let done = child_process().output().unwrap();
        let out = String::from_utf8(done.stdout).unwrap();
        // The test runner's own lines come before the mark.
        let (_, out) = out.split_once(MARK).unwrap();
        let (long, document) = (long(), document_from_child());
        assert_eq!(out, format!("held, {long}{document}last\n"));
        let err = String::from_utf8(done.stderr).unwrap();
        assert_eq!(err, format!("told\ntold more\n{MARK}last\n"));
        assert_eq!(done.status.code(), Some(ENDED));
    }

    /// With one pipe for both streams: each text is in it before the next is
    /// written, and when its reader is gone nothing panics.
    #[test]
    fn at_once_and_without_a_reader() {
        // autorewritten
        let (reader, writer) = io::pipe().unwrap();
        let mut child = child_process()
            .stdin(Stdio::piped())
            .stdout(writer.try_clone().unwrap())
            .stderr(writer)
            .spawn()
            .unwrap();
        let mut parts = BufReader::new(reader).split(MARK.as_bytes()[0]).skip(1);
        let read = String::from_utf8(parts.next().unwrap().unwrap()).unwrap();
        let (long, document) = (long(), document_from_child());
        assert_eq!(read, format!("held, told\n{long}told more\n{document}"));

        drop(parts);
        // `wait` ends the child's standard input first.
        assert_eq!(child.wait().unwrap().code(), Some(ENDED));
    }
}
