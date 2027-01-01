//! `/run/backotter/hooks-pending` (docs/design/bko-backup.md, Run steps 1,
//! 5 and 7): the `post` of every hook whose `pre` was started and whose
//! `post` hasn't run yet.  Written before the `pre` starts and rewritten as
//! each `post` ends, so a run killed in between (SIGKILL, a crash) leaves
//! them for the next run's preflight to run first.  In `/run`: a reboot
//! clears it, and the services it was for start afresh with it.
//!
//! While a `pre` runs, its process group is in it too (in its `post`'s
//! entry, or in one of its own for a hook with no `post`), so the next run
//! ends what a killed run's `pre` left running before anything else.  Once
//! the `pre` ended, its group is struck: what it left then is for its `post`.
//!
//! ```json
//! {"format": "bko-backup-hooks-pending", "schema": 1,
//!  "hooks": [{"name": "pg", "post": ["ARGV", ...], "timeout_s": 600,
//!             "run": "<the run's stamp>",
//!             "group": {"pgid": 4242, "start": 123456}}, ...]}
//! ```
//!
//! In the order the `pre`s started (the `post`s run in reverse).
//!
//! What it holds is run as root, so it is root's (the run's user's), 0600,
//! in a folder only it can write, never through a link.  Each write is a new
//! file synced and renamed over the old, the folder synced (state.rs's
//! `write_file`); the last `post` run removes it.  A file that isn't so, or
//! doesn't parse, is never run: the run stops and names it.

use super::exec::Group;
use crate::config;
use crate::state;
use bko_holt::json::{Obj, Value};
use std::path::Path;

pub const FORMAT: &str = "bko-backup-hooks-pending";
pub const SCHEMA: u64 = 1;
/// The biggest file read, in bytes.
pub const MAX: u64 = 1 << 20;

/// One `post` owed, or a `pre` running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// None: a hook with no `post`, its `pre` running (`group`).
    pub post: Option<Vec<String>>,
    pub timeout_s: u64,
    /// The stamp of the run that started its `pre` (`BKO_BACKUP_STAMP`).
    pub run: String,
    /// Its `pre`'s process group while the `pre` runs.
    pub group: Option<Group>,
}

/// The file's text for ENTRIES.
pub fn render(entries: &[Entry]) -> String {
    let hooks: Vec<Value> = entries.iter().map(entry_json).collect();
    Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("hooks", hooks)
        .build()
        .pretty()
}

fn entry_json(e: &Entry) -> Value {
    // autorewritten
    let group = e.group.map(|g| {
        Obj::new()
            .set("pgid", g.pgid.unsigned_abs())
            .set("start", g.start)
    });
    Obj::new()
        .set("name", &e.name)
        .set_some("post", e.post.clone())
        .set("timeout_s", e.timeout_s)
        .set("run", &e.run)
        .set_some("group", group)
        .build()
}

/// The entries in TEXT, the file's contents.  One that is wrong refuses them
/// all.
///
/// # Errors
///
/// Why it isn't such a file.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    // autorewritten
    let file = bko_holt::json::parse(text).map_err(|e| format!("not JSON: {e:?}"))?;
    only_keys(&file, &["format", "schema", "hooks"])?;
    if file.get_str("format") != Some(FORMAT) || file.get_u64("schema") != Some(SCHEMA) {
        return Err(format!("not {FORMAT} schema {SCHEMA}"));
    }
    let hooks = file.get_arr("hooks").ok_or("no hooks list")?;
    hooks
        .iter()
        .enumerate()
        .map(|(i, hook)| entry(hook).map_err(|why| format!("hooks[{i}]: {why}")))
        .collect()
}

/// Refuses V unless it is an object with no keys but KNOWN.
fn only_keys(v: &Value, known: &[&str]) -> Result<(), String> {
    let members = v.as_object().ok_or("not an object")?;
    match members
        .iter()
        .find(|(key, _)| !known.contains(&key.as_str()))
    {
        Some((key, _)) => Err(format!("unknown key {key:?}")),
        None => Ok(()),
    }
}

fn entry(v: &Value) -> Result<Entry, String> {
    // autorewritten
    only_keys(v, &["name", "post", "timeout_s", "run", "group"])?;
    let run = v
        .get_str("run")
        .filter(|stamp| !stamp.is_empty() && !stamp.contains(|c: char| c.is_control() || c == '/'))
        .ok_or("no run stamp")?;
    let group = v.get("group").map(group).transpose()?;

    // The rest is checked as config.json's hooks are, by their own reader: a
    // name, a command whose first word is an absolute path or a bare name, a
    // timeout in range.  It refuses a hook with neither pre nor post, but an
    // entry may have no post while its pre runs: a stand-in for that pre,
    // which is never run, gets it through.
    let mut as_hook = Obj::new();
    for key in ["name", "post", "timeout_s"] {
        as_hook.put_some(key, v.get(key).cloned());
    }
    if group.is_some() && v.get("post").is_none() {
        as_hook.put("pre", vec!["/"]);
    }
    let hook = config::hook(&as_hook.build(), "it")?;

    Ok(Entry {
        name: hook.name,
        post: hook.post,
        timeout_s: hook.timeout_s,
        run: run.to_string(),
        group,
    })
}

fn group(v: &Value) -> Result<Group, String> {
    // autorewritten
    let keys_ok = only_keys(v, &["pgid", "start"]).is_ok();
    // The next run kills this group, as root: never group 1, init's, and
    // never another one a number too big for a pgid would wrap round to.
    let pgid = v
        .get_u64("pgid")
        .and_then(|n| i32::try_from(n).ok())
        .filter(|&n| n > 1);
    match (pgid, v.get_u64("start")) {
        (Some(pgid), Some(start)) if keys_ok => Ok(Group { pgid, start }),
        _ => Err(r#"group: {"pgid": a process group past 1, "start": its leader's start}"#.into()),
    }
}

/// FILE's folder and its name there, as state.rs takes them.
fn split(file: &Path) -> Result<(&Path, &str), String> {
    let name = file.file_name().and_then(|n| n.to_str());
    file.parent()
        .zip(name)
        .ok_or_else(|| format!("{}: not a file's path", file.display()))
}

/// FILE's entries; None when it isn't there.
///
/// # Errors
///
/// It is there and isn't the run's user's own 0600 plain file, in a folder
/// only that user can write, or doesn't parse.
pub fn read(file: &Path) -> Result<Option<Vec<Entry>>, String> {
    // autorewritten
    let (dir, name) = split(file)?;
    if !state::check_dir(dir)? {
        return Ok(None);
    }
    let Some(text) = state::read_own(dir, name, MAX)? else {
        return Ok(None);
    };
    match parse(&text) {
        Ok(entries) => Ok(Some(entries)),
        Err(why) => Err(format!("{}: {why}", file.display())),
    }
}

/// FILE holding ENTRIES, written atomically; none: removed.
///
/// # Errors
///
/// Why it couldn't be.  FILE is then as it was, unless it was only the
/// folder's sync that failed.
pub fn write(file: &Path, entries: &[Entry]) -> Result<(), String> {
    // autorewritten
    let (dir, name) = split(file)?;
    if !entries.is_empty() {
        return state::write_file(dir, name, render(entries).as_bytes());
    }
    // remove_file doesn't look at the folder itself, as write_file does.
    if state::check_dir(dir)? {
        state::remove_file(dir, name)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::fs::{self, Permissions};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    const GROUP: Group = Group {
        pgid: 4242,
        start: 99,
    };

    /// NAME's `post`, owed.
    fn owed(name: &str) -> Entry {
        Entry {
            name: name.into(),
            post: Some(vec!["/usr/bin/systemctl".into(), "start".into()]),
            timeout_s: 60,
            run: "20261221-120000".into(),
            group: None,
        }
    }

    /// NAME's `pre`, running, with no `post` to come.
    fn running(name: &str) -> Entry {
        Entry {
            post: None,
            group: Some(GROUP),
            ..owed(name)
        }
    }

    /// The file's text with HOOKS, JSON, as its list.
    fn file_with(hooks: &str) -> String {
        format!(r#"{{"format": "bko-backup-hooks-pending", "schema": 1, "hooks": {hooks}}}"#)
    }

    /// `parse` of a file whose one hook is ENTRY, JSON.
    fn parse_one(entry: &str) -> Result<Entry, String> {
        parse(&file_with(&format!("[{entry}]"))).map(|mut all| all.remove(0))
    }

    /// `parse` of a file whose one hook has GROUP, JSON, for its group.
    fn parse_group(group: &str) -> Result<Option<Group>, String> {
        parse_one(&format!(r#"{{"name": "a", "run": "r", "group": {group}}}"#)).map(|e| e.group)
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    /// The file's path in T, its folder there and safe.
    fn file_in(t: &TempDir) -> PathBuf {
        let dir = t.path().join("backotter");
        fs::create_dir(&dir).unwrap();
        chmod(&dir, 0o700);
        dir.join("hooks-pending")
    }

    #[test]
    fn the_whole_text() {
        // autorewritten
        let both = Entry {
            group: Some(GROUP),
            ..owed("b")
        };
        let entries = [owed("a"), both, running("dump")];
        let text = r#"{
  "format": "bko-backup-hooks-pending",
  "schema": 1,
  "hooks": [
    {
      "name": "a",
      "post": ["/usr/bin/systemctl", "start"],
      "timeout_s": 60,
      "run": "20261221-120000"
    },
    {
      "name": "b",
      "post": ["/usr/bin/systemctl", "start"],
      "timeout_s": 60,
      "run": "20261221-120000",
      "group": {
        "pgid": 4242,
        "start": 99
      }
    },
    {
      "name": "dump",
      "timeout_s": 60,
      "run": "20261221-120000",
      "group": {
        "pgid": 4242,
        "start": 99
      }
    }
  ]
}
"#;
        assert_eq!(render(&entries), text);
        assert_eq!(parse(text).unwrap(), entries);

        assert!(render(&[]).ends_with("\"hooks\": []\n}\n"));
        assert_eq!(parse(&render(&[])).unwrap(), []);
    }

    #[test]
    fn what_an_entry_may_be() {
        // autorewritten
        // No timeout: config.json's default.
        let e = parse_one(r#"{"name": "a", "post": ["sync"], "run": "r"}"#).unwrap();
        assert_eq!(e.timeout_s, 3600);

        // Of a key given twice, the first counts.
        let twice = r#"{"name": "a", "name": "b", "post": ["sync"], "post": 1,
                        "run": "r", "run": "/"}"#;
        assert_eq!(parse_one(twice).unwrap(), e);

        for (pgid, start) in [(2, 0), (i32::MAX, u64::MAX)] {
            let text = format!(r#"{{"start": {start}, "pgid": {pgid}}}"#);
            assert_eq!(parse_group(&text).unwrap(), Some(Group { pgid, start }));
        }
    }

    #[test]
    fn files_refused() {
        // autorewritten
        let not_ours = "not bko-backup-hooks-pending schema 1";
        for (text, why) in [
            (
                "",
                r#"not JSON: ParseError { offset: 0, message: "unexpected end" }"#,
            ),
            ("[]", "not an object"),
            // Before the format: a key of a later schema is named.
            (
                r#"{"format": "x", "more": 1, "z": 1}"#,
                r#"unknown key "more""#,
            ),
            (r#"{"schema": 1, "hooks": []}"#, not_ours),
            (r#"{"format": "x", "schema": 1, "hooks": []}"#, not_ours),
            (
                r#"{"format": "bko-backup-hooks-pending", "hooks": []}"#,
                not_ours,
            ),
            (
                r#"{"format": "bko-backup-hooks-pending", "schema": 2}"#,
                not_ours,
            ),
            (
                r#"{"format": "bko-backup-hooks-pending", "schema": 1}"#,
                "no hooks list",
            ),
            (&file_with("null"), "no hooks list"),
            // One bad entry refuses them all, and the first one is named.
            (
                &file_with(r#"[{"name": "a", "post": ["x"], "run": "r"}, 1, {}]"#),
                "hooks[1]: not an object",
            ),
        ] {
            assert_eq!(parse(text).unwrap_err(), why, "{text}");
        }
    }

    #[test]
    fn entries_refused() {
        // autorewritten
        for (entry, why) in [
            ("[]", "not an object"),
            // Sound in config.json, but not here.
            (r#"{"name": "a", "pre": ["x"]}"#, r#"unknown key "pre""#),
            // The run is judged before the group, and that before the rest.
            (r#"{"group": 1}"#, "no run stamp"),
            (
                r#"{"run": "r", "group": 1}"#,
                r#"group: {"pgid": a process group past 1, "start": its leader's start}"#,
            ),
            (r#"{"post": ["x"], "run": "r"}"#, "no it.name"),
            (
                r#"{"name": "a b", "post": ["x"], "run": "r"}"#,
                r#"it.name "a b": up to 64 of [A-Za-z0-9._-]"#,
            ),
            (
                r#"{"name": "a", "post": [], "run": "r"}"#,
                "it.post: an empty command",
            ),
            (
                r#"{"name": "a", "post": ["bin/x"], "run": "r"}"#,
                r#"it.post[0] "bin/x": an absolute path, or a bare name looked for in the hooks' PATH"#,
            ),
            (
                r#"{"name": "a", "post": ["x"], "run": "r", "timeout_s": 0}"#,
                "it.timeout_s: 0 isn't in 1..=86400",
            ),
            (r#"{"name": "a", "run": "r"}"#, "it: neither pre nor post"),
            // null isn't a post left out, even while the pre runs.
            (
                r#"{"name": "a", "post": null, "run": "r", "group": {"pgid": 2, "start": 1}}"#,
                "it.post: not a list",
            ),
        ] {
            let why = format!("hooks[0]: {why}");
            assert_eq!(parse_one(entry).unwrap_err(), why, "{entry}");
        }
        for run in ["1", r#""""#, r#""a/b""#, r#""a\nb""#, r#""a\u0085b""#] {
            let entry = format!(r#"{{"name": "a", "post": ["x"], "run": {run}}}"#);
            let why = "hooks[0]: no run stamp";
            assert_eq!(parse_one(&entry).unwrap_err(), why, "{entry}");
        }
    }

    /// The next run kills the group as root, so it must be the one written.
    #[test]
    fn groups_refused() {
        // autorewritten
        for group in [
            "null",
            "{}",
            r#"{"pgid": 4242}"#,
            r#"{"start": 99}"#,
            r#"{"pgid": 4242, "start": -1}"#,
            r#"{"pgid": 4242, "start": 99, "more": 1}"#,
            r#"{"pgid": -4242, "start": 99}"#,
            r#"{"pgid": 0, "start": 99}"#,
            r#"{"pgid": 1, "start": 99}"#,
            // i32::MAX + 1, and 2^32 + 2, which cut to 32 bits is 2.
            r#"{"pgid": 2147483648, "start": 99}"#,
            r#"{"pgid": 4294967298, "start": 99}"#,
        ] {
            assert_eq!(
                parse_group(group).unwrap_err(),
                r#"hooks[0]: group: {"pgid": a process group past 1, "start": its leader's start}"#,
                "{group}"
            );
        }
    }

    #[test]
    fn written_read_and_removed() {
        // autorewritten
        let t = TempDir::new("bkob-pending");
        let file = file_in(&t);
        assert_eq!(read(&file).unwrap(), None);

        for entries in [vec![owed("a"), running("b")], vec![owed("a")]] {
            write(&file, &entries).unwrap();
            assert_eq!(read(&file).unwrap(), Some(entries));
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o600);
            // Nothing beside it: its .new was renamed.
            assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        }

        write(&file, &[]).unwrap();
        assert!(!file.exists());
        write(&file, &[]).unwrap();
    }

    #[test]
    fn a_write_replaces_the_file() {
        // autorewritten
        let t = TempDir::new("bkob-pending-replace");
        let file = file_in(&t);
        // A second name for the old file, which must stay as it was: one
        // written in place would be cut short by a kill.
        let old = t.path().join("old");
        write(&file, &[owed("a")]).unwrap();
        fs::hard_link(&file, &old).unwrap();
        write(&file, &[owed("b")]).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), render(&[owed("a")]));
    }

    #[test]
    fn no_folder() {
        // autorewritten
        let t = TempDir::new("bkob-pending-none");
        let dir = t.path().join("gone");
        let file = dir.join("hooks-pending");
        assert_eq!(read(&file).unwrap(), None);
        write(&file, &[]).unwrap();
        assert!(!dir.exists());
        // Made when there is something to hold.
        write(&file, &[owed("a")]).unwrap();
        assert_eq!(read(&file).unwrap(), Some(vec![owed("a")]));
    }

    #[test]
    fn a_file_others_could_write_is_never_run() {
        // autorewritten
        let t = TempDir::new("bkob-pending-bad");
        let file = file_in(&t);
        let dir = file.parent().unwrap();
        write(&file, &[owed("a")]).unwrap();
        chmod(&file, 0o644);
        assert_eq!(
            read(&file).unwrap_err(),
            format!(
                "{} is open to other users (mode 0644): it must be 0600",
                file.display()
            )
        );

        // A link, though to a sound file.
        let sound = t.path().join("sound");
        chmod(&file, 0o600);
        fs::rename(&file, &sound).unwrap();
        symlink(&sound, &file).unwrap();
        assert_eq!(
            read(&file).unwrap_err(),
            format!("{} isn't a plain file", file.display())
        );

        // In an open folder even a file that isn't there is refused, and
        // one that is isn't removed.
        chmod(dir, 0o777);
        let open = format!(
            "{} is open to other users (mode 0777): it must be 0700",
            dir.display()
        );
        assert_eq!(read(&dir.join("none")).unwrap_err(), open);
        assert_eq!(write(&file, &[]).unwrap_err(), open);
        assert_eq!(write(&file, &[owed("a")]).unwrap_err(), open);
        assert!(file.is_symlink());
    }

    #[test]
    fn a_bad_file_is_named() {
        let t = TempDir::new("bkob-pending-named");
        let file = file_in(&t);
        fs::write(&file, "[]").unwrap();
        chmod(&file, 0o600);
        assert_eq!(
            read(&file).unwrap_err(),
            format!("{}: not an object", file.display())
        );
    }

    #[test]
    fn the_biggest_file() {
        // autorewritten
        let t = TempDir::new("bkob-pending-max");
        let file = file_in(&t);
        let mut text = render(&[owed("a")]);
        text.push_str(&" ".repeat((1 << 20) - text.len()));
        fs::write(&file, &text).unwrap();
        chmod(&file, 0o600);
        assert_eq!(read(&file).unwrap(), Some(vec![owed("a")]));

        text.push(' ');
        fs::write(&file, &text).unwrap();
        assert_eq!(
            read(&file).unwrap_err(),
            format!("{} is over 1048576 bytes", file.display())
        );
    }

    #[test]
    fn not_a_file_s_path() {
        for path in [&b"/"[..], b"..", b"", b"/gone/\xff"] {
            let file = Path::new(std::ffi::OsStr::from_bytes(path));
            let why = format!("{}: not a file's path", file.display());
            assert_eq!(read(file).unwrap_err(), why);
            assert_eq!(write(file, &[]).unwrap_err(), why);
            assert_eq!(write(file, &[owed("a")]).unwrap_err(), why);
        }
    }
}
