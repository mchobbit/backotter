//! bko-backup's JSON documents: `--version --json`'s `bko-backup-api`, and
//! the `bko-backup-error` document a `--json` command writes when it stops
//! before its own (docs/design/bko-backup.md, "CLI").  Each is one line on
//! standard output, as bko-holt's (holt/src/load/jsonout.rs).

use crate::exit::Stop;
use bko_holt::json::{Obj, Value};
use std::io::Write;

/// The one schema of each document this bko-backup writes.
pub const SCHEMA: u64 = 1;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The documents this bko-backup writes, each with the schemas it writes.
/// `run --json`'s result is `bko-backup-run` (run/report.rs).
pub const DOCUMENTS: &[(&str, &[u64])] = &[
    ("error", &[SCHEMA]),
    ("run", &[SCHEMA]),
    ("status", &[SCHEMA]),
];

/// The commands that do their job in this build.  Every other command
/// exits 1, "not built yet", so a caller (`BackShot1`, a test) can tell
/// before it runs one.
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

/// Whether A is `--json` or `--json=N`.
pub fn is_json_flag(a: &str) -> bool {
    a == "--json" || a.starts_with("--json=")
}

/// Whether FLAG (`--json` or `--json=N`) asks for a schema this bko-backup
/// writes: plain `--json` means the oldest still written.
///
/// # Errors
///
/// The schema isn't one written here.
pub fn check_schema(flag: &str) -> Result<(), String> {
    match flag.strip_prefix("--json=") {
        None => Ok(()),
        Some(n) if n.parse::<u64>().ok() == Some(SCHEMA) => Ok(()),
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

/// One document as standard output carries it: one line, scrubbed of
/// recovery keys and passwords (a last net: nothing here should hold one).
pub fn line(v: &Value) -> String {
    let c = bko_holt::redact::scrub_recovery_keys(&v.compact()).into_owned();
    bko_holt::redact::scrub_passwords(&c).into_owned() + "\n"
}

/// `bko-backup --version --json`.
pub fn api_doc() -> String {
    let mut docs = Obj::new();
    for (name, schemas) in DOCUMENTS {
        docs.put(name, schemas.to_vec());
    }
    let platform = Obj::new()
        .set("os", std::env::consts::OS)
        .set("arch", std::env::consts::ARCH);
    let v = header("bko-backup-api")
        .set("documents", docs)
        .set("built", BUILT.to_vec())
        .set("platform", platform)
        .build();
    line(&v)
}

/// The `bko-backup-error` document for STOP.
pub fn error_doc(stop: &Stop) -> String {
    let v = header("bko-backup-error")
        .set("exit", u64::from(stop.exit.code()))
        .set("code", stop.code)
        .set("text", stop.text.trim_end_matches('\n'))
        .build();
    line(&v)
}

/// Writes TEXT on standard output, ignoring errors: a reader gone must not
/// panic the tool (`print!` would).
pub fn write_stdout(text: &str) {
    let _ = write_whole(&mut std::io::stdout().lock(), text);
}

/// Writes TEXT to OUT, all of it.
///
/// # Errors
///
/// It couldn't: OUT may hold a part of it.
pub fn write_whole(out: &mut impl Write, text: &str) -> std::io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// TEXT on standard error, errors ignored: `eprintln!` panics when the
/// write fails (a hung-up terminal after SIGHUP gives EIO, a closed pipe
/// EPIPE), and a panic there would skip the run's exit path (its secrets
/// zeroed, result.json, the log copied).
pub fn write_stderr(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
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
