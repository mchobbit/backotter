//! `/var/lib/backotter/config.json`: what setup recorded and every run
//! follows (docs/design/bko-backup.md: Setup, Hooks, Targets, open
//! questions 5 and 17).  Read strictly: an unknown key, a wrong type or a
//! value out of range is bad config (exit 2), named, never guessed at.
//!
//! ```json
//! {"format": "bko-backup-config", "schema": 1,
//!  "target": {"kind": "local", "uuid": "..."}
//!          | {"kind": "rest", "url": "rest:https://[USER@]HOST[:PORT]/PATH"},
//!  "repository_id": "<64 hex>",
//!  "disks": ["<serial>", ...],
//!  "left_out": [{"uuid": "..."} | {"partuuid": "...", "holds": "ext4 UUID"?}
//!               | {"dataset": "pool/ds"} | {"dataset": "pool", "guid": "..."},
//!               "path": "/srv"?],
//!  "asked_all": true,
//!  "excludes": ["/abs/folder", ...],
//!  "hooks": [{"name", "pre": [ARGV]?, "post": [ARGV]?, "covers": [UNIT]?,
//!             "timeout_s"?, "on_fail": "fail"|"warn"?}],
//!  "keyboard_at_setup": {"layout": L, "variant": V?} | "ssh",
//!  "password_hint": "...",
//!  "recovery_key": true,
//!  "keep": {"daily": 7, "weekly": 5, "monthly": 12, "prune_days": 7},
//!  "room": {"thin_start_pct": 70, "thin_stop_pct": 90, "btrfs_free_pct": 10,
//!           "zfs_free_pct": 10, "quota_left_pct": 10}}
//! ```
//!
//! The keys up to `disks` must be there.  Without the others:
//! `left_out`, `excludes` and `hooks` are empty, `asked_all` and
//! `recovery_key` false, `keep` and `room` the spec's defaults (those shown),
//! `keyboard_at_setup` and `password_hint` not known.  `disks` may not be
//! empty.  A REST login's password is never here: it is in the 0600 file
//! `rest-url` (state.rs).

use bko_holt::json::{Obj, Value};

pub const FORMAT: &str = "bko-backup-config";
pub const SCHEMA: u64 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub target: Target,
    /// The repository's `config` id (`rustic-bko cat config`).
    pub repository_id: String,
    /// The disks recorded, by serial (by kernel name with none of its own):
    /// each run passes one `--only-disk` for each.
    pub disks: Vec<String>,
    /// What setup left out: file systems on other internal disks, and what
    /// is on a recorded one that no backup would have.
    pub left_out: Vec<LeftOut>,
    /// Setup asked about everything on the recorded disks that no backup
    /// has.  False in an earlier bko-backup's config.json, whose setup didn't
    /// ask about all of it: a run stops at it (`old_setup`).
    pub asked_all: bool,
    /// Folders whose contents are left out (the folder kept).
    pub excludes: Vec<String>,
    pub hooks: Vec<Hook>,
    pub keyboard_at_setup: Option<Keyboard>,
    pub password_hint: Option<String>,
    /// Whether setup gave the repository a recovery key (Setup step 8):
    /// the machine's README.txt says so.
    pub recovery_key: bool,
    pub keep: Keep,
    pub room: Room,
}

/// Where the repository is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A local drive, by its file system's UUID.
    Local { uuid: String },
    /// A rest-server URL, without any password.
    Rest { url: String },
}

/// What a left-out entry names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOutId {
    /// A file system, by its UUID (or a LUKS container, an md member, an
    /// LVM physical volume, by its own).
    Uuid(String),
    /// A partition with nothing bko-holt recognises on it, by its PARTUUID.
    Partuuid(String),
    /// What a partition holds (HOLDS: its type and UUID, as setup saw it),
    /// by its PARTUUID: it has no UUID, or one another device has too.
    Held { partuuid: String, holds: String },
    /// A ZFS dataset, by name (it has no file system UUID).
    Dataset(String),
    /// A ZFS pool, by its GUID; its name is for people.
    Pool { name: String, guid: String },
}

/// One thing setup left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub id: LeftOutId,
    /// Where setup saw it mounted, or fstab had it, for the results to say.
    pub path: Option<String>,
}

impl LeftOut {
    /// How it is said: `the file system with UUID U (/srv)`.
    pub fn shown(&self) -> String {
        // autorewritten
        let what = match &self.id {
            LeftOutId::Uuid(u) => format!("the file system with UUID {u}"),
            LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => {
                format!("the partition with PARTUUID {u}")
            }
            LeftOutId::Dataset(d) => format!("ZFS dataset {d}"),
            LeftOutId::Pool { name, .. } => format!("ZFS pool {name}"),
        };
        match &self.path {
            Some(p) => format!("{what} ({p})"),
            None => what,
        }
    }
}

/// Whether a hook whose `pre` failed fails the run (nothing saved), or is
/// only said and the run goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnFail {
    Fail,
    Warn,
}

/// A database hook (docs/design/bko-backup.md, "Hooks").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    pub name: String,
    pub pre: Option<Vec<String>>,
    pub post: Option<Vec<String>>,
    /// The units whose data the hook makes safe to read.
    pub covers: Vec<String>,
    pub timeout_s: u64,
    pub on_fail: OnFail,
}

impl Hook {
    /// As config.json holds it: every key written, but a `pre` or `post` it
    /// doesn't have.
    pub fn to_json(&self) -> Value {
        // autorewritten
        let on_fail = match self.on_fail {
            OnFail::Fail => "fail",
            OnFail::Warn => "warn",
        };
        Obj::new()
            .set("name", self.name.as_str())
            .set_some("pre", self.pre.clone())
            .set_some("post", self.post.clone())
            .set("covers", self.covers.clone())
            .set("timeout_s", self.timeout_s)
            .set("on_fail", on_fail)
            .build()
    }
}

/// A hook's timeout when the config gives none.
pub const HOOK_TIMEOUT_DEFAULT: u64 = 3600;

/// The keyboard the password was typed on at setup (`keyboard.at_setup`),
/// in XKB names only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keyboard {
    Xkb { layout: String, variant: String },
    Ssh,
}

/// The forget policy over checked snapshots (open question 5), and how
/// often `prune` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    pub daily: u64,
    pub weekly: u64,
    pub monthly: u64,
    pub prune_days: u64,
}

impl Default for Keep {
    fn default() -> Self {
        Keep {
            daily: 7,
            weekly: 5,
            monthly: 12,
            prune_days: 7,
        }
    }
}

/// The room margins for snapshots (open question 17), in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub thin_start_pct: u64,
    pub thin_stop_pct: u64,
    pub btrfs_free_pct: u64,
    pub zfs_free_pct: u64,
    pub quota_left_pct: u64,
}

impl Default for Room {
    fn default() -> Self {
        Room {
            thin_start_pct: 70,
            thin_stop_pct: 90,
            btrfs_free_pct: 10,
            zfs_free_pct: 10,
            quota_left_pct: 10,
        }
    }
}

/// The longest password hint kept: one short line.
pub const HINT_MAX: usize = 1024;

impl Config {
    /// TEXT, config.json's contents.
    ///
    /// # Errors
    ///
    /// Why it isn't a config this bko-backup reads.
    pub fn parse(text: &str) -> Result<Self, String> {
        let v = bko_holt::json::parse(text).map_err(|e| format!("not JSON: {e}"))?;
        Self::from_json(&v)
    }

    /// # Errors
    ///
    /// Why V isn't a config this bko-backup reads.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        // autorewritten
        keys(
            v,
            "",
            &[
                "format",
                "schema",
                "target",
                "repository_id",
                "disks",
                "left_out",
                "asked_all",
                "excludes",
                "hooks",
                "keyboard_at_setup",
                "password_hint",
                "recovery_key",
                "keep",
                "room",
            ],
        )?;
        format_and_schema(v)?;
        // Of several mistakes the first one read is the one said, so the
        // order of these lines is part of what a user sees.
        Ok(Config {
            target: target(need(v, "target")?)?,
            repository_id: repository_id(v)?,
            disks: disks(v)?,
            left_out: each(v, "left_out", left_out)?,
            excludes: excludes(v)?,
            hooks: hooks(v)?,
            keyboard_at_setup: v.get("keyboard_at_setup").map(keyboard).transpose()?,
            password_hint: password_hint(v)?,
            asked_all: flag(v, "asked_all")?,
            recovery_key: flag(v, "recovery_key")?,
            keep: v.get("keep").map(keep).transpose()?.unwrap_or_default(),
            room: v.get("room").map(room).transpose()?.unwrap_or_default(),
        })
    }

    /// As config.json holds it: every key written, defaults too, but a
    /// keyboard, hint or path that isn't known.
    pub fn to_json(&self) -> Value {
        // autorewritten
        let left_out: Vec<Value> = self.left_out.iter().map(LeftOut::to_json).collect();
        let hooks: Vec<Value> = self.hooks.iter().map(Hook::to_json).collect();
        let keyboard = self.keyboard_at_setup.as_ref().map(Keyboard::to_json);
        let keep = Obj::new()
            .set("daily", self.keep.daily)
            .set("weekly", self.keep.weekly)
            .set("monthly", self.keep.monthly)
            .set("prune_days", self.keep.prune_days);
        let room = Obj::new()
            .set("thin_start_pct", self.room.thin_start_pct)
            .set("thin_stop_pct", self.room.thin_stop_pct)
            .set("btrfs_free_pct", self.room.btrfs_free_pct)
            .set("zfs_free_pct", self.room.zfs_free_pct)
            .set("quota_left_pct", self.room.quota_left_pct);
        Obj::new()
            .set("format", FORMAT)
            .set("schema", SCHEMA)
            .set("target", self.target.to_json())
            .set("repository_id", self.repository_id.as_str())
            .set("disks", self.disks.clone())
            .set("left_out", left_out)
            .set("asked_all", self.asked_all)
            .set("excludes", self.excludes.clone())
            .set("hooks", hooks)
            .set_some("keyboard_at_setup", keyboard)
            .set_some("password_hint", self.password_hint.as_deref())
            .set("recovery_key", self.recovery_key)
            .set("keep", keep)
            .set("room", room)
            .build()
    }
}

impl Target {
    fn to_json(&self) -> Value {
        match self {
            Target::Local { uuid } => Obj::new().set("kind", "local").set("uuid", uuid),
            Target::Rest { url } => Obj::new().set("kind", "rest").set("url", url),
        }
        .build()
    }
}

impl LeftOut {
    fn to_json(&self) -> Value {
        // autorewritten
        match &self.id {
            LeftOutId::Uuid(uuid) => Obj::new().set("uuid", uuid),
            LeftOutId::Partuuid(partuuid) => Obj::new().set("partuuid", partuuid),
            LeftOutId::Held { partuuid, holds } => {
                Obj::new().set("partuuid", partuuid).set("holds", holds)
            }
            LeftOutId::Dataset(name) => Obj::new().set("dataset", name),
            LeftOutId::Pool { name, guid } => Obj::new().set("dataset", name).set("guid", guid),
        }
        .set_some("path", self.path.as_deref())
        .build()
    }
}

impl Keyboard {
    fn to_json(&self) -> Value {
        match self {
            Keyboard::Ssh => "ssh".into(),
            Keyboard::Xkb { layout, variant } => Obj::new()
                .set("layout", layout)
                .set("variant", variant)
                .build(),
        }
    }
}

fn format_and_schema(v: &Value) -> Result<(), String> {
    if v.get_str("format") != Some(FORMAT) {
        return Err(format!("format isn't {FORMAT:?}"));
    }
    match v.get_u64("schema") {
        Some(SCHEMA) => Ok(()),
        Some(n) => Err(format!("schema {n}: this bko-backup reads schema {SCHEMA}")),
        None => Err("no schema".into()),
    }
}

fn repository_id(v: &Value) -> Result<String, String> {
    let id = string(v, "repository_id", "")?;
    let ok = id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !ok {
        return Err(format!("repository_id {id:?}: 64 lowercase hex digits"));
    }
    Ok(id)
}

fn disks(v: &Value) -> Result<Vec<String>, String> {
    let disks = strings(need(v, "disks")?, "disks")?;
    if disks.is_empty() {
        return Err("disks: no disk recorded".into());
    }
    unique(&disks, "disks")?;
    Ok(disks)
}

fn excludes(v: &Value) -> Result<Vec<String>, String> {
    // autorewritten
    let Some(list) = v.get("excludes") else {
        return Ok(Vec::new());
    };
    let excludes = strings(list, "excludes")?;
    // Not `exclude_ok`: one with a comma, from an earlier setup, still
    // reads.  A run stops at it and says so.
    for e in &excludes {
        exclude_plain(e)?;
    }
    unique(&excludes, "excludes")?;
    Ok(excludes)
}

fn hooks(v: &Value) -> Result<Vec<Hook>, String> {
    let hooks = each(v, "hooks", hook)?;
    let names: Vec<String> = hooks.iter().map(|h| h.name.clone()).collect();
    unique(&names, "hooks' names")?;
    Ok(hooks)
}

fn password_hint(v: &Value) -> Result<Option<String>, String> {
    if v.get("password_hint").is_none() {
        return Ok(None);
    }
    hint(&string(v, "password_hint", "")?).map(Some)
}

/// V's KEY, true or false; none is false.
fn flag(v: &Value, key: &str) -> Result<bool, String> {
    match v.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key}: not true or false")),
    }
}

/// V's KEY, a list whose entries READ reads, each told its place
/// (`hooks[0]`); none is an empty one.
fn each<T>(
    v: &Value,
    key: &str,
    read: impl Fn(&Value, &str) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    // autorewritten
    list(v, key)?
        .iter()
        .enumerate()
        .map(|(i, entry)| read(entry, &format!("{key}[{i}]")))
        .collect()
}

// AT is where V is in config.json (`hooks[0]`), "" for the whole of it: an
// error says it.  A key whose value is null is there.

/// V is an object with ALLOWED keys only.
fn keys(v: &Value, at: &str, allowed: &[&str]) -> Result<(), String> {
    let at = if at.is_empty() { "config" } else { at };
    let Some(o) = v.as_object() else {
        return Err(format!("{at}: not an object"));
    };
    match o.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{at}: unknown key {k:?}")),
        None => Ok(()),
    }
}

/// How an error names KEY at AT: `keep.daily`, or `disks` at the top.
fn path(at: &str, key: &str) -> String {
    if at.is_empty() {
        key.to_string()
    } else {
        format!("{at}.{key}")
    }
}

/// V's KEY, one of config.json's own, which has to be there.
fn need<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("no {key}"))
}

/// V's KEY: a string, not empty, no control characters.
fn string(v: &Value, key: &str, at: &str) -> Result<String, String> {
    let p = path(at, key);
    match v.get(key) {
        Some(s) => text(s, &p),
        None => Err(format!("no {p}")),
    }
}

/// V itself, which is at AT: a string, as `string` takes one.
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

/// V itself, which is at AT: a list of strings, each as `string` takes one.
fn strings(v: &Value, at: &str) -> Result<Vec<String>, String> {
    let Some(a) = v.as_array() else {
        return Err(format!("{at}: not a list"));
    };
    a.iter()
        .enumerate()
        .map(|(i, s)| text(s, &format!("{at}[{i}]")))
        .collect()
}

/// V's KEY, a list; none is an empty one.
fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match v.get(key) {
        None => Ok(&[]),
        Some(Value::Arr(a)) => Ok(a),
        Some(_) => Err(format!("{key}: not a list")),
    }
}

/// No item is there twice.
fn unique(items: &[String], at: &str) -> Result<(), String> {
    for (i, s) in items.iter().enumerate() {
        if items[..i].contains(s) {
            return Err(format!("{at}: {s:?} twice"));
        }
    }
    Ok(())
}

/// V's KEY: a whole number in RANGE.
fn number(
    v: &Value,
    key: &str,
    at: &str,
    range: std::ops::RangeInclusive<u64>,
) -> Result<u64, String> {
    // autorewritten
    let p = path(at, key);
    let Some(n) = v.get(key) else {
        return Err(format!("no {p}"));
    };
    let Some(n) = n.as_u64() else {
        return Err(format!("{p}: not a whole number"));
    };
    if !range.contains(&n) {
        return Err(format!("{p}: {n} isn't in {range:?}"));
    }
    Ok(n)
}

fn target(v: &Value) -> Result<Target, String> {
    // autorewritten
    const AT: &str = "target";
    // The kind first: which keys there may be depends on it.
    match string(v, "kind", AT)?.as_str() {
        "local" => {
            keys(v, AT, &["kind", "uuid"])?;
            let uuid = string(v, "uuid", AT)?;
            // ext4's, btrfs's, XFS's UUIDs; FAT's and exFAT's serials.
            let ok = (4..=36).contains(&uuid.len())
                && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
            if !ok {
                return Err(format!("{AT}.uuid {uuid:?}: not a file system UUID"));
            }
            Ok(Target::Local { uuid })
        }
        "rest" => {
            keys(v, AT, &["kind", "url"])?;
            let url = string(v, "url", AT)?;
            rest_url_ok(&url, false).map_err(|e| format!("{AT}.url: {e}"))?;
            Ok(Target::Rest { url })
        }
        kind => Err(format!("{AT}.kind {kind:?}: local or rest")),
    }
}

/// Whether URL is a rest-server URL, `rest:http[s]://[USER[:PASSWORD]@]
/// HOST[:PORT]/PATH`, PATH not empty; a password only when `PASSWORD_OK`
/// (the 0600 `rest-url` file's copy, never config.json's).  The address's
/// own form is bko-holt's `--repo-file`'s (`repofile::rest_address`).
///
/// # Errors
///
/// What is wrong with it (never quoting a password).
pub fn rest_url_ok(url: &str, password_ok: bool) -> Result<(), String> {
    // autorewritten
    let a = bko_holt::repofile::rest_address(url)?;
    let has_password = a.login.is_some_and(|l| l.contains(':'));
    if has_password && !password_ok {
        return Err("a password in it: give the URL with the login's name only (setup asks for its password, kept in the 0600 file rest-url)".into());
    }
    if a.path.trim_matches('/').is_empty() {
        return Err("no path: the URL names the machine's own repository".into());
    }
    Ok(())
}

/// The longest address bko-rescue takes, in bytes (its `cap::LINE`).
const RESCUE_URL_MAX: usize = 256;

/// Whether bko-rescue can open the repository at URL, one `rest_url_ok`
/// takes: its `place` (rescue/src/app/repo.rs) takes fewer, and a machine
/// whose repository it can't open can't be chosen on the stick.  Setup
/// alone asks: runs go on with an address an earlier setup took.
///
/// # Errors
///
/// What bko-rescue refuses in it.
pub fn rescue_opens(url: &str) -> Result<(), String> {
    // autorewritten
    let a = bko_holt::repofile::rest_address(url)?;
    // ':' is an IPv6 address's.
    let host_ok = !a.host.is_empty()
        && !a.host.starts_with('-')
        && a.host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:_".contains(&b));
    if !host_ok {
        return Err("the rescue stick opens only a server whose name is ASCII letters, digits, '.', '-' and '_': give its xn-- form, or its IP address".into());
    }
    let port_ok = |p: &str| p.parse::<u16>().is_ok_and(|n| n > 0);
    if !a.port.is_none_or(port_ok) {
        return Err("a port that isn't from 1 to 65535".into());
    }
    let len = url.len();
    if len > RESCUE_URL_MAX {
        return Err(format!(
            "{len} bytes long: the rescue stick opens an address of at most {RESCUE_URL_MAX}"
        ));
    }
    Ok(())
}

fn left_out(v: &Value, at: &str) -> Result<LeftOut, String> {
    // autorewritten
    keys(
        v,
        at,
        &["uuid", "partuuid", "holds", "dataset", "guid", "path"],
    )?;
    let has = |key: &str| v.get(key).is_some();
    let required = |key: &str| string(v, key, at);
    let optional = |key: &str| has(key).then(|| required(key)).transpose();
    let id = match (has("uuid"), has("partuuid"), has("dataset")) {
        (true, false, false) => LeftOutId::Uuid(required("uuid")?),
        (false, true, false) => {
            let partuuid = required("partuuid")?;
            match optional("holds")? {
                Some(holds) => LeftOutId::Held { partuuid, holds },
                None => LeftOutId::Partuuid(partuuid),
            }
        }
        (false, false, true) => {
            let name = required("dataset")?;
            match optional("guid")? {
                Some(guid) => LeftOutId::Pool { name, guid },
                None => LeftOutId::Dataset(name),
            }
        }
        _ => {
            return Err(format!(
                "{at}: a uuid, a partuuid or a dataset, one of them"
            ));
        }
    };
    for (key, of) in [("holds", "partuuid"), ("guid", "dataset")] {
        if has(key) && !has(of) {
            return Err(format!("{at}: {key} without {of}"));
        }
    }
    let path = optional("path")?;
    Ok(LeftOut { id, path })
}

/// An exclude: an absolute folder, not `/`, in plain form (no `.`, `..`,
/// empty component or trailing slash), so it reads the same with T before
/// it (stick-config.md sub-step 7).
///
/// # Errors
///
/// It isn't, said.
fn exclude_plain(e: &str) -> Result<(), String> {
    // autorewritten
    // `/` alone, or one at the end, leaves an empty component.
    let plain = e
        .strip_prefix('/')
        .is_some_and(|rest| rest.split('/').all(|c| !matches!(c, "" | "." | "..")));
    if !plain {
        return Err(format!(
            "excludes: {e:?} isn't an absolute folder in plain form (not /)"
        ));
    }
    Ok(())
}

/// Whether a backup can leave out E: `exclude_plain`, and a path the tag
/// `excluded:E` can hold (rustic-bko splits tags at commas).  Setup takes
/// no other; a run stops at one that an earlier setup took
/// (`State::excludes_ok`).
///
/// # Errors
///
/// It can't, said.
pub fn exclude_ok(e: &str) -> Result<(), String> {
    // autorewritten
    exclude_plain(e)?;
    if e.contains(',') {
        return Err(format!(
            "excludes: {e:?} has a comma in it, which the tag that names a left-out folder can't hold: rename the folder, or leave out one above it"
        ));
    }
    if e.contains(char::is_control) {
        return Err(format!("excludes: a control character in {e:?}"));
    }
    Ok(())
}

/// Whether S holds only ASCII letters, digits and what is in MORE.
fn only(s: &str, more: &[u8]) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
}

/// Whether U is a unit's name as `covers` holds it (`postgresql.service`,
/// `postgresql@16-main.service`, `mariadb`): what systemd allows in one.
pub fn unit_ok(u: &str) -> bool {
    (1..=256).contains(&u.len()) && !u.starts_with(['.', '-']) && only(u, b":_.@\\-")
}

/// One hook as config.json (and an answers file) holds it, at AT.
///
/// # Errors
///
/// Why it isn't one.
pub fn hook(v: &Value, at: &str) -> Result<Hook, String> {
    // autorewritten
    keys(
        v,
        at,
        &["name", "pre", "post", "covers", "timeout_s", "on_fail"],
    )?;
    let name = string(v, "name", at)?;
    if name.len() > 64 || !only(&name, b"._-") {
        return Err(format!("{at}.name {name:?}: up to 64 of [A-Za-z0-9._-]"));
    }

    let (pre, post) = (command(v, "pre", at)?, command(v, "post", at)?);
    if pre.is_none() && post.is_none() {
        return Err(format!("{at}: neither pre nor post"));
    }
    for (key, argv) in [("pre", &pre), ("post", &post)] {
        let Some([exe, ..]) = argv.as_deref() else {
            continue;
        };
        if exe.contains('/') && !exe.starts_with('/') {
            return Err(format!(
                "{}[0] {exe:?}: an absolute path, or a bare name looked for in the hooks' PATH",
                path(at, key)
            ));
        }
    }

    let covers_at = path(at, "covers");
    let covers = v
        .get("covers")
        .map_or(Ok(Vec::new()), |c| strings(c, &covers_at))?;
    if let Some(u) = covers.iter().find(|u| !unit_ok(u)) {
        return Err(format!(
            "{covers_at} {u:?}: a unit's name, up to 256 of [A-Za-z0-9:_.@\\-]"
        ));
    }
    unique(&covers, &covers_at)?;

    let timeout_s = match v.get("timeout_s") {
        None => HOOK_TIMEOUT_DEFAULT,
        Some(_) => number(v, "timeout_s", at, 1..=86400)?,
    };
    let on_fail = match v.get("on_fail") {
        None => OnFail::Fail,
        Some(_) => match string(v, "on_fail", at)?.as_str() {
            "fail" => OnFail::Fail,
            "warn" => OnFail::Warn,
            other => return Err(format!("{at}.on_fail {other:?}: fail or warn")),
        },
    };
    Ok(Hook {
        name,
        pre,
        post,
        covers,
        timeout_s,
        on_fail,
    })
}

/// A hook's KEY, `pre` or `post`: a command and its arguments, if it is there.
fn command(v: &Value, key: &str, at: &str) -> Result<Option<Vec<String>>, String> {
    // autorewritten
    let Some(argv) = v.get(key) else {
        return Ok(None);
    };
    let p = path(at, key);
    let argv = strings(argv, &p)?;
    if argv.is_empty() {
        return Err(format!("{p}: an empty command"));
    }
    Ok(Some(argv))
}

/// `keyboard_at_setup`'s value: `"ssh"` or `{"layout", "variant"}` in XKB
/// names; no variant, or an empty one, is the layout's own.
///
/// # Errors
///
/// It isn't one, said.
pub fn keyboard(v: &Value) -> Result<Keyboard, String> {
    // autorewritten
    // answers.rs puts its own key's name in place of this one in the errors.
    const AT: &str = "keyboard_at_setup";
    if v.as_str() == Some("ssh") {
        return Ok(Keyboard::Ssh);
    }
    keys(v, AT, &["layout", "variant"])
        .map_err(|_| format!("{AT}: \"ssh\" or {{\"layout\", \"variant\"}}"))?;
    let layout = string(v, "layout", AT)?;
    let variant = match v.get("variant") {
        None => String::new(),
        Some(s) if s.as_str() == Some("") => String::new(),
        Some(_) => string(v, "variant", AT)?,
    };
    let xkb = |s: &str| only(s, b"_-()");
    if !xkb(&layout) || !xkb(&variant) {
        return Err(format!("{AT}: {layout:?} {variant:?} aren't XKB names"));
    }
    Ok(Keyboard::Xkb { layout, variant })
}

/// A password hint as config.json keeps it: at most `HINT_MAX` bytes.
///
/// # Errors
///
/// It is longer.
pub fn hint(h: &str) -> Result<String, String> {
    if h.len() > HINT_MAX {
        return Err(format!("password_hint: over {HINT_MAX} bytes"));
    }
    Ok(h.to_string())
}

fn keep(v: &Value) -> Result<Keep, String> {
    const AT: &str = "keep";
    keys(v, AT, &["daily", "weekly", "monthly", "prune_days"])?;
    Ok(Keep {
        daily: number(v, "daily", AT, 0..=3660)?,
        weekly: number(v, "weekly", AT, 0..=520)?,
        monthly: number(v, "monthly", AT, 0..=1200)?,
        prune_days: number(v, "prune_days", AT, 1..=366)?,
    })
}

fn room(v: &Value) -> Result<Room, String> {
    // autorewritten
    const AT: &str = "room";
    keys(
        v,
        AT,
        &[
            "thin_start_pct",
            "thin_stop_pct",
            "btrfs_free_pct",
            "zfs_free_pct",
            "quota_left_pct",
        ],
    )?;
    let percent = |key: &str| number(v, key, AT, 1..=99);
    let room = Room {
        thin_start_pct: percent("thin_start_pct")?,
        thin_stop_pct: percent("thin_stop_pct")?,
        btrfs_free_pct: percent("btrfs_free_pct")?,
        zfs_free_pct: percent("zfs_free_pct")?,
        quota_left_pct: percent("quota_left_pct")?,
    };
    if room.thin_start_pct >= room.thin_stop_pct {
        return Err("room: thin_start_pct must be below thin_stop_pct".into());
    }
    Ok(room)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const REPO_ID: &str =
        "5c1f0d3e9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d";

    pub(crate) fn minimal() -> String {
        format!(
            r#"{{"format": "bko-backup-config", "schema": 1,
                "target": {{"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}},
                "repository_id": "{REPO_ID}", "disks": ["S4EWNX0R123456"]}}"#
        )
    }

    fn full() -> String {
        format!(
            r#"{{"format": "bko-backup-config", "schema": 1,
                "target": {{"kind": "rest", "url": "rest:https://m@backup.lan:8000/0f1e2d3c"}},
                "repository_id": "{REPO_ID}", "disks": ["S1", "QM00001"],
                "left_out": [{{"uuid": "ABCD-1234", "path": "/srv"}}, {{"dataset": "tank/scratch"}},
                             {{"partuuid": "bc000001-03"}}, {{"partuuid": "bc000001-05", "holds": "ext4 e-1"}},
                             {{"dataset": "tank", "guid": "77"}}],
                "asked_all": true,
                "excludes": ["/var/tmp/big", "/home/m/.cache"],
                "hooks": [{{"name": "pg", "pre": ["/usr/bin/pg_dumpall", "-f", "/var/backups/pg.sql"],
                            "covers": ["postgresql.service"], "on_fail": "warn"}},
                          {{"name": "lock", "pre": ["sh", "-c", "touch /run/x"], "post": ["rm", "/run/x"],
                            "timeout_s": 60}}],
                "keyboard_at_setup": {{"layout": "de", "variant": "nodeadkeys"}},
                "password_hint": "the blue notebook",
                "recovery_key": true,
                "keep": {{"daily": 3, "weekly": 2, "monthly": 1, "prune_days": 30}},
                "room": {{"thin_start_pct": 60, "thin_stop_pct": 80, "btrfs_free_pct": 15,
                          "zfs_free_pct": 12, "quota_left_pct": 20}}}}"#
        )
    }

    #[test]
    fn minimal_takes_the_defaults() {
        let c = Config::parse(&minimal()).unwrap();
        assert_eq!(c.keep, Keep::default());
        assert_eq!(c.room, Room::default());
        assert_eq!((c.keep.daily, c.keep.weekly, c.keep.monthly), (7, 5, 12));
        assert_eq!((c.room.thin_start_pct, c.room.thin_stop_pct), (70, 90));
        assert!(c.hooks.is_empty() && c.excludes.is_empty() && c.left_out.is_empty());
        assert_eq!(c.keyboard_at_setup, None);
        assert_eq!(c.password_hint, None);
    }

    #[test]
    fn full_reads_and_round_trips() {
        let c = Config::parse(&full()).unwrap();
        assert_eq!(
            c.target,
            Target::Rest {
                url: "rest:https://m@backup.lan:8000/0f1e2d3c".into()
            }
        );
        assert_eq!(c.left_out[1].id, LeftOutId::Dataset("tank/scratch".into()));
        assert_eq!(c.left_out[0].path.as_deref(), Some("/srv"));
        assert_eq!(c.left_out[2].id, LeftOutId::Partuuid("bc000001-03".into()));
        let holds =
            |l: &LeftOut| matches!(&l.id, LeftOutId::Held { holds, .. } if holds == "ext4 e-1");
        assert!(holds(&c.left_out[3]), "{:?}", c.left_out[3]);
        let guid = |l: &LeftOut| matches!(&l.id, LeftOutId::Pool { guid, .. } if guid == "77");
        assert!(guid(&c.left_out[4]), "{:?}", c.left_out[4]);
        assert_eq!(c.hooks[0].timeout_s, HOOK_TIMEOUT_DEFAULT);
        assert_eq!(c.hooks[0].on_fail, OnFail::Warn);
        assert_eq!(c.hooks[0].post, None);
        assert_eq!(c.hooks[1].on_fail, OnFail::Fail);
        assert_eq!(
            c.keyboard_at_setup,
            Some(Keyboard::Xkb {
                layout: "de".into(),
                variant: "nodeadkeys".into()
            })
        );
        assert_eq!(c.keep.prune_days, 30);
        assert_eq!(c.room.quota_left_pct, 20);
        assert!(c.recovery_key && c.asked_all);
        let m = Config::parse(&minimal()).unwrap();
        assert!(!m.recovery_key && !m.asked_all);
        let again = Config::parse(&c.to_json().pretty()).unwrap();
        assert_eq!(again, c);
        let m = Config::parse(&minimal()).unwrap();
        assert_eq!(Config::parse(&m.to_json().pretty()).unwrap(), m);
    }

    #[test]
    fn ssh_keyboard() {
        let t = minimal().replace(r#""disks""#, r#""keyboard_at_setup": "ssh", "disks""#);
        assert_eq!(
            Config::parse(&t).unwrap().keyboard_at_setup,
            Some(Keyboard::Ssh)
        );
        let t = minimal().replace(
            r#""disks""#,
            r#""keyboard_at_setup": {"layout": "us", "variant": ""}, "disks""#,
        );
        assert_eq!(
            Config::parse(&t).unwrap().keyboard_at_setup,
            Some(Keyboard::Xkb {
                layout: "us".into(),
                variant: String::new()
            })
        );
    }

    // A table of cases, one per line.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn refusals() {
        let m = minimal();
        let with = |extra: &str| m.replace(r#""disks""#, &format!("{extra}, \"disks\""));
        let cases: Vec<(String, &str)> = vec![
            ("[]".into(), "not an object"),
            ("{".into(), "not JSON"),
            (m.replace("bko-backup-config", "bko-store"), "format"),
            (m.replace(r#""schema": 1"#, r#""schema": 2"#), "schema 2"),
            (with(r#""colour": "blue""#), "unknown key \"colour\""),
            (m.replace(REPO_ID, "abc"), "64 lowercase hex"),
            (
                m.replace(REPO_ID, &REPO_ID.to_uppercase()),
                "64 lowercase hex",
            ),
            (m.replace(r#"["S4EWNX0R123456"]"#, "[]"), "no disk recorded"),
            (m.replace(r#"["S4EWNX0R123456"]"#, r#"["a", "a"]"#), "twice"),
            (
                m.replace(r#""kind": "local""#, r#""kind": "sftp""#),
                "local or rest",
            ),
            (
                m.replace("1b2c3d4e-0000-4000-8000-000000000001", "/dev/sdb1"),
                "file system UUID",
            ),
            (
                m.replace(
                    r#"{"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}"#,
                    r#"{"kind": "rest", "url": "rest:https://m:hunter2@h/r"}"#,
                ),
                "a password in it",
            ),
            (
                m.replace(
                    r#"{"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}"#,
                    r#"{"kind": "rest", "url": "rest:https://h/"}"#,
                ),
                "no path",
            ),
            (
                m.replace(
                    r#"{"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}"#,
                    r#"{"kind": "rest", "url": "https://h/r"}"#,
                ),
                "no rest:http",
            ),
            (
                with(r#""left_out": [{"uuid": "a", "dataset": "b"}]"#),
                "one of them",
            ),
            (
                with(r#""left_out": [{"uuid": "a", "partuuid": "b"}]"#),
                "one of them",
            ),
            (with(r#""left_out": [{"path": "/srv"}]"#), "one of them"),
            (
                with(r#""left_out": [{"uuid": "a", "holds": "ext4"}]"#),
                "holds without partuuid",
            ),
            (
                with(r#""left_out": [{"partuuid": "a", "guid": "7"}]"#),
                "guid without dataset",
            ),
            (with(r#""excludes": ["var/tmp"]"#), "plain form"),
            (with(r#""excludes": ["/"]"#), "plain form"),
            (with(r#""excludes": ["/var/../etc"]"#), "plain form"),
            (with(r#""excludes": ["/var/tmp/"]"#), "plain form"),
            (with(r#""excludes": ["/a", "/a"]"#), "twice"),
            (with(r#""hooks": [{"name": "x"}]"#), "neither pre nor post"),
            (
                with(r#""hooks": [{"name": "x", "pre": []}]"#),
                "empty command",
            ),
            (
                with(r#""hooks": [{"name": "a b", "pre": ["true"]}]"#),
                "[A-Za-z0-9._-]",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "on_fail": "ignore"}]"#),
                "fail or warn",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "timeout_s": 0}]"#),
                "isn't in",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "shell": true}]"#),
                "unknown key",
            ),
            (
                with(
                    r#""hooks": [{"name": "x", "pre": ["true"]}, {"name": "x", "post": ["true"]}]"#,
                ),
                "twice",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["bin/dump"]}]"#),
                "an absolute path, or a bare name",
            ),
            (
                with(r#""hooks": [{"name": "x", "post": ["./undo"]}]"#),
                "hooks[0].post[0]",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "covers": ["pg sql"]}]"#),
                "a unit's name",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "covers": ["-x"]}]"#),
                "a unit's name",
            ),
            (
                with(r#""hooks": [{"name": "x", "pre": ["true"], "covers": ["a", "a"]}]"#),
                "twice",
            ),
            (with(r#""keyboard_at_setup": "console""#), "\"ssh\" or"),
            (
                with(r#""keyboard_at_setup": {"layout": "de latin1"}"#),
                "XKB names",
            ),
            (
                with(r#""password_hint": "two\nlines""#),
                "control character",
            ),
            (
                with(&format!(
                    r#""password_hint": "{}""#,
                    "x".repeat(HINT_MAX + 1)
                )),
                "over 1024",
            ),
            (with(r#""recovery_key": "yes""#), "not true or false"),
            (with(r#""asked_all": 1"#), "asked_all: not true or false"),
            (with(r#""keep": {"daily": 7}"#), "no keep.weekly"),
            (
                with(r#""keep": {"daily": -1, "weekly": 1, "monthly": 1, "prune_days": 7}"#),
                "whole number",
            ),
            (
                with(
                    r#""room": {"thin_start_pct": 90, "thin_stop_pct": 70, "btrfs_free_pct": 10, "zfs_free_pct": 10, "quota_left_pct": 10}"#,
                ),
                "below thin_stop_pct",
            ),
            (
                with(
                    r#""room": {"thin_start_pct": 70, "thin_stop_pct": 100, "btrfs_free_pct": 10, "zfs_free_pct": 10, "quota_left_pct": 10}"#,
                ),
                "isn't in 1..=99",
            ),
        ];
        for (text, why) in cases {
            let e = Config::parse(&text).expect_err(&text);
            assert!(e.contains(why), "{e} (wanted {why}) for {text}");
        }
    }

    /// What setup takes is what step 9 can give rustic-bko.
    #[test]
    fn excludes_a_backup_can_name() {
        use std::path::Path;
        // As a run gives it: the glob, and the tag `excluded:E`.
        let given = |e: &str| {
            let (globs, tags) =
                crate::run::excludes(&[e.to_string()], Path::new("/c"), Path::new("/none"), &[]);
            crate::rustic::Backup {
                tree: "/t".into(),
                host: "h".into(),
                tags,
                globs,
                add_files: Vec::new(),
            }
            .args()
            .is_ok()
        };
        for (e, why) in [
            ("/srv/Smith, John", "has a comma in it"),
            ("/a,b/c", "has a comma in it"),
            ("/srv/x\u{1b}[D", "a control character in"),
            ("/srv/a\tb", "a control character in"),
            ("/srv/\u{85}", "a control character in"),
            ("/srv/", "plain form"),
            ("srv", "plain form"),
            ("/", "plain form"),
        ] {
            let r = exclude_ok(e).expect_err(e);
            assert!(r.contains(why) && !r.contains(char::is_control), "{r}");
            assert!(!given(e), "{e:?}");
        }
        for e in [
            "/srv/Smith John",
            "/srv/a ",
            "/srv/-x",
            "/srv/Gr\u{f6}\u{df}e",
            "/srv/[a]*{b}!\\?",
            "/srv/a=b:c;d'\"",
        ] {
            assert_eq!(exclude_ok(e), Ok(()), "{e:?}");
            assert!(given(e), "{e:?}");
        }
        // config.json's from a setup that took a comma is still read.
        let t = minimal().replace(r#""disks""#, r#""excludes": ["/srv/Smith, John"], "disks""#);
        assert_eq!(Config::parse(&t).unwrap().excludes, ["/srv/Smith, John"]);
    }

    #[test]
    fn rest_urls() {
        for ok in [
            "rest:http://h/r",
            "rest:https://h:8000/a/b",
            "rest:https://user@[::1]:8000/r/",
        ] {
            assert_eq!(rest_url_ok(ok, false), Ok(()), "{ok}");
        }
        assert!(rest_url_ok("rest:https://u:p%40ss@h/r", true).is_ok());
        let e = rest_url_ok("rest:https://u:secret@h/r", false).unwrap_err();
        assert!(!e.contains("secret"), "{e}");
        for bad in [
            "rest:https://@h/r",
            "rest:https:///r",
            "rest:https://h/ r",
            "rest:https://:p@h/r",
            // A password's raw '/', '?', '#' or '@' (the URL would name
            // another host, and the password would show).
            "rest:http://u:pa/ss@nas/m",
            "rest:http://u:pa?ss@nas/m",
            "rest:http://u:pa#ss@nas/m",
            "rest:http://u:a@b@nas/r",
            "rest:http://u:p%4@nas/r",
            "rest:http://h:80x/r",
            "rest:http://h:/r",
            "rest:http://[::1/r",
            "rest:http://[::1]x/r",
        ] {
            let e = rest_url_ok(bad, true).unwrap_err();
            assert!(!e.contains("u:") && !e.contains("nas"), "{e}");
        }
        assert!(rest_url_ok("rest:http://u:p%2Fs%3fs!$&'()*+,;=~@nas:8000/m", true).is_ok());
    }
}
