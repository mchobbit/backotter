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
        // DECISION(keep-policy): 7 daily, 5 weekly and 12 monthly backups are kept, with a prune
        // every 7 days (config.json's keep). Alternative: other numbers, or keep all.
        // User, 2026-12-14.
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
        // DECISION(snapshot-room-margins): with less room than this, no snapshot is made and the
        // files are read live (config.json's room). Alternative: other numbers, or a snapshot all
        // the same. User, 2026-12-14.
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

    /// Every key, every kind of left-out entry, and no default, as
    /// `to_json` writes them.
    fn full() -> String {
        // autorewritten
        let text = r#"{
  "format": "bko-backup-config",
  "schema": 1,
  "target": {
    "kind": "rest",
    "url": "rest:https://m@backup.lan:8000/0f1e2d3c"
  },
  "repository_id": "REPO_ID",
  "disks": ["S1", "QM00001"],
  "left_out": [
    {
      "uuid": "ABCD-1234",
      "path": "/srv"
    },
    {
      "dataset": "tank/scratch"
    },
    {
      "partuuid": "bc000001-03"
    },
    {
      "partuuid": "bc000001-05",
      "holds": "ext4 e-1"
    },
    {
      "dataset": "tank",
      "guid": "77"
    }
  ],
  "asked_all": true,
  "excludes": ["/var/tmp/big", "/home/m/.cache"],
  "hooks": [
    {
      "name": "pg",
      "pre": ["/usr/bin/pg_dumpall", "-f", "/var/backups/pg.sql"],
      "covers": ["postgresql.service"],
      "timeout_s": 3600,
      "on_fail": "warn"
    },
    {
      "name": "lock",
      "pre": ["sh", "-c", "touch /run/x"],
      "post": ["rm", "/run/x"],
      "covers": [],
      "timeout_s": 60,
      "on_fail": "fail"
    }
  ],
  "keyboard_at_setup": {
    "layout": "de",
    "variant": "nodeadkeys"
  },
  "password_hint": "the blue notebook",
  "recovery_key": true,
  "keep": {
    "daily": 3,
    "weekly": 2,
    "monthly": 1,
    "prune_days": 30
  },
  "room": {
    "thin_start_pct": 60,
    "thin_stop_pct": 80,
    "btrfs_free_pct": 15,
    "zfs_free_pct": 12,
    "quota_left_pct": 20
  }
}
"#;
        text.replace("REPO_ID", REPO_ID)
    }

    fn full_config() -> Config {
        // autorewritten
        let left_out = |id, path: Option<&str>| LeftOut {
            id,
            path: path.map(Into::into),
        };
        Config {
            target: Target::Rest {
                url: "rest:https://m@backup.lan:8000/0f1e2d3c".into(),
            },
            repository_id: REPO_ID.into(),
            disks: words(&["S1", "QM00001"]),
            left_out: vec![
                left_out(LeftOutId::Uuid("ABCD-1234".into()), Some("/srv")),
                left_out(LeftOutId::Dataset("tank/scratch".into()), None),
                left_out(LeftOutId::Partuuid("bc000001-03".into()), None),
                left_out(
                    LeftOutId::Held {
                        partuuid: "bc000001-05".into(),
                        holds: "ext4 e-1".into(),
                    },
                    None,
                ),
                left_out(
                    LeftOutId::Pool {
                        name: "tank".into(),
                        guid: "77".into(),
                    },
                    None,
                ),
            ],
            asked_all: true,
            excludes: words(&["/var/tmp/big", "/home/m/.cache"]),
            hooks: vec![
                Hook {
                    name: "pg".into(),
                    pre: Some(words(&["/usr/bin/pg_dumpall", "-f", "/var/backups/pg.sql"])),
                    post: None,
                    covers: words(&["postgresql.service"]),
                    timeout_s: 3600,
                    on_fail: OnFail::Warn,
                },
                Hook {
                    name: "lock".into(),
                    pre: Some(words(&["sh", "-c", "touch /run/x"])),
                    post: Some(words(&["rm", "/run/x"])),
                    covers: Vec::new(),
                    timeout_s: 60,
                    on_fail: OnFail::Fail,
                },
            ],
            keyboard_at_setup: Some(Keyboard::Xkb {
                layout: "de".into(),
                variant: "nodeadkeys".into(),
            }),
            password_hint: Some("the blue notebook".into()),
            recovery_key: true,
            keep: Keep {
                daily: 3,
                weekly: 2,
                monthly: 1,
                prune_days: 30,
            },
            room: Room {
                thin_start_pct: 60,
                thin_stop_pct: 80,
                btrfs_free_pct: 15,
                zfs_free_pct: 12,
                quota_left_pct: 20,
            },
        }
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// `minimal`, with KEYS (`"disks": [], "keep": 1`) added, or in the
    /// place of its own.
    fn read_with(keys: &str) -> Result<Config, String> {
        let mut config = json(&minimal());
        for (key, v) in json(&format!("{{{keys}}}")).as_object().unwrap() {
            config.put(key, v.clone());
        }
        Config::from_json(&config)
    }

    /// TABLE's lines, `INPUT => ERROR`: READ refuses each input with just
    /// that error.
    fn refused<T: std::fmt::Debug>(read: impl Fn(&str) -> Result<T, String>, table: &str) {
        for (input, error) in lines(table) {
            assert_eq!(read(input).expect_err(input), error, "{input}");
        }
    }

    fn lines(table: &str) -> impl Iterator<Item = (&str, &str)> {
        let lines = table.lines().map(str::trim).filter(|l| !l.is_empty());
        lines.map(|l| {
            l.split_once(" => ")
                .unwrap_or_else(|| panic!("no => in {l}"))
        })
    }

    /// Of several mistakes, the one read first is the one said.  TABLE's
    /// lines, `WRONG | RIGHT => ERROR`, are in the order READ reads: it gets
    /// an object with all of them wrong, then with the first one right, and
    /// so on.  The object's own order is the opposite, and must not matter.
    fn first_mistake_wins<T: std::fmt::Debug>(
        read: impl Fn(&Value) -> Result<T, String>,
        table: &str,
    ) {
        // autorewritten
        let steps: Vec<(&str, &str, &str)> = lines(table)
            .map(|(keys, error)| {
                let (wrong, right) = keys.split_once(" |").unwrap();
                (wrong, right.trim(), error)
            })
            .collect();
        for (i, (_, _, error)) in steps.iter().enumerate() {
            let (done, to_come) = steps.split_at(i);
            let wrong = to_come.iter().rev().map(|step| step.0);
            let right = done.iter().rev().map(|step| step.1);
            let keys: Vec<&str> = wrong.chain(right).filter(|k| !k.is_empty()).collect();
            let text = format!("{{{}}}", keys.join(", "));
            assert_eq!(read(&json(&text)).expect_err(&text), *error, "{text}");
        }
    }

    // --- The whole config -----------------------------------------------------

    #[test]
    fn minimal_takes_the_defaults() {
        // autorewritten
        let c = Config::parse(&minimal()).unwrap();
        let want = Config {
            target: Target::Local {
                uuid: "1b2c3d4e-0000-4000-8000-000000000001".into(),
            },
            repository_id: REPO_ID.into(),
            disks: words(&["S4EWNX0R123456"]),
            left_out: Vec::new(),
            asked_all: false,
            excludes: Vec::new(),
            hooks: Vec::new(),
            keyboard_at_setup: None,
            password_hint: None,
            recovery_key: false,
            keep: Keep {
                daily: 7,
                weekly: 5,
                monthly: 12,
                prune_days: 7,
            },
            room: Room {
                thin_start_pct: 70,
                thin_stop_pct: 90,
                btrfs_free_pct: 10,
                zfs_free_pct: 10,
                quota_left_pct: 10,
            },
        };
        assert_eq!(c, want);
        assert_eq!((c.keep, c.room), (Keep::default(), Room::default()));
        assert_eq!(
            read_with(r#""left_out": [], "excludes": [], "hooks": []"#),
            Ok(c)
        );
    }

    #[test]
    fn full_reads_and_writes_byte_for_byte() {
        assert_eq!(Config::parse(&full()).unwrap(), full_config());
        assert_eq!(full_config().to_json().pretty(), full());
    }

    /// Defaults are written out too, and what isn't known is left out.
    #[test]
    fn minimal_writes_its_defaults() {
        // autorewritten
        let c = Config::parse(&minimal()).unwrap();
        let written = c.to_json();
        assert_eq!(
            written.compact(),
            format!(
                r#"{{"format":"bko-backup-config","schema":1,"target":{{"kind":"local","uuid":"1b2c3d4e-0000-4000-8000-000000000001"}},"repository_id":"{REPO_ID}","disks":["S4EWNX0R123456"],"left_out":[],"asked_all":false,"excludes":[],"hooks":[],"recovery_key":false,"keep":{{"daily":7,"weekly":5,"monthly":12,"prune_days":7}},"room":{{"thin_start_pct":70,"thin_stop_pct":90,"btrfs_free_pct":10,"zfs_free_pct":10,"quota_left_pct":10}}}}"#
            )
        );
        assert_eq!(Config::parse(&written.pretty()), Ok(c));
    }

    #[test]
    fn first_mistake_in_a_config_wins() {
        // autorewritten
        first_mistake_wins(
            Config::from_json,
            &r#"
            "colour": 1 | => config: unknown key "colour"
            "format": "x" | "format": "bko-backup-config" => format isn't "bko-backup-config"
            "schema": 0 | "schema": 1 => schema 0: this bko-backup reads schema 1
            "target": 3 | "target": {"kind": "local", "uuid": "ABCD-1234"} => no target.kind
            "repository_id": 1 | "repository_id": "REPO_ID" => repository_id: not a string
            "disks": 1 | "disks": ["a"] => disks: not a list
            "left_out": 1 | => left_out: not a list
            "excludes": 1 | => excludes: not a list
            "hooks": 1 | => hooks: not a list
            "keyboard_at_setup": 1 | => keyboard_at_setup: "ssh" or {"layout", "variant"}
            "password_hint": 1 | => password_hint: not a string
            "asked_all": 1 | => asked_all: not true or false
            "recovery_key": 1 | => recovery_key: not true or false
            "keep": 1 | => keep: not an object
            "room": 1 | => room: not an object
            "#
            .replace("REPO_ID", REPO_ID),
        );
    }

    #[test]
    fn a_config_is_refused_with_the_reason() {
        // autorewritten
        let e = Config::parse("{").unwrap_err();
        let why = bko_holt::json::parse("{").unwrap_err();
        assert_eq!(e, format!("not JSON: {why}"));
        refused(
            Config::parse,
            r#"
            [] => config: not an object
            null => config: not an object
            {"format": 1, "b": 1, "a": 1} => config: unknown key "b"
            {} => format isn't "bko-backup-config"
            {"format": "bko-backup-config"} => no schema
            {"format": "bko-backup-config", "schema": 1} => no target
            "#,
        );
        for key in ["repository_id", "disks"] {
            let without = minimal().replace(key, "room");
            assert_eq!(Config::parse(&without).unwrap_err(), format!("no {key}"));
        }
        // null is a value, not a key left out.
        refused(
            read_with,
            r#"
            "format": "bko-store" => format isn't "bko-backup-config"
            "schema": "1" => no schema
            "schema": 1.0 => no schema
            "schema": 2 => schema 2: this bko-backup reads schema 1
            "repository_id": "abc" => repository_id "abc": 64 lowercase hex digits
            "disks": [] => disks: no disk recorded
            "disks": ["a", 1, ""] => disks[1]: not a string
            "disks": ["a", "a", ""] => disks[2]: empty
            "disks": ["c", "a", "b", "b", "a"] => disks: "b" twice
            "left_out": null => left_out: not a list
            "excludes": null => excludes: not a list
            "excludes": ["x", "/a\tb"] => excludes[1]: a control character in "/a\tb"
            "excludes": ["/a", "/a", "x"] => excludes: "x" isn't an absolute folder in plain form (not /)
            "excludes": ["/a", "/a"] => excludes: "/a" twice
            "hooks": null => hooks: not a list
            "hooks": [{"name": "x", "pre": ["a"]}, {"name": "x"}] => hooks[1]: neither pre nor post
            "hooks": [{"name": "x", "pre": ["a"]}, {"name": "x", "post": ["a"]}] => hooks' names: "x" twice
            "password_hint": null => password_hint: not a string
            "password_hint": "" => password_hint: empty
            "password_hint": "two\nlines" => password_hint: a control character in "two\nlines"
            "asked_all": null => asked_all: not true or false
            "recovery_key": "yes" => recovery_key: not true or false
            "keep": null => keep: not an object
            "keep": {"days": 1} => keep: unknown key "days"
            "room": null => room: not an object
            "room": {"pct": 1} => room: unknown key "pct"
            "#,
        );
        for id in [
            &REPO_ID[1..],
            &format!("{REPO_ID}0"),
            &REPO_ID.to_uppercase(),
            &REPO_ID.replace('f', "g"),
        ] {
            assert_eq!(
                read_with(&format!(r#""repository_id": "{id}""#)).unwrap_err(),
                format!("repository_id {id:?}: 64 lowercase hex digits")
            );
        }
    }

    /// The first of a key given twice counts, and the second isn't looked at.
    #[test]
    fn a_key_twice() {
        let twice = r#""asked_all": true, "schema": 2, "asked_all": 7, "disks""#;
        let c = Config::parse(&minimal().replace(r#""disks""#, twice)).unwrap();
        assert!(c.asked_all);
    }

    // --- The target -------------------------------------------------------------

    #[test]
    fn targets() {
        // autorewritten
        let read = |target: &str| read_with(&format!(r#""target": {target}"#)).map(|c| c.target);
        let local = |uuid: &str| read(&format!(r#"{{"kind": "local", "uuid": "{uuid}"}}"#));
        let longest = "1b2c3d4e-0000-4000-8000-00000000000F";
        for uuid in ["ABCD", "1234-abcd", "----", longest] {
            assert_eq!(local(uuid), Ok(Target::Local { uuid: uuid.into() }));
        }
        for uuid in ["abc", "/dev/sdb1", "ABCG", &format!("{longest}0")] {
            let e = format!("target.uuid {uuid:?}: not a file system UUID");
            assert_eq!(local(uuid), Err(e));
        }
        // The kind is asked for first, then that kind's keys.
        refused(
            read,
            r#"
            "rest" => no target.kind
            {"x": 1} => no target.kind
            {"kind": 1} => target.kind: not a string
            {"x": 1, "kind": "sftp"} => target.kind "sftp": local or rest
            {"kind": "local", "url": "x"} => target: unknown key "url"
            {"kind": "rest", "uuid": "x"} => target: unknown key "uuid"
            {"kind": "local"} => no target.uuid
            {"kind": "rest"} => no target.url
            {"kind": "rest", "url": "https://h/r"} => target.url: no rest:http:// or rest:https:// address
            {"kind": "rest", "url": "rest:https://m:hunter2@h/r"} => target.url: a password in it: give the URL with the login's name only (setup asks for its password, kept in the 0600 file rest-url)
            {"kind": "rest", "url": "rest:https://h/"} => target.url: no path: the URL names the machine's own repository
            "#,
        );
    }

    #[test]
    fn rest_urls() {
        // autorewritten
        for ok in [
            "rest:http://h/r",
            "rest:https://h:8000/a/b",
            "rest:https://user@[::1]:8000/r/",
        ] {
            assert_eq!(rest_url_ok(ok, false), Ok(()), "{ok}");
        }
        for ok in [
            "rest:https://h/r",
            "rest:https://u:p%40ss@h/r",
            "rest:http://u:p%2Fs%3fs!$&'()*+,;=~@nas:8000/m",
        ] {
            assert_eq!(rest_url_ok(ok, true), Ok(()), "{ok}");
        }
        // An empty password is one; and it is said before a missing path.
        for bad in ["rest:https://u:secret@h/r", "rest:https://u:@h//"] {
            let e = rest_url_ok(bad, false).unwrap_err();
            assert!(e.starts_with("a password in it: "), "{e}");
            assert!(!e.contains("secret"), "{e}");
        }
        for bad in ["rest:https://h", "rest:https://u:p@h/", "rest:https://h///"] {
            let e = rest_url_ok(bad, true).unwrap_err();
            assert_eq!(
                e, "no path: the URL names the machine's own repository",
                "{bad}"
            );
        }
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
    }

    #[test]
    fn urls_the_rescue_stick_opens() {
        // autorewritten
        let of_len = |n: usize| {
            let start = "rest:https://h/";
            format!("{start}{}", "r".repeat(n - start.len()))
        };
        for ok in [
            "rest:https://m:pw@Back-up_1.lan:65535/r",
            "rest:http://[fe80::1]:00080/r",
            "rest:http://h:1",
            &of_len(256),
        ] {
            assert_eq!(rescue_opens(ok), Ok(()), "{ok}");
        }
        let host = "the rescue stick opens only a server whose name is ASCII letters, digits, '.', '-' and '_': give its xn-- form, or its IP address";
        let port = "a port that isn't from 1 to 65535";
        let r = "r".repeat(256);
        for (bad, why) in [
            // Wrong in more than one way: the host, the port, then the length.
            (format!("rest:https://b\u{fc}ro:0/{r}"), host),
            (format!("rest:https://h:0/{r}"), port),
            ("rest:https://-h/r".into(), host),
            ("rest:https://[]/r".into(), host),
            ("rest:https://h+1/r".into(), host),
            ("rest:https://h:00000/r".into(), port),
            ("rest:https://h:65536/r".into(), port),
            (
                of_len(257),
                "257 bytes long: the rescue stick opens an address of at most 256",
            ),
            (
                format!("https://h/{r}"),
                "no rest:http:// or rest:https:// address",
            ),
        ] {
            assert_eq!(rescue_opens(&bad).unwrap_err(), why, "{bad}");
        }
    }

    // --- What is left out -------------------------------------------------------

    #[test]
    fn left_out_as_said() {
        // autorewritten
        let said: Vec<String> = full_config().left_out.iter().map(LeftOut::shown).collect();
        assert_eq!(
            said,
            [
                "the file system with UUID ABCD-1234 (/srv)",
                "ZFS dataset tank/scratch",
                "the partition with PARTUUID bc000001-03",
                "the partition with PARTUUID bc000001-05",
                "ZFS pool tank",
            ]
        );
    }

    #[test]
    fn left_out_entries_refused() {
        // autorewritten
        refused(
            |entry| read_with(&format!(r#""left_out": [{entry}]"#)),
            r#"
            1 => left_out[0]: not an object
            {"disk": "a"} => left_out[0]: unknown key "disk"
            {} => left_out[0]: a uuid, a partuuid or a dataset, one of them
            {"path": 1, "holds": 1} => left_out[0]: a uuid, a partuuid or a dataset, one of them
            {"uuid": 1, "dataset": 1} => left_out[0]: a uuid, a partuuid or a dataset, one of them
            {"uuid": 1, "partuuid": 1} => left_out[0]: a uuid, a partuuid or a dataset, one of them
            {"partuuid": 1, "dataset": 1} => left_out[0]: a uuid, a partuuid or a dataset, one of them
            {"uuid": null, "holds": 1} => left_out[0].uuid: not a string
            {"partuuid": "", "holds": 1} => left_out[0].partuuid: empty
            {"dataset": "", "guid": 1} => left_out[0].dataset: empty
            {"partuuid": "a", "holds": null, "guid": 1} => left_out[0].holds: not a string
            {"dataset": "a", "guid": "", "holds": 1} => left_out[0].guid: empty
            {"uuid": "a", "guid": 1, "holds": 1, "path": 1} => left_out[0]: holds without partuuid
            {"dataset": "a", "holds": "ext4"} => left_out[0]: holds without partuuid
            {"partuuid": "a", "guid": 1, "path": 1} => left_out[0]: guid without dataset
            {"uuid": "a", "path": ""} => left_out[0].path: empty
            {"uuid": "a"}, 1, {} => left_out[1]: not an object
            "#,
        );
        // The same one twice, and a path that isn't absolute, are let be.
        let twice = r#""left_out": [{"uuid": "a", "path": "b"}, {"uuid": "a", "path": "b"}]"#;
        assert_eq!(read_with(twice).unwrap().left_out.len(), 2);
    }

    /// What setup takes is what step 9 can give rustic-bko.
    #[test]
    fn excludes_a_backup_can_name() {
        // autorewritten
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
        let not_plain = "isn't an absolute folder in plain form (not /)";
        let comma = "has a comma in it, which the tag that names a left-out folder can't hold: rename the folder, or leave out one above it";
        for (e, why) in [
            ("/srv/Smith, John", comma),
            ("/a,b/c", comma),
            ("/a,\t", comma),
            ("/", not_plain),
            ("srv", not_plain),
            ("srv,", not_plain),
            ("/srv/", not_plain),
            ("/srv//a", not_plain),
            ("/./srv", not_plain),
            ("/var/../etc", not_plain),
            ("", not_plain),
            ("\u{f6}/a", not_plain),
        ] {
            assert_eq!(exclude_ok(e), Err(format!("excludes: {e:?} {why}")));
            assert!(!given(e), "{e:?}");
        }
        for e in ["/srv/x\u{1b}[D", "/srv/a\tb", "/srv/\u{85}"] {
            let why = exclude_ok(e).expect_err(e);
            assert_eq!(why, format!("excludes: a control character in {e:?}"));
            assert!(!why.contains(char::is_control), "{why}");
            assert!(!given(e), "{e:?}");
        }
        for e in [
            "/srv/Smith John",
            "/srv/a ",
            "/srv/-x",
            "/srv/...",
            "/srv/Gr\u{f6}\u{df}e",
            "/srv/[a]*{b}!\\?",
            "/srv/a=b:c;d'\"",
        ] {
            assert_eq!(exclude_ok(e), Ok(()), "{e:?}");
            assert!(given(e), "{e:?}");
        }
        // config.json's from a setup that took a comma is still read.
        let c = read_with(r#""excludes": ["/srv/Smith, John"]"#).unwrap();
        assert_eq!(c.excludes, ["/srv/Smith, John"]);
    }

    // --- Hooks, keyboard, hint, keep and room -------------------------------------

    fn hook_at_0(text: &str) -> Result<Hook, String> {
        hook(&json(text), "hooks[0]")
    }

    #[test]
    fn units() {
        // autorewritten
        for ok in [
            "mariadb",
            "postgresql@16-main.service",
            "dev-disk\\x2da:b_c.device",
            &"u".repeat(256),
        ] {
            assert!(unit_ok(ok), "{ok}");
        }
        for bad in ["", ".a", "-x", "pg sql", "a/b", "\u{fc}", &"u".repeat(257)] {
            assert!(!unit_ok(bad), "{bad}");
        }
    }

    #[test]
    fn hooks_take_the_defaults() {
        // autorewritten
        let name = format!(".-_{}", "n".repeat(61));
        assert_eq!(
            hook_at_0(&format!(r#"{{"name": "{name}", "post": ["/a b"]}}"#)),
            Ok(Hook {
                name,
                pre: None,
                post: Some(words(&["/a b"])),
                covers: Vec::new(),
                timeout_s: HOOK_TIMEOUT_DEFAULT,
                on_fail: OnFail::Fail,
            })
        );
        assert_eq!(HOOK_TIMEOUT_DEFAULT, 3600);
        for n in [1, 86400] {
            let h = hook_at_0(&format!(
                r#"{{"name": "x", "pre": ["a"], "timeout_s": {n}}}"#
            ));
            assert_eq!(h.unwrap().timeout_s, n);
        }
    }

    #[test]
    fn first_mistake_in_a_hook_wins() {
        // autorewritten
        first_mistake_wins(
            |v| hook(v, "it"),
            r#"
            "shell": true | => it: unknown key "shell"
            "name": 1 | "name": "x" => it.name: not a string
            "pre": 1 | "pre": ["true"] => it.pre: not a list
            "post": [] | => it.post: an empty command
            "covers": 1 | => it.covers: not a list
            "timeout_s": "1" | => it.timeout_s: not a whole number
            "on_fail": 1 | => it.on_fail: not a string
            "#,
        );
    }

    #[test]
    fn hooks_refused() {
        // autorewritten
        refused(
            hook_at_0,
            r#"
            [] => hooks[0]: not an object
            {"pre": 1} => no hooks[0].name
            {"name": "a b", "pre": 1} => hooks[0].name "a b": up to 64 of [A-Za-z0-9._-]
            {"name": "a+b"} => hooks[0].name "a+b": up to 64 of [A-Za-z0-9._-]
            {"name": "x", "covers": 1} => hooks[0]: neither pre nor post
            {"name": "x", "pre": null} => hooks[0].pre: not a list
            {"name": "x", "pre": ["a/b"], "post": [""]} => hooks[0].post[0]: empty
            {"name": "x", "pre": ["bin/dump"], "post": ["./undo"]} => hooks[0].pre[0] "bin/dump": an absolute path, or a bare name looked for in the hooks' PATH
            {"name": "x", "post": ["./undo"], "covers": 1} => hooks[0].post[0] "./undo": an absolute path, or a bare name looked for in the hooks' PATH
            "#,
        );
        refused(
            |more| hook_at_0(&format!(r#"{{"name": "x", "pre": ["true"], {more}}}"#)),
            r#"
            "covers": ["a", "a", "pg sql"] => hooks[0].covers "pg sql": a unit's name, up to 256 of [A-Za-z0-9:_.@\-]
            "covers": ["-x"] => hooks[0].covers "-x": a unit's name, up to 256 of [A-Za-z0-9:_.@\-]
            "covers": ["a", "a"] => hooks[0].covers: "a" twice
            "timeout_s": 0 => hooks[0].timeout_s: 0 isn't in 1..=86400
            "timeout_s": 86401 => hooks[0].timeout_s: 86401 isn't in 1..=86400
            "timeout_s": null => hooks[0].timeout_s: not a whole number
            "on_fail": "ignore" => hooks[0].on_fail "ignore": fail or warn
            "#,
        );
        let long = "n".repeat(65);
        assert_eq!(
            hook_at_0(&format!(r#"{{"name": "{long}", "pre": ["true"]}}"#)).unwrap_err(),
            format!("hooks[0].name {long:?}: up to 64 of [A-Za-z0-9._-]")
        );
        // With no place given, some errors name the key alone, and some keep
        // the empty place before it.
        refused(
            |text| hook(&json(text), ""),
            r#"
            1 => config: not an object
            {} => no name
            {"name": " "} => .name " ": up to 64 of [A-Za-z0-9._-]
            {"name": "x"} => : neither pre nor post
            {"name": "x", "pre": []} => pre: an empty command
            {"name": "x", "pre": ["a"], "on_fail": "x"} => .on_fail "x": fail or warn
            "#,
        );
    }

    #[test]
    fn keyboards() {
        // autorewritten
        // As config.json holds them, no variant is written as "".
        for (text, layout, variant) in [
            (r#"{"layout": "us"}"#, "us", ""),
            (r#"{"layout": "us", "variant": ""}"#, "us", ""),
            (r#"{"variant": "a_b-c(D)", "layout": "9"}"#, "9", "a_b-c(D)"),
        ] {
            let c = read_with(&format!(r#""keyboard_at_setup": {text}"#)).unwrap();
            let want = Keyboard::Xkb {
                layout: layout.into(),
                variant: variant.into(),
            };
            assert_eq!(c.keyboard_at_setup, Some(want), "{text}");
            let written = c.to_json().get("keyboard_at_setup").map(Value::compact);
            let want = format!(r#"{{"layout":"{layout}","variant":"{variant}"}}"#);
            assert_eq!(written, Some(want));
        }
        let c = read_with(r#""keyboard_at_setup": "ssh""#).unwrap();
        assert_eq!(c.keyboard_at_setup, Some(Keyboard::Ssh));
        assert_eq!(c.to_json().get_str("keyboard_at_setup"), Some("ssh"));
        refused(
            |text| keyboard(&json(text)),
            r#"
            "console" => keyboard_at_setup: "ssh" or {"layout", "variant"}
            "SSH" => keyboard_at_setup: "ssh" or {"layout", "variant"}
            null => keyboard_at_setup: "ssh" or {"layout", "variant"}
            {"layout": "us", "model": "pc105"} => keyboard_at_setup: "ssh" or {"layout", "variant"}
            {"variant": 1} => no keyboard_at_setup.layout
            {"layout": "", "variant": 1} => keyboard_at_setup.layout: empty
            {"layout": "a b", "variant": null} => keyboard_at_setup.variant: not a string
            {"layout": "de latin1"} => keyboard_at_setup: "de latin1" "" aren't XKB names
            {"layout": "us", "variant": "a,b"} => keyboard_at_setup: "us" "a,b" aren't XKB names
            "#,
        );
    }

    /// `hint` asks for the length alone, in bytes; config.json's is a string
    /// checked as the others are, too.
    #[test]
    fn hints() {
        // autorewritten
        assert_eq!(HINT_MAX, 1024);
        let longest = "\u{e9}".repeat(HINT_MAX / 2);
        for ok in ["", "two\nlines", &longest] {
            assert_eq!(hint(ok), Ok(ok.to_string()));
        }
        let long = format!("{longest}x");
        let e = "password_hint: over 1024 bytes";
        assert_eq!(hint(&long).unwrap_err(), e);
        let in_config = read_with(&format!(r#""password_hint": "{long}""#));
        assert_eq!(in_config.unwrap_err(), e);
    }

    #[test]
    fn both_ends_of_keep_and_room() {
        // autorewritten
        const KEEP: &str = r#"{"daily": 1, "weekly": 1, "monthly": 1, "prune_days": 1}"#;
        const ROOM: &str = r#"{"thin_start_pct": 1, "thin_stop_pct": 99, "btrfs_free_pct": 1,
                               "zfs_free_pct": 1, "quota_left_pct": 1}"#;
        for (of, all, key, low, high) in [
            ("keep", KEEP, "daily", 0, 3660),
            ("keep", KEEP, "weekly", 0, 520),
            ("keep", KEEP, "monthly", 0, 1200),
            ("keep", KEEP, "prune_days", 1, 366),
            ("room", ROOM, "thin_start_pct", 1, 99),
            ("room", ROOM, "thin_stop_pct", 1, 99),
            ("room", ROOM, "btrfs_free_pct", 1, 99),
            ("room", ROOM, "zfs_free_pct", 1, 99),
            ("room", ROOM, "quota_left_pct", 1, 99),
        ] {
            let read = |n: &str| {
                let mut v = json(all);
                v.put(key, json(n));
                read_with(&format!("\"{of}\": {}", v.compact()))
            };
            for n in [low, high] {
                match read(&n.to_string()) {
                    Ok(c) => assert_eq!(c.to_json().u64_at(&[of, key]), Some(n)),
                    // In range, but start and stop are the same.
                    Err(e) => assert_eq!(e, "room: thin_start_pct must be below thin_stop_pct"),
                }
            }
            let over = high + 1;
            let e = format!("{of}.{key}: {over} isn't in {low}..={high}");
            assert_eq!(read(&over.to_string()).unwrap_err(), e);
            if low == 1 {
                let e = format!("{of}.{key}: 0 isn't in {low}..={high}");
                assert_eq!(read("0").unwrap_err(), e);
            }
            let mut without = json(all);
            if let Value::Obj(keys) = &mut without {
                keys.retain(|(k, _)| k != key);
            }
            let e = read_with(&format!("\"{of}\": {}", without.compact()));
            assert_eq!(e.unwrap_err(), format!("no {of}.{key}"));
            for not_whole in ["-1", "7.0", "\"7\"", "null", "18446744073709551616"] {
                let e = format!("{of}.{key}: not a whole number");
                assert_eq!(read(not_whole).unwrap_err(), e, "{not_whole}");
            }
        }
    }

    #[test]
    fn first_mistake_in_keep_and_room_wins() {
        // autorewritten
        first_mistake_wins(
            |v| read_with(&format!("\"keep\": {}", v.compact())),
            r#"
            "x": 1 | => keep: unknown key "x"
            "daily": -1 | "daily": 1 => keep.daily: not a whole number
            "weekly": -1 | "weekly": 1 => keep.weekly: not a whole number
            "monthly": -1 | "monthly": 1 => keep.monthly: not a whole number
            "prune_days": -1 | "prune_days": 1 => keep.prune_days: not a whole number
            "#,
        );
        first_mistake_wins(
            |v| read_with(&format!("\"room\": {}", v.compact())),
            r#"
            "x": 1 | => room: unknown key "x"
            "thin_start_pct": -1 | "thin_start_pct": 1 => room.thin_start_pct: not a whole number
            "thin_stop_pct": -1 | "thin_stop_pct": 1 => room.thin_stop_pct: not a whole number
            "btrfs_free_pct": -1 | "btrfs_free_pct": 1 => room.btrfs_free_pct: not a whole number
            "zfs_free_pct": -1 | "zfs_free_pct": 1 => room.zfs_free_pct: not a whole number
            "quota_left_pct": -1 | "quota_left_pct": 1 => room.quota_left_pct: not a whole number
            "#,
        );
        let thin = |start: u64, stop: u64| {
            let mut c = full_config();
            (c.room.thin_start_pct, c.room.thin_stop_pct) = (start, stop);
            Config::from_json(&c.to_json()).map(|c| c.room)
        };
        assert!(thin(70, 71).is_ok());
        for start in [70, 90] {
            let e = "room: thin_start_pct must be below thin_stop_pct";
            assert_eq!(thin(start, 70).unwrap_err(), e);
        }
    }
}
