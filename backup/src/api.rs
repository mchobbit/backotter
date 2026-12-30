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

/// Writes TEXT on standard output, ignoring errors: a reader gone must not
/// panic the tool (std's `print!` would).  A caller that must know the text
/// arrived whole uses `write_whole`.
pub fn write_stdout(text: &str) {
    let _ = write_whole(&mut std::io::stdout().lock(), text);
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

    #[test]
    fn api() {
        let t = api_doc();
        assert!(t.ends_with('\n') && t.matches('\n').count() == 1, "{t}");
        let v = bko_holt::json::parse(&t).unwrap();
        assert_eq!(v.get_str("format"), Some("bko-backup-api"));
        assert_eq!(v.get_u64("schema"), Some(1));
        assert_eq!(v.get_str("version"), Some(VERSION));
        assert_eq!(v.arr_at(&["documents", "error"]).len(), 1);
        assert!(
            v.get_arr("built")
                .unwrap()
                .contains(&Value::from("version"))
        );
        assert_eq!(v.str_at(&["platform", "os"]), Some(std::env::consts::OS));
    }

    #[test]
    fn error() {
        let s = Stop::new(Exit::Deferred, "busy", "another run holds the lock\n");
        let v = bko_holt::json::parse(&error_doc(&s)).unwrap();
        assert_eq!(v.get_str("format"), Some("bko-backup-error"));
        assert_eq!(v.get_u64("exit"), Some(4));
        assert_eq!(v.get_str("code"), Some("busy"));
        assert_eq!(v.get_str("text"), Some("another run holds the lock"));
    }

    #[test]
    fn schemas() {
        assert!(check_schema("--json").is_ok());
        assert!(check_schema("--json=1").is_ok());
        assert!(check_schema("--json=2").is_err());
        assert!(check_schema("--json=").is_err());
        assert!(is_json_flag("--json=7") && !is_json_flag("--jsonx"));
    }
}
