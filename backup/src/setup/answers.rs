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

/// What the file says, each key as the module doc has it; one left out has
/// its default.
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

    fn minimal() -> &'static str {
        r#"{"format": "bko-backup-answers", "schema": 1,
            "target": {"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"},
            "password_file": "/root/pw", "keyboard": "ssh", "recovery_key": false}"#
    }

    #[test]
    fn a_file_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-answers-mode");
        let f = t.path().join("answers.json");
        std::fs::write(&f, minimal()).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Answers::read(&f).is_ok());
        for mode in [0o664, 0o646] {
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
            let e = Answers::read(&f).unwrap_err();
            assert_eq!(e.exit, Exit::Usage, "{e:?}");
            assert!(e.text.contains("can be written by others"), "{e:?}");
        }
    }

    #[test]
    fn minimal_answers() {
        let a = Answers::parse(minimal()).unwrap();
        assert_eq!(a.keyboard, Keyboard::Ssh);
        assert!(a.record.is_empty() && a.leave_out.is_empty() && a.excludes.is_empty());
        assert!(!a.recovery_key && !a.first_run && !a.adopt_empty);
        assert_eq!(a.password_file, PathBuf::from("/root/pw"));
        assert_eq!(a.bundle, None);
        assert_eq!(a.hooks, None);
    }

    #[test]
    fn hooks_given() {
        let a = Answers::parse(&minimal().replace(
            r#""keyboard""#,
            r#""hooks": [{"name": "pg", "pre": ["sh", "-c", "pg_dumpall > /var/backups/pg.sql"],
                           "covers": ["postgresql.service"]},
                          {"name": "lock", "pre": ["/usr/local/sbin/hold"], "post": ["/usr/local/sbin/release"],
                           "timeout_s": 60, "on_fail": "warn"}],
                "keyboard""#,
        ))
        .unwrap();
        let h = a.hooks.unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].covers, ["postgresql.service"]);
        assert_eq!(h[1].on_fail, config::OnFail::Warn);
        assert_eq!(
            Answers::parse(&minimal().replace(r#""keyboard""#, r#""hooks": [], "keyboard""#))
                .unwrap()
                .hooks,
            Some(Vec::new())
        );
    }

    #[test]
    fn full_answers() {
        let a = Answers::parse(
            r#"{"format": "bko-backup-answers", "schema": 1,
                "disks": {"record": ["S1"], "leave_out": ["/srv", "tank"]},
                "target": {"kind": "rest", "url": "rest:http://nas:8000/abc"},
                "password_file": "/root/pw", "adopt_empty": true,
                "keyboard": {"layout": "de", "variant": "nodeadkeys"},
                "password_hint": "the blue notebook",
                "recovery_words_file": "/root/words",
                "excludes": ["/var/tmp/big"], "hooks": [],
                "bundle": "/root/b/linux-amd64", "first_run": true}"#,
        )
        .unwrap();
        assert_eq!(a.record, ["S1"]);
        assert_eq!(a.leave_out, ["/srv", "tank"]);
        assert_eq!(
            a.target,
            TargetAnswer::Rest {
                url: "rest:http://nas:8000/abc".into(),
                login_password_file: None,
            }
        );
        assert!(a.recovery_key && a.first_run && a.adopt_empty);
        assert_eq!(
            a.keyboard,
            Keyboard::Xkb {
                layout: "de".into(),
                variant: "nodeadkeys".into()
            }
        );
        assert_eq!(a.password_hint.as_deref(), Some("the blue notebook"));
    }

    /// A rest-server's login: its name in the URL, its password in a file,
    /// both or neither.
    #[test]
    fn rest_logins() {
        let m = minimal();
        let rest = |url: &str| {
            m.replace(
                r#""kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001""#,
                &format!(r#""kind": "rest", "url": {url}"#),
            )
        };
        let a = Answers::parse(&rest(
            r#""rest:https://m@nas/abc", "login_password_file": "/root/l""#,
        ))
        .unwrap();
        assert_eq!(
            a.target,
            TargetAnswer::Rest {
                url: "rest:https://m@nas/abc".into(),
                login_password_file: Some("/root/l".into()),
            }
        );
        for (bad, why) in [
            (
                rest(r#""rest:https://m@nas/abc""#),
                "no target.login_password_file",
            ),
            (
                rest(r#""rest:https://nas/abc", "login_password_file": "/root/l""#),
                "no login",
            ),
            (
                rest(r#""rest:https://m@nas/abc", "login_password_file": "l""#),
                "target.login_password_file",
            ),
        ] {
            let e = Answers::parse(&bad).unwrap_err();
            assert!(e.text.contains(why), "{e:?}");
        }
    }

    #[test]
    fn refusals() {
        let m = minimal();
        let cases: Vec<(String, &str)> = vec![
            ("[]".into(), "not an object"),
            (m.replace("bko-backup-answers", "x"), "format"),
            (m.replace(r#""schema": 1"#, r#""schema": 2"#), "schema 2"),
            (
                m.replace(r#""keyboard""#, r#""colour": 1, "keyboard""#),
                "unknown key",
            ),
            (
                m.replace(r#""keyboard": "ssh""#, r#""keyboard": "console""#),
                "\"ssh\" or",
            ),
            (
                m.replace(r#""recovery_key": false"#, r#""recovery_key": true"#),
                "recovery_words_file",
            ),
            (
                m.replace(
                    r#""recovery_key": false"#,
                    r#""recovery_key": false, "recovery_words_file": "/w""#,
                ),
                "without recovery_key",
            ),
            (
                m.replace(r#", "recovery_key": false"#, ""),
                "recovery_words_file",
            ),
            (m.replace("/root/pw", "pw"), "absolute"),
            (
                m.replace(r#""keyboard""#, r#""excludes": ["/a/"], "keyboard""#),
                "plain form",
            ),
            (
                m.replace(r#""keyboard""#, r#""excludes": ["/a, b"], "keyboard""#),
                "comma",
            ),
            (
                m.replace(r#""keyboard""#, r#""excludes": ["/a\u001b[D"], "keyboard""#),
                "control character",
            ),
            (
                m.replace(r#""keyboard""#, r#""hooks": [{"name": "pg"}], "keyboard""#),
                "neither pre nor post",
            ),
            (
                m.replace(r#""keyboard""#, r#""hooks": {"name": "pg"}, "keyboard""#),
                "hooks: not a list",
            ),
            (
                m.replace(
                    r#""keyboard""#,
                    r#""hooks": [{"name": "a", "pre": ["true"]}, {"name": "a", "pre": ["false"]}], "keyboard""#,
                ),
                "twice",
            ),
            (
                m.replace(r#""kind": "local""#, r#""kind": "sftp""#),
                "local or rest",
            ),
            (
                m.replace(
                    r#""keyboard""#,
                    r#""disks": {"record": ["a", "a"]}, "keyboard""#,
                ),
                "twice",
            ),
            (
                m.replace(r#""keyboard""#, r#""disks": {"skip": []}, "keyboard""#),
                "unknown key",
            ),
            (
                m.replace(r#""keyboard""#, r#""first_run": "yes", "keyboard""#),
                "not true or false",
            ),
            (
                m.replace(r#""keyboard""#, r#""password_hint": "a\nb", "keyboard""#),
                "control character",
            ),
        ];
        for (t, why) in cases {
            let e = Answers::parse(&t).expect_err(&t);
            assert_eq!(e.exit, Exit::Usage);
            assert!(e.text.contains(why), "{} (wanted {why}) for {t}", e.text);
        }
    }
}
