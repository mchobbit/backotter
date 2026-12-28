//! `bko-backup setup --answers FILE` (docs/design/bko-backup.md, "CLI"):
//! setup's answers as a JSON file, for tests and `BackShot1`.  Read strictly,
//! as config.json is: an unknown key, a wrong type or a value out of range
//! is bad arguments (exit 2), named.
//!
//! ```json
//! {"format": "bko-backup-answers", "schema": 1,
//!  "disks": {"record": ["SERIAL" | "vdb" | "/dev/disk/by-id/..."],
//!            "leave_out": ["/srv" | "UUID" | "PARTUUID" | "pool" | "pool/ds"]},
//!  "target": {"kind": "local", "uuid": "...", "holds_data_ok": false}
//!            | {"kind": "rest", "url": "...", "login_password_file": "/root/login"},
//!  "password_file": "/root/pw",
//!  "adopt_empty": false,
//!  "keyboard": {"layout": "de", "variant": "nodeadkeys"} | "ssh",
//!  "password_hint": "...",
//!  "recovery_key": true, "recovery_words_file": "/root/words",
//!  "excludes": ["/var/tmp/big"],
//!  "hooks": [{"name": "pg", "pre": ["/root/dump-pg"]}],
//!  "bundle": "/root/backotter-backup/linux-amd64",
//!  "first_run": false}
//! ```
//!
//! - `disks`: what Setup step 3 asks for each internal disk the system
//!   doesn't need: `record` names disks (serial, kernel name or by-id
//!   link), `leave_out` file systems (mount point, file system UUID, ZFS
//!   pool).  Every such disk must be recorded or have every file system
//!   left out.  `leave_out` also names what is on a recorded disk and in no
//!   backup (a Windows partition, a closed LUKS container, a dataset
//!   nothing mounts), by the UUID, PARTUUID or dataset setup's refusal of
//!   it says.  Every entry must name something, and one of `record` no
//!   more than one disk (exit 2 otherwise).
//! - `target.holds_data_ok`: a local target on an internal disk that the
//!   system mounts or fstab names (its own contents then in no backup) is
//!   taken only when true.
//! - `target.url`: a server that wants a login has its user name in the
//!   URL (`rest:https://USER@HOST/PATH`), never its password:
//!   `target.login_password_file` is then the file whose first line is
//!   that password, as it is (not percent-encoded).  It is kept only in
//!   `/var/lib/backotter/rest-url`.
//! - `password_file`: the repository password, its first line.  Read once
//!   and never written anywhere but `/var/lib/backotter/password`.  It and
//!   `login_password_file` must be root's or the caller's, and closed to
//!   group and others (0600).
//! - `adopt_empty`: an existing repository with no snapshot yet is taken as
//!   this machine's own only when true.
//! - `recovery_key` (default true) needs `recovery_words_file`: a new file
//!   (0600) the 12 words are written to, since no one is there to read and
//!   type them back.  It is the caller's to keep or wipe.
//! - `excludes`: every folder left out: config.json's earlier ones go
//!   unless they are named here too (setup says each that goes).
//! - `hooks`: the hooks, each as config.json holds it (Hooks); the key
//!   left out keeps config.json's earlier ones, an empty list has none.
//!   Setup's examples are only shown, never taken without this.
//! - `bundle`: where the bundle is installed from; by default the folder of
//!   the running bko-backup.
//! - `first_run` (default false): run a backup when setup is done.

use crate::config::{self, Keyboard};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;
use std::path::PathBuf;

pub const FORMAT: &str = "bko-backup-answers";
pub const SCHEMA: u64 = 1;

/// The largest answers file read.
const MAX: u64 = 1 << 20;

/// Where the repository goes, as answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetAnswer {
    Local {
        uuid: String,
        /// A file system of an internal disk, mounted or in fstab, is taken
        /// as the target although its own contents are then in no backup.
        holds_data_ok: bool,
    },
    Rest {
        url: String,
        /// From an answers file: where the password of URL's login is.
        login_password_file: Option<PathBuf>,
    },
}

/// What the file says, each key as the module doc has it.  These have no
/// default and must be there: `format`, `schema`, `target`, `password_file`,
/// `keyboard`, and `recovery_words_file` unless `recovery_key` is false.
/// Any other top-level key has its default when left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answers {
    pub record: Vec<String>,
    pub leave_out: Vec<String>,
    pub target: TargetAnswer,
    pub password_file: PathBuf,
    pub adopt_empty: bool,
    pub keyboard: Keyboard,
    pub password_hint: Option<String>,
    pub recovery_key: bool,
    pub recovery_words_file: Option<PathBuf>,
    pub excludes: Vec<String>,
    /// The hooks, as config.json holds them; None (no key): config.json's
    /// earlier ones are kept.
    pub hooks: Option<Vec<config::Hook>>,
    pub bundle: Option<PathBuf>,
    pub first_run: bool,
}

fn bad(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, "bad_answers", text)
}

// AT is where V is in the file (`disks.record[0]`): an error says it.
// A key whose value is null is there: only one left out has its default.

/// V is an object with ALLOWED keys only.
fn keys(v: &Value, at: &str, allowed: &[&str]) -> Result<(), String> {
    let Some(o) = v.as_object() else {
        return Err(format!("{at}: not an object"));
    };
    match o.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{at}: unknown key {k:?}")),
        None => Ok(()),
    }
}

/// V: a string, not empty, no control characters.  Taken as it is: spaces
/// around it stay.
fn text(v: &Value, at: &str) -> Result<String, String> {
    // autorewritten
    let Some(s) = v.as_str() else {
        return Err(format!("{at}: not a string"));
    };
    if s.is_empty() {
        return Err(format!("{at}: empty"));
    }
    if s.contains(char::is_control) {
        return Err(format!("{at}: a control character in {s:?}"));
    }
    Ok(s.to_string())
}

/// V: a list of strings, each as `text` takes it and there once.  No V (its
/// key left out) is an empty list.
fn strings(v: Option<&Value>, at: &str) -> Result<Vec<String>, String> {
    // autorewritten
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Some(items) = v.as_array() else {
        return Err(format!("{at}: not a list"));
    };
    let out = items
        .iter()
        .enumerate()
        .map(|(i, item)| text(item, &format!("{at}[{i}]")))
        .collect::<Result<Vec<_>, _>>()?;
    for (i, s) in out.iter().enumerate() {
        if out[..i].contains(s) {
            return Err(format!("{at}: {s:?} twice"));
        }
    }
    Ok(out)
}

/// V's KEY: true or false, DEFAULT when left out.
fn flag(v: &Value, key: &str, default: bool) -> Result<bool, String> {
    match v.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key}: not true or false")),
    }
}

/// V's KEY: an absolute path, None when left out.
fn path(v: &Value, key: &str) -> Result<Option<PathBuf>, String> {
    let Some(p) = v.get(key) else {
        return Ok(None);
    };
    let p = text(p, key)?;
    if !p.starts_with('/') {
        return Err(format!("{key}: {p:?} isn't an absolute path"));
    }
    Ok(Some(p.into()))
}

impl Answers {
    /// The answers in TEXT.
    ///
    /// # Errors
    ///
    /// Exit 2, naming what is wrong.
    pub fn parse(text_: &str) -> Result<Self, Stop> {
        let v = bko_holt::json::parse(text_).map_err(|e| bad(format!("not JSON: {e:?}")))?;
        Self::from_json(&v).map_err(|e| bad(format!("the answers: {e}")))
    }

    /// The answers in FILE.
    ///
    /// # Errors
    ///
    /// Exit 2: it can't be read, or isn't answers.
    pub fn read(file: &std::path::Path) -> Result<Self, Stop> {
        // autoreviewed: original kept
        use std::io::Read;
        use std::os::unix::fs::MetadataExt;
        let mut t = String::new();
        let f = std::fs::File::open(file).map_err(|e| bad(format!("{}: {e}", file.display())))?;
        // What it says runs as root (its hooks), or gets the whole system
        // (its target): only root, or the user setup runs as, may write it.
        let m = f
            .metadata()
            .map_err(|e| bad(format!("{}: {e}", file.display())))?;
        let me = bko_holt::sys::euid();
        if m.uid() != 0 && m.uid() != me {
            return Err(bad(format!(
                "{} belongs to user {}: answers are taken only from root's own file",
                file.display(),
                m.uid()
            )));
        }
        if m.mode() & 0o022 != 0 {
            return Err(bad(format!(
                "{} can be written by others than its owner (mode {:04o}): answers are taken only from a file only root can change",
                file.display(),
                m.mode() & 0o7777
            )));
        }
        f.take(MAX + 1)
            .read_to_string(&mut t)
            .map_err(|e| bad(format!("{}: {e}", file.display())))?;
        if t.len() as u64 > MAX {
            return Err(bad(format!("{}: over {MAX} bytes", file.display())));
        }
        Self::parse(&t).map_err(|s| bad(format!("{}: {}", file.display(), s.text)))
    }

    #[allow(clippy::too_many_lines, reason = "the answers, key by key")]
    fn from_json(v: &Value) -> Result<Self, String> {
        // autoreviewed: original kept
        keys(
            v,
            "answers",
            &[
                "format",
                "schema",
                "disks",
                "target",
                "password_file",
                "adopt_empty",
                "keyboard",
                "password_hint",
                "recovery_key",
                "recovery_words_file",
                "excludes",
                "hooks",
                "bundle",
                "first_run",
            ],
        )?;
        if v.get_str("format") != Some(FORMAT) {
            return Err(format!("format isn't {FORMAT:?}"));
        }
        match v.get("schema").and_then(Value::as_u64) {
            Some(SCHEMA) => {}
            Some(n) => return Err(format!("schema {n}: this bko-backup reads schema {SCHEMA}")),
            None => return Err("no schema".into()),
        }
        let (record, leave_out) = match v.get("disks") {
            None => (Vec::new(), Vec::new()),
            Some(d) => {
                keys(d, "disks", &["record", "leave_out"])?;
                (
                    strings(d.get("record"), "disks.record")?,
                    strings(d.get("leave_out"), "disks.leave_out")?,
                )
            }
        };
        let t = v.get("target").ok_or("no target")?;
        let kind = text(t.get("kind").unwrap_or(&Value::Null), "target.kind")?;
        let target = match kind.as_str() {
            "local" => {
                keys(t, "target", &["kind", "uuid", "holds_data_ok"])?;
                TargetAnswer::Local {
                    uuid: text(t.get("uuid").unwrap_or(&Value::Null), "target.uuid")?,
                    holds_data_ok: flag(t, "holds_data_ok", false)
                        .map_err(|e| format!("target.{e}"))?,
                }
            }
            "rest" => {
                keys(t, "target", &["kind", "url", "login_password_file"])?;
                let url = text(t.get("url").unwrap_or(&Value::Null), "target.url")?;
                let login_password_file =
                    path(t, "login_password_file").map_err(|e| format!("target.{e}"))?;
                // Not quoted: a URL given wrongly may hold a password.
                match (crate::state::has_login(&url), &login_password_file) {
                    (true, None) => {
                        return Err(
                            "target.url has a login but there is no target.login_password_file"
                                .into(),
                        );
                    }
                    (false, Some(_)) => {
                        return Err("target.login_password_file, but target.url has no login (USER@ before the host)".into());
                    }
                    _ => {}
                }
                TargetAnswer::Rest {
                    url,
                    login_password_file,
                }
            }
            k => return Err(format!("target.kind {k:?}: local or rest")),
        };
        let password_file = path(v, "password_file")?.ok_or("no password_file")?;
        let keyboard = config::keyboard(v.get("keyboard").ok_or("no keyboard")?)
            .map_err(|e| e.replace("keyboard_at_setup", "keyboard"))?;
        let password_hint = match v.get("password_hint") {
            None => None,
            Some(h) => Some(config::hint(&text(h, "password_hint")?)?),
        };
        let recovery_key = flag(v, "recovery_key", true)?;
        let recovery_words_file = path(v, "recovery_words_file")?;
        if recovery_key && recovery_words_file.is_none() {
            return Err(
                "recovery_key without recovery_words_file: the words must go somewhere to be kept"
                    .into(),
            );
        }
        if !recovery_key && recovery_words_file.is_some() {
            return Err("recovery_words_file without recovery_key".into());
        }
        let excludes = strings(v.get("excludes"), "excludes")?;
        for e in &excludes {
            config::exclude_ok(e)?;
        }
        let hooks = match v.get("hooks") {
            None => None,
            Some(h) => {
                let list = h.as_array().ok_or("hooks: not a list")?;
                let hooks = list
                    .iter()
                    .enumerate()
                    .map(|(i, k)| config::hook(k, &format!("hooks[{i}]")))
                    .collect::<Result<Vec<_>, _>>()?;
                for (i, k) in hooks.iter().enumerate() {
                    if hooks[..i].iter().any(|x| x.name == k.name) {
                        return Err(format!("hooks' names: {:?} twice", k.name));
                    }
                }
                Some(hooks)
            }
        };
        Ok(Answers {
            record,
            leave_out,
            target,
            password_file,
            adopt_empty: flag(v, "adopt_empty", false)?,
            keyboard,
            password_hint,
            recovery_key,
            recovery_words_file,
            excludes,
            hooks,
            bundle: path(v, "bundle")?,
            first_run: flag(v, "first_run", false)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";

    /// The fewest keys there may be.
    const MINIMAL: [&str; 6] = [
        r#""format": "bko-backup-answers""#,
        r#""schema": 1"#,
        r#""target": {"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}"#,
        r#""password_file": "/root/pw""#,
        r#""keyboard": "ssh""#,
        r#""recovery_key": false"#,
    ];

    fn minimal() -> String {
        format!("{{{}}}", MINIMAL.join(", "))
    }

    /// The minimal answers with the keys in MORE before them.  Of a key
    /// that is there twice the first counts, so MORE's do.
    fn with(more: &str) -> String {
        format!("{{{more}, {}}}", MINIMAL.join(", "))
    }

    /// `with`, but KEY isn't there.
    fn without(key: &str, more: &str) -> String {
        let quoted = format!("{key:?}");
        let mut members = MINIMAL.to_vec();
        members.retain(|m| !m.starts_with(&quoted));
        assert_eq!(members.len(), MINIMAL.len() - 1, "{key}");
        members.insert(0, more);
        format!("{{{}}}", members.join(", "))
    }

    /// The answers in TEXT, which are good.
    #[track_caller]
    fn taken(text: &str) -> Answers {
        Answers::parse(text).unwrap_or_else(|e| panic!("{e:?} for {text}"))
    }

    /// TEXT is refused, and what is said is ERROR.
    #[track_caller]
    fn refused(text: &str, error: &str) {
        let e = Answers::parse(text).expect_err(text);
        assert_eq!(e, bad_answers(&format!("the answers: {error}")), "{text}");
    }

    fn bad_answers(text: &str) -> Stop {
        Stop::new(Exit::Usage, "bad_answers", text)
    }

    #[test]
    fn minimal_answers() {
        // autorewritten
        assert_eq!(
            taken(&minimal()),
            Answers {
                record: Vec::new(),
                leave_out: Vec::new(),
                target: TargetAnswer::Local {
                    uuid: UUID.into(),
                    holds_data_ok: false,
                },
                password_file: "/root/pw".into(),
                adopt_empty: false,
                keyboard: Keyboard::Ssh,
                password_hint: None,
                recovery_key: false,
                recovery_words_file: None,
                excludes: Vec::new(),
                hooks: None,
                bundle: None,
                first_run: false,
            }
        );
    }

    /// Every key but `recovery_key`, which is true by default.
    #[test]
    fn full_answers() {
        // autorewritten
        let text = r#"{"format": "bko-backup-answers", "schema": 1,
            "disks": {"record": ["S1"], "leave_out": ["/srv", "tank"]},
            "target": {"kind": "rest", "url": "rest:http://nas:8000/abc"},
            "password_file": "/root/pw", "adopt_empty": true,
            "keyboard": {"layout": "de", "variant": "nodeadkeys"},
            "password_hint": "the blue notebook",
            "recovery_words_file": "/root/words",
            "excludes": ["/var/tmp/big", "/srv"], "hooks": [],
            "bundle": "/root/b/linux-amd64", "first_run": true}"#;
        assert_eq!(
            taken(text),
            Answers {
                record: vec!["S1".into()],
                leave_out: vec!["/srv".into(), "tank".into()],
                target: TargetAnswer::Rest {
                    url: "rest:http://nas:8000/abc".into(),
                    login_password_file: None,
                },
                password_file: "/root/pw".into(),
                adopt_empty: true,
                keyboard: Keyboard::Xkb {
                    layout: "de".into(),
                    variant: "nodeadkeys".into(),
                },
                password_hint: Some("the blue notebook".into()),
                recovery_key: true,
                recovery_words_file: Some("/root/words".into()),
                excludes: vec!["/var/tmp/big".into(), "/srv".into()],
                hooks: Some(Vec::new()),
                bundle: Some("/root/b/linux-amd64".into()),
                first_run: true,
            }
        );
    }

    #[test]
    fn hooks_given() {
        // autorewritten
        let hooks = r#""hooks": [
            {"name": "pg", "pre": ["sh", "-c", "pg_dumpall > /var/backups/pg.sql"],
             "covers": ["postgresql.service"]},
            {"name": "lock", "pre": ["/usr/local/sbin/hold"], "post": ["/usr/local/sbin/release"],
             "timeout_s": 60, "on_fail": "warn"}]"#;
        assert_eq!(
            taken(&with(hooks)).hooks.unwrap(),
            [
                config::Hook {
                    name: "pg".into(),
                    pre: Some(vec![
                        "sh".into(),
                        "-c".into(),
                        "pg_dumpall > /var/backups/pg.sql".into()
                    ]),
                    post: None,
                    covers: vec!["postgresql.service".into()],
                    timeout_s: config::HOOK_TIMEOUT_DEFAULT,
                    on_fail: config::OnFail::Fail,
                },
                config::Hook {
                    name: "lock".into(),
                    pre: Some(vec!["/usr/local/sbin/hold".into()]),
                    post: Some(vec!["/usr/local/sbin/release".into()]),
                    covers: Vec::new(),
                    timeout_s: 60,
                    on_fail: config::OnFail::Warn,
                },
            ]
        );
    }

    /// Nothing is trimmed or tidied, and `/` is a path too.
    #[test]
    fn values_are_kept_as_they_are() {
        // autorewritten
        let a = taken(&with(
            r#""disks": {"record": [" a ", "a"]}, "password_hint": " h ",
               "password_file": "/root//x/../pw/ ", "bundle": "/""#,
        ));
        assert_eq!(a.record, [" a ", "a"]);
        assert_eq!(a.password_hint.as_deref(), Some(" h "));
        // As text: two paths that differ in a `//` are equal.
        assert_eq!(a.password_file.to_str(), Some("/root//x/../pw/ "));
        assert_eq!(a.bundle, Some("/".into()));
    }

    #[test]
    fn of_a_key_twice_the_first_counts() {
        let a = taken(&with(r#""first_run": true, "first_run": "yes""#));
        assert!(a.first_run);
    }

    #[test]
    fn a_target_that_holds_data() {
        // autorewritten
        for ok in [true, false] {
            let target = format!(
                r#""target": {{"kind": "local", "uuid": "{UUID}", "holds_data_ok": {ok}}}"#
            );
            assert_eq!(
                taken(&with(&target)).target,
                TargetAnswer::Local {
                    uuid: UUID.into(),
                    holds_data_ok: ok,
                }
            );
        }
    }

    /// A rest-server's login: its name in the URL, its password in a file,
    /// both or neither.  An error about them doesn't quote the URL: it may
    /// hold a password.
    #[test]
    fn rest_logins() {
        // autorewritten
        let rest = |more: &str| with(&format!(r#""target": {{"kind": "rest", "url": {more}}}"#));
        assert_eq!(
            taken(&rest(
                r#""rest:https://m@nas/abc", "login_password_file": "/root/l""#
            ))
            .target,
            TargetAnswer::Rest {
                url: "rest:https://m@nas/abc".into(),
                login_password_file: Some("/root/l".into()),
            }
        );
        refused(
            &rest(r#""rest:https://m:secret@nas/abc""#),
            "target.url has a login but there is no target.login_password_file",
        );
        refused(
            &rest(r#""rest:https://nas/abc", "login_password_file": "/root/l""#),
            "target.login_password_file, but target.url has no login (USER@ before the host)",
        );
        refused(
            &rest(r#""rest:https://m@nas/abc", "login_password_file": "l""#),
            r#"target.login_password_file: "l" isn't an absolute path"#,
        );
    }

    #[test]
    fn not_json() {
        assert_eq!(
            Answers::parse("{").unwrap_err(),
            bad_answers(r#"not JSON: ParseError { offset: 1, message: "expected a key" }"#)
        );
    }

    #[test]
    fn refusals_of_the_whole() {
        // autorewritten
        refused("[]", "answers: not an object");
        for (more, error) in [
            (
                r#""colour": 1, "size": 1"#,
                r#"answers: unknown key "colour""#,
            ),
            (r#""format": "x""#, r#"format isn't "bko-backup-answers""#),
            (r#""schema": 0"#, "schema 0: this bko-backup reads schema 1"),
            (r#""schema": 2"#, "schema 2: this bko-backup reads schema 1"),
            (
                r#""schema": 18446744073709551615"#,
                "schema 18446744073709551615: this bko-backup reads schema 1",
            ),
            (r#""schema": -1"#, "no schema"),
            (r#""schema": 1.0"#, "no schema"),
            (r#""schema": "1""#, "no schema"),
        ] {
            refused(&with(more), error);
        }
    }

    /// A key that has to be there and isn't.  Each case has a mistake in the
    /// key read next as well, and that isn't the one said.
    #[test]
    fn keys_left_out() {
        // autorewritten
        for (key, more, error) in [
            (
                "format",
                r#""schema": 2"#,
                r#"format isn't "bko-backup-answers""#,
            ),
            ("schema", r#""disks": 1"#, "no schema"),
            ("target", r#""password_file": 1"#, "no target"),
            ("password_file", r#""keyboard": 1"#, "no password_file"),
            ("keyboard", r#""password_hint": 1"#, "no keyboard"),
            (
                "recovery_key",
                r#""excludes": 1"#,
                "recovery_key without recovery_words_file: the words must go somewhere to be kept",
            ),
        ] {
            refused(&without(key, more), error);
        }
    }

    #[test]
    fn refusals_in_disks() {
        // autorewritten
        for (disks, error) in [
            ("null", "disks: not an object"),
            (
                r#"{"record": 1, "skip": []}"#,
                r#"disks: unknown key "skip""#,
            ),
            (
                r#"{"leave_out": 1, "record": 1}"#,
                "disks.record: not a list",
            ),
            (r#"{"record": null}"#, "disks.record: not a list"),
            (r#"{"record": ["a", "a"]}"#, r#"disks.record: "a" twice"#),
            // The first that comes again, not the first that is repeated.
            (
                r#"{"record": ["a", "b", "b", "a"]}"#,
                r#"disks.record: "b" twice"#,
            ),
            (
                r#"{"record": ["a", "a", 1]}"#,
                "disks.record[2]: not a string",
            ),
            (r#"{"leave_out": [""]}"#, "disks.leave_out[0]: empty"),
        ] {
            refused(&with(&format!(r#""disks": {disks}"#)), error);
        }
    }

    #[test]
    fn refusals_in_target() {
        // autorewritten
        for (target, error) in [
            ("1", "target.kind: not a string"),
            (r#"{"disk": 1}"#, "target.kind: not a string"),
            (
                r#"{"kind": "sftp", "disk": 1}"#,
                r#"target.kind "sftp": local or rest"#,
            ),
            (
                r#"{"kind": "local", "url": "u"}"#,
                r#"target: unknown key "url""#,
            ),
            (
                r#"{"kind": "local", "holds_data_ok": 1}"#,
                "target.uuid: not a string",
            ),
            (
                r#"{"kind": "local", "uuid": "u", "holds_data_ok": 1}"#,
                "target.holds_data_ok: not true or false",
            ),
            (
                r#"{"kind": "rest", "uuid": "u"}"#,
                r#"target: unknown key "uuid""#,
            ),
            (
                r#"{"kind": "rest", "login_password_file": 1}"#,
                "target.url: not a string",
            ),
            (
                r#"{"kind": "rest", "url": "u", "login_password_file": null}"#,
                "target.login_password_file: not a string",
            ),
        ] {
            refused(&with(&format!(r#""target": {target}"#)), error);
        }
    }

    #[test]
    fn refusals_of_the_other_keys() {
        // autorewritten
        let long = "x".repeat(1025);
        for (more, error) in [
            (
                r#""password_file": "pw""#,
                r#"password_file: "pw" isn't an absolute path"#,
            ),
            (r#""password_file": """#, "password_file: empty"),
            (
                r#""keyboard": "console""#,
                r#"keyboard: "ssh" or {"layout", "variant"}"#,
            ),
            (r#""keyboard": {}"#, "no keyboard.layout"),
            (
                r#""password_hint": "a\nb""#,
                r#"password_hint: a control character in "a\nb""#,
            ),
            // Past ASCII there are control characters too.
            (
                r#""password_hint": "\u0085""#,
                r#"password_hint: a control character in "\u{85}""#,
            ),
            (
                &format!(r#""password_hint": "{long}""#),
                "password_hint: over 1024 bytes",
            ),
            (
                r#""recovery_key": true"#,
                "recovery_key without recovery_words_file: the words must go somewhere to be kept",
            ),
            (
                r#""recovery_words_file": "/w""#,
                "recovery_words_file without recovery_key",
            ),
            (
                r#""excludes": ["/ok", "/a/"]"#,
                r#"excludes: "/a/" isn't an absolute folder in plain form (not /)"#,
            ),
            (r#""excludes": ["/a/", "/a/"]"#, r#"excludes: "/a/" twice"#),
            (
                r#""excludes": ["/a, b"]"#,
                r#"excludes: "/a, b" has a comma in it, which the tag that names a left-out folder can't hold: rename the folder, or leave out one above it"#,
            ),
            (
                r#""excludes": ["/a\u001b[D"]"#,
                r#"excludes[0]: a control character in "/a\u{1b}[D""#,
            ),
            (r#""hooks": {"name": "pg"}"#, "hooks: not a list"),
            (
                r#""hooks": [{"name": "pg"}]"#,
                "hooks[0]: neither pre nor post",
            ),
            (
                r#""hooks": [{"name": "a", "pre": ["x"]}, {"name": "b", "pre": ["x"]},
                             {"name": "b", "pre": ["y"]}, {"name": "a", "pre": ["y"]}]"#,
                r#"hooks' names: "b" twice"#,
            ),
            (
                r#""hooks": [{"name": "a", "pre": ["x"]}, {"name": "a", "pre": ["x"]}, 1]"#,
                "hooks[2]: not an object",
            ),
        ] {
            refused(&with(more), error);
        }
    }

    /// Null is a value, and a wrong one: no key takes its default for it.
    #[test]
    fn null_is_not_a_key_left_out() {
        // autorewritten
        for (key, error) in [
            ("schema", "no schema"),
            ("password_file", "password_file: not a string"),
            ("keyboard", r#"keyboard: "ssh" or {"layout", "variant"}"#),
            ("password_hint", "password_hint: not a string"),
            ("recovery_key", "recovery_key: not true or false"),
            ("recovery_words_file", "recovery_words_file: not a string"),
            ("excludes", "excludes: not a list"),
            ("hooks", "hooks: not a list"),
            ("adopt_empty", "adopt_empty: not true or false"),
            ("bundle", "bundle: not a string"),
            ("first_run", "first_run: not true or false"),
        ] {
            refused(&with(&format!(r#""{key}": null"#)), error);
        }
    }

    /// Of several mistakes the first one here is said, wherever the keys
    /// are in the file.
    #[test]
    fn the_order_of_mistakes() {
        // autorewritten
        let mistakes = [
            (r#""colour": 1"#, r#"answers: unknown key "colour""#),
            (r#""format": 1"#, r#"format isn't "bko-backup-answers""#),
            (r#""schema": null"#, "no schema"),
            (r#""disks": 1"#, "disks: not an object"),
            (
                r#""target": {"kind": "rest", "url": "rest:http://m@nas/a"}"#,
                "target.url has a login but there is no target.login_password_file",
            ),
            (r#""password_file": 1"#, "password_file: not a string"),
            (
                r#""keyboard": 1"#,
                r#"keyboard: "ssh" or {"layout", "variant"}"#,
            ),
            (r#""password_hint": 1"#, "password_hint: not a string"),
            (r#""recovery_key": 1"#, "recovery_key: not true or false"),
            (
                r#""recovery_words_file": 1"#,
                "recovery_words_file: not a string",
            ),
            (
                r#""excludes": ["/"]"#,
                r#"excludes: "/" isn't an absolute folder in plain form (not /)"#,
            ),
            (r#""hooks": 1"#, "hooks: not a list"),
            (r#""adopt_empty": 1"#, "adopt_empty: not true or false"),
            (r#""bundle": 1"#, "bundle: not a string"),
            (r#""first_run": 1"#, "first_run: not true or false"),
        ];
        for (i, (_, error)) in mistakes.iter().enumerate() {
            // This one and all that are read after it, the last one first.
            let more: Vec<&str> = mistakes[i..].iter().rev().map(|(key, _)| *key).collect();
            refused(&with(&more.join(", ")), error);
        }
    }

    /// An answers file in DIR with TEXT in it, that only its owner may write.
    fn answers_file(dir: &TempDir, text: impl AsRef<[u8]>) -> PathBuf {
        let file = dir.path().join("answers.json");
        std::fs::write(&file, text).unwrap();
        set_mode(&file, 0o644);
        file
    }

    fn set_mode(file: &Path, mode: u32) {
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// FILE is refused, and what is said is its name and then ERROR.
    #[track_caller]
    fn file_refused(file: &Path, error: &str) {
        let e = Answers::read(file).unwrap_err();
        assert_eq!(e, bad_answers(&format!("{}{error}", file.display())));
    }

    #[test]
    fn a_file_is_read() {
        // autorewritten
        let dir = TempDir::new("bkob-answers-read");
        let file = answers_file(&dir, minimal());
        assert_eq!(Answers::read(&file).unwrap(), taken(&minimal()));
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(Answers::read(&link).unwrap(), taken(&minimal()));

        answers_file(&dir, "[]");
        file_refused(&file, ": the answers: answers: not an object");
        answers_file(&dir, "{");
        file_refused(
            &file,
            r#": not JSON: ParseError { offset: 1, message: "expected a key" }"#,
        );
    }

    #[test]
    fn a_file_that_cannot_be_read() {
        let dir = TempDir::new("bkob-answers-none");
        file_refused(
            &dir.path().join("none"),
            ": No such file or directory (os error 2)",
        );
        file_refused(dir.path(), ": Is a directory (os error 21)");
    }

    #[test]
    fn a_file_others_can_write_is_refused() {
        // autorewritten
        let dir = TempDir::new("bkob-answers-mode");
        // Not answers either: its mode is looked at first.
        let file = answers_file(&dir, "[]");
        for (mode, shown) in [(0o664, "0664"), (0o646, "0646"), (0o4662, "4662")] {
            set_mode(&file, mode);
            file_refused(
                &file,
                &format!(
                    " can be written by others than its owner (mode {shown}): answers are taken only from a file only root can change"
                ),
            );
        }
    }

    /// Only root can give a file away: without root nothing is tested.
    #[test]
    fn a_file_of_another_user_is_refused() {
        // autorewritten
        if bko_holt::sys::euid() != 0 {
            return;
        }
        let dir = TempDir::new("bkob-answers-owner");
        let file = answers_file(&dir, minimal());
        std::os::unix::fs::chown(&file, Some(1234), None).unwrap();
        // The owner is said first, also where others may write it.
        for mode in [0o600, 0o666] {
            set_mode(&file, mode);
            file_refused(
                &file,
                " belongs to user 1234: answers are taken only from root's own file",
            );
        }
    }

    #[test]
    fn the_largest_file() {
        // autorewritten
        const MAX: usize = 1 << 20;
        let dir = TempDir::new("bkob-answers-size");
        let mut text = minimal().into_bytes();
        text.resize(MAX, b' ');
        let file = answers_file(&dir, &text);
        assert!(Answers::read(&file).is_ok());

        // What comes after the first byte too many isn't read.
        text.extend(b" \xff");
        answers_file(&dir, &text);
        file_refused(&file, ": over 1048576 bytes");

        // That byte alone isn't a character, which is said first.
        text.truncate(MAX);
        text.extend("é".bytes());
        answers_file(&dir, &text);
        file_refused(&file, ": stream did not contain valid UTF-8");
    }
}
