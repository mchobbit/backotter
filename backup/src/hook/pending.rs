//! `/run/backotter/hooks-pending` (docs/design/bko-backup.md, Run steps 1,
//! 5 and 7): the `post` of every hook whose `pre` was started and whose
//! `post` hasn't run yet, written before the `pre` starts and rewritten as
//! each `post` ends, so a run killed in between (SIGKILL, a crash) leaves
//! them for the next run's preflight to run first.  In `/run`: a reboot
//! clears it, and the services it was for start afresh with it.
//!
//! ```json
//! {"format": "bko-backup-hooks-pending", "schema": 1,
//!  "hooks": [{"name": "pg", "post": ["ARGV", ...], "timeout_s": 600,
//!             "run": "<the run's stamp>"}, ...]}
//! ```
//!
//! In the order the `pre`s started (the `post`s run in reverse).  Root's
//! (the run's user's), 0600, in a folder only it can write, never through a
//! link: each write a new file synced and renamed over the old, the folder
//! synced (state.rs's `write_file`); the last `post` run removes it.  A
//! file that isn't so, or doesn't parse, is never run: the run stops and
//! names it.

use crate::config;
use crate::state;
use bko_holt::json::{Obj, Value};
use std::path::Path;

pub const FORMAT: &str = "bko-backup-hooks-pending";
pub const SCHEMA: u64 = 1;
/// The biggest file read.
pub const MAX: u64 = 1 << 20;

/// One `post` owed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub post: Vec<String>,
    pub timeout_s: u64,
    /// The stamp of the run that started its `pre` (`BKO_BACKUP_STAMP`).
    pub run: String,
}

/// The file's text for ENTRIES.
pub fn render(entries: &[Entry]) -> String {
    let list: Vec<Value> = entries
        .iter()
        .map(|e| {
            Obj::new()
                .set("name", e.name.as_str())
                .set("post", e.post.clone())
                .set("timeout_s", e.timeout_s)
                .set("run", e.run.as_str())
                .build()
        })
        .collect();
    Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("hooks", list)
        .build()
        .pretty()
}

/// TEXT, the file's contents.  Each entry is checked as config.json's
/// hooks are (a name, a command whose first word is an absolute path or a
/// bare name, a timeout in range).
///
/// # Errors
///
/// Why it isn't such a file.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let v = bko_holt::json::parse(text).map_err(|e| format!("not JSON: {e:?}"))?;
    let Some(o) = v.as_object() else {
        return Err("not an object".into());
    };
    if let Some((k, _)) = o
        .iter()
        .find(|(k, _)| !matches!(k.as_str(), "format" | "schema" | "hooks"))
    {
        return Err(format!("unknown key {k:?}"));
    }
    if v.get_str("format") != Some(FORMAT)
        || v.get("schema").and_then(Value::as_u64) != Some(SCHEMA)
    {
        return Err(format!("not {FORMAT} schema {SCHEMA}"));
    }
    let list = v
        .get("hooks")
        .and_then(Value::as_array)
        .ok_or("no hooks list")?;
    list.iter()
        .enumerate()
        .map(|(i, e)| entry(e).map_err(|why| format!("hooks[{i}]: {why}")))
        .collect()
}

fn entry(e: &Value) -> Result<Entry, String> {
    let Some(o) = e.as_object() else {
        return Err("not an object".into());
    };
    if let Some((k, _)) = o
        .iter()
        .find(|(k, _)| !matches!(k.as_str(), "name" | "post" | "timeout_s" | "run"))
    {
        return Err(format!("unknown key {k:?}"));
    }
    let run = e.get_str("run").unwrap_or("");
    if run.is_empty() || run.chars().any(|c| c.is_control() || c == '/') {
        return Err("no run stamp".into());
    }
    // The same checks as config.json's, through its own reader.
    let as_hook = Obj::new()
        .set_some("name", e.get("name").cloned())
        .set_some("post", e.get("post").cloned())
        .set_some("timeout_s", e.get("timeout_s").cloned())
        .build();
    let h = config::hook(&as_hook, "it")?;
    let post = h.post.ok_or("no post")?;
    Ok(Entry {
        name: h.name,
        post,
        timeout_s: h.timeout_s,
        run: run.to_string(),
    })
}

fn split(file: &Path) -> Result<(&Path, &str), String> {
    match (file.parent(), file.file_name().and_then(|n| n.to_str())) {
        (Some(d), Some(n)) => Ok((d, n)),
        _ => Err(format!("{}: not a file's path", file.display())),
    }
}

/// FILE's entries; None when it isn't there.
///
/// # Errors
///
/// It is there and isn't the run's user's own 0600 plain file, in a folder
/// only that user can write, or doesn't parse.
pub fn read(file: &Path) -> Result<Option<Vec<Entry>>, String> {
    let (dir, name) = split(file)?;
    if !state::check_dir(dir)? {
        return Ok(None);
    }
    let Some(text) = state::read_own(dir, name, MAX)? else {
        return Ok(None);
    };
    parse(&text)
        .map(Some)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// FILE holding ENTRIES, written atomically; none: removed.
///
/// # Errors
///
/// Why it couldn't be (FILE is then as it was).
pub fn write(file: &Path, entries: &[Entry]) -> Result<(), String> {
    let (dir, name) = split(file)?;
    if entries.is_empty() {
        if !state::check_dir(dir)? {
            return Ok(());
        }
        return state::remove_file(dir, name);
    }
    state::write_file(dir, name, render(entries).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn e(name: &str) -> Entry {
        Entry {
            name: name.into(),
            post: vec![
                "/usr/bin/systemctl".into(),
                "start".into(),
                "x.service".into(),
            ],
            timeout_s: 60,
            run: "20261221-120000".into(),
        }
    }

    #[test]
    fn round_trip_and_removal() {
        let t = bko_holt::testutil::TempDir::new("bkob-pending");
        let dir = t.path().join("backotter");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let f = dir.join("hooks-pending");
        assert_eq!(read(&f).unwrap(), None);
        write(&f, &[e("a"), e("b")]).unwrap();
        let m = std::fs::metadata(&f).unwrap();
        assert_eq!(m.permissions().mode() & 0o7777, 0o600);
        assert_eq!(read(&f).unwrap().unwrap(), [e("a"), e("b")]);
        assert!(!dir.join("hooks-pending.new").exists());
        write(&f, &[e("a")]).unwrap();
        assert_eq!(read(&f).unwrap().unwrap(), [e("a")]);
        write(&f, &[]).unwrap();
        assert!(!f.exists());
        // No folder: nothing pending, nothing to remove.
        let none = t.path().join("gone/hooks-pending");
        assert_eq!(read(&none).unwrap(), None);
        write(&none, &[]).unwrap();
    }

    #[test]
    fn a_file_others_could_write_is_never_run() {
        let t = bko_holt::testutil::TempDir::new("bkob-pending-bad");
        let dir = t.path().join("backotter");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let f = dir.join("hooks-pending");
        write(&f, &[e("a")]).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read(&f).unwrap_err().contains("open to other users"));
        std::fs::remove_file(&f).unwrap();
        std::os::unix::fs::symlink(t.path().join("elsewhere"), &f).unwrap();
        assert!(read(&f).unwrap_err().contains("isn't a plain file"));
        std::fs::remove_file(&f).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(read(&f).unwrap_err().contains("open to other users"));
    }

    #[test]
    fn refusals() {
        let ok = render(&[e("a")]);
        assert_eq!(parse(&ok).unwrap(), [e("a")]);
        for (text, why) in [
            ("[]".to_string(), "not an object"),
            (ok.replace(FORMAT, "x"), "not bko-backup-hooks-pending"),
            (ok.replace("\"hooks\"", "\"more\""), "unknown key"),
            (ok.replace("\"run\"", "\"when\""), "unknown key"),
            (ok.replace("20261221-120000", ""), "no run stamp"),
            (
                ok.replace("/usr/bin/systemctl", "bin/systemctl"),
                "absolute path",
            ),
            (ok.replace("\"a\"", "\"a b\""), "[A-Za-z0-9._-]"),
            (ok.replace("60", "0"), "isn't in"),
            (
                r#"{"format": "bko-backup-hooks-pending", "schema": 1,
                    "hooks": [{"name": "a", "post": [], "timeout_s": 60, "run": "r"}]}"#
                    .to_string(),
                "empty command",
            ),
            (
                r#"{"format": "bko-backup-hooks-pending", "schema": 1,
                    "hooks": [{"name": "a", "timeout_s": 60, "run": "r"}]}"#
                    .to_string(),
                "neither pre nor post",
            ),
        ] {
            let e = parse(&text).expect_err(&text);
            assert!(e.contains(why), "{e} (wanted {why}) in {text}");
        }
    }
}
