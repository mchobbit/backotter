//! The tool's state, all in `/var/lib/backotter/` (mode 0700), backed up
//! with the system so a restore brings the setup back (docs/design/
//! bko-backup.md, decision 12):
//!
//! - `install-id`: one line, the install ID (installid.rs);
//! - `config.json`: config.rs;
//! - `password`: the repository password, read by rustic-bko through
//!   `--password-file`; never read here;
//! - `rest-url`: only with a REST login, the URL with its password, for
//!   rustic-bko's `RUSTIC_REPOSITORY` and bko-holt's `--repo-file`;
//! - `sequence`: one line, the last system.json's `sequence`;
//! - `layouts-since`: `{"repository_id", "layouts_since"}`, the time for
//!   that repository alone;
//! - `sticks.json`: each stick written (`stick_id`, `written`, `sequence`);
//! - `setup-made`: only between a setup that made a repository, or added a
//!   recovery key to one, and stopped and the next setup (`SETUP_MADE`);
//! - `lvm-live`: the thin LVs a run stopped at their pool's ceiling, read
//!   live by every run until setup (which removes it) (`LVM_LIVE`);
//! - `damaged`, `read-all`, `read-packs`, `read-share` (run/owed.rs) and
//!   `pruned` (run/forget.rs): Run steps 11, 13 and 14;
//! - `release-seen`: one line, the highest release number `verify-release`
//!   has seen (release/mod.rs), there before setup too.
//!
//! These are the tool's own files: the directory and each file must be
//! the tool's user's and closed to everyone else (0700, 0600); every write
//! is a new file, synced, then renamed over the old one.

use crate::config::{self, Config, Target};
use crate::exit::{Exit, Stop};
use crate::installid::InstallId;
use bko_holt::json::{Obj, Value};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const STATE_DIR: &str = "/var/lib/backotter";
pub const INSTALL_ID: &str = "install-id";
pub const CONFIG: &str = "config.json";
pub const PASSWORD: &str = "password";
pub const REST_URL: &str = "rest-url";
pub const SEQUENCE: &str = "sequence";
pub const LAYOUTS_SINCE: &str = "layouts-since";
pub const STICKS: &str = "sticks.json";
/// While the repository is marked damaged (Run step 13): `{"repository_id",
/// "packs": [whole IDs], "found"}`; runs exit 6 until `check --repair`.
pub const DAMAGED: &str = "damaged";
/// While a whole read of the repository is owed (Run step 14, 2).
pub const READ_ALL: &str = "read-all";
/// The packs a prune or a repair wrote, one whole ID a line, while their
/// read in full is owed (Run step 14, 5).
pub const READ_PACKS: &str = "read-packs";
/// The share of the old packs the next run reads back (Run step 11, the N
/// of N/7): `{"repository_id", "next"}`; none, or one for another
/// repository: the weekday's.
pub const READ_SHARE: &str = "read-share";
/// When the run last pruned (Run step 14, `keep.prune_days`):
/// `{"repository_id", "at": SECONDS, "time": RFC3339}`; one for another
/// repository counts as none.  Written once a prune was tried (passed or
/// not), so a prune that keeps failing is tried again only when the next
/// is due; by `bko-backup prune` when it passed.
pub const PRUNED: &str = "pruned";

/// Written by a setup that made a new repository, or added a recovery key
/// to one, and stopped before its state was written: `{"install_id",
/// "repository_id", "recovery_key", "made"}`.  With `made`, setup run
/// again takes that repository (empty, its own) as this machine's without
/// asking, under the same install ID; with `recovery_key` it knows that
/// the words of one open it.  Removed once setup writes the state.
pub const SETUP_MADE: &str = "setup-made";

/// The highest number of a release whose signature was good.
pub const RELEASE_SEEN: &str = "release-seen";

pub const STICKS_FORMAT: &str = "bko-backup-sticks";

/// Written by a run whose watch stopped its backup at a thin pool's
/// ceiling (`room.thin_stop_pct`, F13): `{"format", "schema", "lvs":
/// [{"lv": "VG/LV", "path", "pool": "VG/POOL", "run", "why"}]}`.  Every
/// run reads those LVs live; setup removes the file (setup again is the
/// user's word that the pool has room).
pub const LVM_LIVE: &str = "lvm-live";
pub const LVM_LIVE_FORMAT: &str = "bko-backup-lvm-live";

/// One thin LV read live until setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldLv {
    /// `VG/LV`.
    pub lv: String,
    /// Its path in the tree.
    pub path: String,
    /// `VG/POOL`.
    pub pool: String,
    /// The stamp of the run that stopped (its log folder's name).
    pub run: String,
    /// What the watch found (`its data is 90.12% full`).
    pub why: String,
}

/// The largest config.json read; the other files are far smaller.
const CONFIG_MAX: u64 = 1 << 20;
const SMALL_MAX: u64 = 64 << 10;

/// One stick written (`bko-backup status` says which is behind).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickWrite {
    pub stick_id: String,
    pub written: String,
    pub sequence: u64,
}

/// Everything a run reads from the state directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub dir: PathBuf,
    pub install_id: InstallId,
    pub config: Config,
    /// 0 before the first system.json.
    pub sequence: u64,
    /// The state file's `layouts_since`, when it is for the config's
    /// `repository_id`.
    pub layouts_since: Option<String>,
    pub sticks: Vec<StickWrite>,
    /// Whether `rest-url` (a REST login) is there.
    pub rest_login: bool,
    /// `lvm-live`'s LVs.
    pub lvm_live: Vec<HeldLv>,
}

impl State {
    pub fn password_file(&self) -> PathBuf {
        self.dir.join(PASSWORD)
    }

    /// Whether a run can leave out what config.json says
    /// (`config::exclude_ok`): asked by a run, and a dry run, before
    /// anything is made.  `load` takes the file all the same, for `check`,
    /// `prune`, `status` and setup again.
    ///
    /// # Errors
    ///
    /// Exit 2: an exclude it can't, named.
    pub fn excludes_ok(&self) -> Result<(), Stop> {
        // autorewritten
        self.config
            .excludes
            .iter()
            .try_for_each(|e| config::exclude_ok(e))
            .map_err(|e| {
                bad(format!(
                    "{}: {e}; then run `bko-backup setup` again",
                    self.dir.join(CONFIG).display()
                ))
            })
    }

    pub fn rest_url_file(&self) -> Option<PathBuf> {
        self.rest_login.then(|| self.dir.join(REST_URL))
    }
}

fn not_set_up(dir: &Path, what: &str) -> Stop {
    Stop::new(
        Exit::Usage,
        "not_set_up",
        format!("{what} in {}: run `bko-backup setup` first", dir.display()),
    )
}

fn bad(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, "bad_state", text)
}

/// NAME in DIR (up to MAX bytes) as PARSE reads it, an error of PARSE's said
/// with the file's path; None when it isn't there.
fn parsed<T>(
    dir: &Path,
    name: &str,
    max: u64,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, Stop> {
    // autorewritten
    let Some(text) = read_own(dir, name, max).map_err(bad)? else {
        return Ok(None);
    };
    parse(&text)
        .map(Some)
        .map_err(|e| bad(format!("{}: {e}", dir.join(name).display())))
}

/// Reads the state in DIR (`STATE_DIR` but in tests).
///
/// # Errors
///
/// Exit 2: not set up (no DIR, no config.json), or a file that is wrong,
/// missing, or open to other users, named.
pub fn load(dir: &Path) -> Result<State, Stop> {
    // autorewritten
    if !check_dir(dir).map_err(bad)? {
        return Err(not_set_up(dir, "no state"));
    }

    let config = parsed(dir, CONFIG, CONFIG_MAX, Config::parse)?
        .ok_or_else(|| not_set_up(dir, "no config.json"))?;
    let install_id = parsed(dir, INSTALL_ID, SMALL_MAX, InstallId::parse)?.ok_or_else(|| {
        let path = dir.join(INSTALL_ID);
        bad(format!("no {}: setup writes it first", path.display()))
    })?;

    // The password is rustic-bko's to read: here only that it is there,
    // the tool's, closed to others, and not empty.
    let password = dir.join(PASSWORD);
    match secret_meta(dir, PASSWORD).map_err(bad)? {
        None => return Err(bad(format!("no {}", password.display()))),
        Some(m) if m.len() == 0 => return Err(bad(format!("{} is empty", password.display()))),
        Some(_) => {}
    }

    let rest_login = parsed(dir, REST_URL, SMALL_MAX, |text| {
        rest_url_matches(text, &config.target)
    })?
    .is_some();
    // A login in config.json's URL without its file would reach the
    // server with no password: a prompt or a refusal every run.
    if !rest_login && matches!(&config.target, Target::Rest { url } if has_login(url)) {
        return Err(bad(format!(
            "config.json's REST target has a login but {} is missing: run `bko-backup setup` again",
            dir.join(REST_URL).display()
        )));
    }

    let sequence = parsed(dir, SEQUENCE, SMALL_MAX, |text| {
        text.trim().parse().map_err(|_| "not a whole number".into())
    })?
    .unwrap_or(0);
    let layouts_since = parsed(dir, LAYOUTS_SINCE, SMALL_MAX, |text| {
        parse_layouts_since(text, &config.repository_id)
    })?
    // None: no file, or another repository's time.
    .flatten();
    let sticks = parsed(dir, STICKS, SMALL_MAX, parse_sticks)?.unwrap_or_default();
    let lvm_live = parsed(dir, LVM_LIVE, SMALL_MAX, |text| {
        parse_lvm_live(text).map_err(|e| format!("{e} (setup again removes it)"))
    })?
    .unwrap_or_default();

    Ok(State {
        dir: dir.to_path_buf(),
        install_id,
        config,
        sequence,
        layouts_since,
        sticks,
        rest_login,
        lvm_live,
    })
}

// ---- the REST URL's login ----

/// The `rest-url` file's URL: a rest-server URL (its password allowed) for
/// the config's REST target, the same URL once its password is taken out.
fn rest_url_matches(text: &str, target: &Target) -> Result<(), String> {
    let url = text.trim_end_matches('\n');
    config::rest_url_ok(url, true)?;
    match target {
        Target::Rest { url: plain } if *plain == without_password(url) => Ok(()),
        Target::Rest { .. } => Err("not config.json's target URL".into()),
        Target::Local { .. } => Err("there, but the target isn't a REST server".into()),
    }
}

/// Whether URL names a login (`USER@` before the host), with a scheme or
/// without one.
pub fn has_login(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next();
    authority.is_some_and(|a| a.contains('@'))
}

/// URL cut around its login: up to and with `://`, the login (`USER` or
/// `USER:PASS`), and the rest from its `@` on.  None without a scheme or a
/// login.
fn around_login(url: &str) -> Option<(&str, &str, &str)> {
    let (before, rest) = url.split_at(url.find("://")? + "://".len());
    let at = rest.split('/').next()?.rfind('@')?;
    let (login, after) = rest.split_at(at);
    Some((before, login, after))
}

/// URL (a login's, without its password: `USER@`) with the password PW,
/// percent-encoded, as the `rest-url` file holds it.  None without a
/// scheme or a login, for a login with no user or with a password in it
/// already, and for an empty PW.
pub fn with_password(url: &str, pw: &str) -> Option<String> {
    // autorewritten
    let (before, user, after) = around_login(url)?;
    if user.is_empty() || user.contains(':') || pw.is_empty() {
        return None;
    }
    let mut enc = bko_holt::repofile::percent_encode(pw.as_bytes());
    // concat allocates this string once: it leaves no shorter copy of it.
    let out = [before, user, ":", &enc, after].concat();
    bko_holt::recovery::zeroize_string(&mut enc);
    Some(out)
}

/// URL with the password of its login taken out (`USER:PASS@` to `USER@`).
pub fn without_password(url: &str) -> String {
    let Some((before, login, after)) = around_login(url) else {
        return url.to_string();
    };
    let user = login.split_once(':').map_or(login, |(user, _)| user);
    [before, user, after].concat()
}

// ---- the small files' text ----

/// Whether T is a time as system.json writes them: `YYYY-MM-DDTHH:MM:SSZ`.
pub fn is_time(t: &str) -> bool {
    // A 0 stands for any digit.
    const SHAPE: &[u8] = b"0000-00-00T00:00:00Z";
    t.len() == SHAPE.len()
        && t.bytes().zip(SHAPE).all(|(c, &shape)| match shape {
            b'0' => c.is_ascii_digit(),
            _ => c == shape,
        })
}

fn parse_json(text: &str) -> Result<Value, String> {
    bko_holt::json::parse(text).map_err(|e| format!("not JSON: {e}"))
}

/// The list KEY of TEXT, a file of FORMAT, schema 1 (as `write_list` writes
/// it), each item as ITEM reads it; no two may have the same ID.  An error
/// names the item.
fn parse_list<T>(
    text: &str,
    format: &str,
    key: &str,
    item: impl Fn(&Value) -> Result<T, &'static str>,
    id: impl Fn(&T) -> &str,
) -> Result<Vec<T>, String> {
    // autorewritten
    let v = parse_json(text)?;
    if v.get_str("format") != Some(format) || v.get_u64("schema") != Some(1) {
        return Err(format!("not a {format} schema 1 file"));
    }
    let list = v.get_arr(key).ok_or_else(|| format!("no {key} list"))?;
    let mut out: Vec<T> = Vec::new();
    for (i, value) in list.iter().enumerate() {
        let new = item(value).map_err(|e| format!("{key}[{i}]: {e}"))?;
        if out.iter().any(|o| id(o) == id(&new)) {
            return Err(format!("{key}[{i}]: {} twice", id(&new)));
        }
        out.push(new);
    }
    Ok(out)
}

/// Writes NAME in DIR, a file of FORMAT, schema 1, with ITEMS as its list
/// KEY (as `parse_list` reads it).
fn write_list(
    dir: &Path,
    name: &str,
    format: &str,
    key: &str,
    items: Vec<Obj>,
) -> Result<(), String> {
    // autorewritten
    let v = Obj::new()
        .set("format", format)
        .set("schema", 1u64)
        .set(key, items)
        .build();
    write_file(dir, name, v.pretty().as_bytes())
}

/// `layouts-since`'s time when it is for `REPOSITORY_ID`, else None (a
/// repository set up anew starts its own).
fn parse_layouts_since(text: &str, repository_id: &str) -> Result<Option<String>, String> {
    // autorewritten
    let v = parse_json(text)?;
    let (Some(repo), Some(time)) = (v.get_str("repository_id"), v.get_str("layouts_since")) else {
        return Err("no repository_id or layouts_since".into());
    };
    if v.as_object().is_some_and(|o| o.len() != 2) {
        return Err("keys other than repository_id and layouts_since".into());
    }
    if !is_time(time) {
        return Err(format!("{time:?} isn't a time"));
    }
    Ok((repo == repository_id).then(|| time.to_string()))
}

fn parse_sticks(text: &str) -> Result<Vec<StickWrite>, String> {
    // autorewritten
    let read_stick = |v: &Value| {
        let (Some(stick_id), Some(written), Some(sequence)) = (
            v.get_str("stick_id"),
            v.get_str("written"),
            v.get_u64("sequence"),
        ) else {
            return Err("stick_id, written and sequence");
        };
        if !crate::installid::is_uuid(stick_id) || !is_time(written) {
            return Err("stick_id a UUID, written a time");
        }
        Ok(StickWrite {
            stick_id: stick_id.into(),
            written: written.into(),
            sequence,
        })
    };
    parse_list(text, STICKS_FORMAT, "sticks", read_stick, |s| &s.stick_id)
}

/// `lvm-live`'s TEXT.
///
/// # Errors
///
/// It isn't such a file.
pub fn parse_lvm_live(text: &str) -> Result<Vec<HeldLv>, String> {
    // autorewritten
    let vg_name = |s: &str| {
        s.split_once('/')
            .is_some_and(|(vg, name)| !vg.is_empty() && !name.is_empty() && !name.contains('/'))
    };
    let read_lv = |v: &Value| {
        let [Some(lv), Some(path), Some(pool), Some(run), Some(why)] =
            ["lv", "path", "pool", "run", "why"].map(|key| v.get_str(key))
        else {
            return Err("lv, path, pool, run and why");
        };
        if !vg_name(lv) || !vg_name(pool) || !crate::store::is_log_name(run) {
            return Err("lv and pool VG/NAME, run a run's stamp");
        }
        Ok(HeldLv {
            lv: lv.into(),
            path: path.into(),
            pool: pool.into(),
            run: run.into(),
            why: why.into(),
        })
    };
    parse_list(text, LVM_LIVE_FORMAT, "lvs", read_lv, |l| &l.lv)
}

/// `lvm-live` with LVS (none: removed).
///
/// # Errors
///
/// As `write_file`, `remove_file`.
pub fn write_lvm_live(dir: &Path, lvs: &[HeldLv]) -> Result<(), String> {
    // autorewritten
    if lvs.is_empty() {
        return remove_file(dir, LVM_LIVE);
    }
    let list = lvs.iter().map(|l| {
        Obj::new()
            .set("lv", &l.lv)
            .set("path", &l.path)
            .set("pool", &l.pool)
            .set("run", &l.run)
            .set("why", &l.why)
    });
    write_list(dir, LVM_LIVE, LVM_LIVE_FORMAT, "lvs", list.collect())
}

/// # Errors
///
/// As `write_file`.
pub fn write_config(dir: &Path, c: &Config) -> Result<(), String> {
    write_file(dir, CONFIG, c.to_json().pretty().as_bytes())
}

/// # Errors
///
/// As `write_file`.
pub fn write_install_id(dir: &Path, id: &InstallId) -> Result<(), String> {
    write_file(dir, INSTALL_ID, format!("{id}\n").as_bytes())
}

/// # Errors
///
/// As `write_file`.
pub fn write_sequence(dir: &Path, n: u64) -> Result<(), String> {
    write_file(dir, SEQUENCE, format!("{n}\n").as_bytes())
}

/// # Errors
///
/// TIME isn't one, or the file couldn't be written.
pub fn write_layouts_since(dir: &Path, repository_id: &str, time: &str) -> Result<(), String> {
    if !is_time(time) {
        return Err(format!("layouts_since {time:?} isn't a time"));
    }
    let v = Obj::new()
        .set("repository_id", repository_id)
        .set("layouts_since", time)
        .build();
    write_file(dir, LAYOUTS_SINCE, v.pretty().as_bytes())
}

/// # Errors
///
/// As `write_file`.
pub fn write_sticks(dir: &Path, sticks: &[StickWrite]) -> Result<(), String> {
    let list = sticks.iter().map(|s| {
        Obj::new()
            .set("stick_id", &s.stick_id)
            .set("written", &s.written)
            .set("sequence", s.sequence)
    });
    write_list(dir, STICKS, STICKS_FORMAT, "sticks", list.collect())
}

// ---- the directory and its files ----

/// What is at P itself (a link isn't followed); None when nothing is.  It
/// must be a KIND, as `is_kind` tells, the tool's user's, closed to others.
fn own_meta(
    p: &Path,
    is_kind: fn(&std::fs::Metadata) -> bool,
    kind: &str,
) -> Result<Option<std::fs::Metadata>, String> {
    // autorewritten
    let Some(m) = if_there(p.symlink_metadata()).map_err(at_path(p))? else {
        return Ok(None);
    };
    let shown = p.display();
    if !is_kind(&m) {
        return Err(format!("{shown} isn't a {kind}"));
    }
    let me = bko_holt::sys::euid();
    if m.uid() != me {
        return Err(format!("{shown} belongs to user {}, not {me}", m.uid()));
    }
    if m.mode() & 0o077 != 0 {
        return Err(format!(
            "{shown} is open to other users (mode {:04o}): it must be {}",
            m.mode() & 0o7777,
            if m.is_dir() { "0700" } else { "0600" }
        ));
    }
    Ok(Some(m))
}

/// Whether DIR is there.  It must be a directory (not a link to one), the
/// tool's user's, closed to others.
///
/// # Errors
///
/// It is there but isn't such a directory.
pub fn check_dir(dir: &Path) -> Result<bool, String> {
    own_meta(dir, std::fs::Metadata::is_dir, "directory").map(|m| m.is_some())
}

/// NAME in DIR, a regular file of the tool's user's closed to others; None
/// when it isn't there.
fn secret_meta(dir: &Path, name: &str) -> Result<Option<std::fs::Metadata>, String> {
    own_meta(&dir.join(name), std::fs::Metadata::is_file, "plain file")
}

/// NAME in DIR as text (up to MAX bytes), checked as `secret_meta`; None
/// when it isn't there.
pub(crate) fn read_own(dir: &Path, name: &str, max: u64) -> Result<Option<String>, String> {
    // autorewritten
    use std::io::Read;
    let Some(m) = secret_meta(dir, name)? else {
        return Ok(None);
    };
    let p = dir.join(name);
    let too_long = || format!("{} is over {max} bytes", p.display());
    if m.len() > max {
        return Err(too_long());
    }
    let mut text = String::new();
    std::fs::File::open(&p)
        .and_then(|f| f.take(max + 1).read_to_string(&mut text))
        .map_err(at_path(&p))?;
    // It may have grown since.
    if text.len() as u64 > max {
        return Err(too_long());
    }
    Ok(Some(text))
}

/// NAME in DIR, a file of the tool's own (as `read_own` reads it), as
/// text; None when it isn't there.
///
/// # Errors
///
/// It is there but isn't such a file, or is over 64 MiB.
pub fn read_state_file(dir: &Path, name: &str) -> Result<Option<String>, String> {
    read_own(dir, name, 64 << 20)
}

/// Makes DIR (mode 0700) when it isn't there; its parent must be.
///
/// # Errors
///
/// It can't be made, or it is there and isn't the tool's own (`check_dir`).
pub fn ensure_dir(dir: &Path) -> Result<(), String> {
    // autorewritten
    if check_dir(dir)? {
        return Ok(());
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .and_then(|()| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)))
        .map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    check_dir(dir)?;
    Ok(())
}

/// Writes BYTES as NAME in DIR (made when missing), mode 0600: into
/// `NAME.new`, synced, renamed over NAME, the directory synced.
///
/// # Errors
///
/// Why it couldn't; NAME is then as it was; when only the last sync failed,
/// it is the new one.
pub fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    // autorewritten
    ensure_dir(dir)?;
    let p = dir.join(name);
    let tmp = dir.join(format!("{name}.new"));
    let failed = |e| format!("can't write {}: {e}", p.display());
    if_there(std::fs::remove_file(&tmp)).map_err(failed)?;
    write_new(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, &p))
        .and_then(|()| sync_dir(dir))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            failed(e)
        })
}

/// Removes NAME from DIR, then syncs DIR; nothing when it isn't there.
///
/// # Errors
///
/// It is there and couldn't be removed, or DIR couldn't be synced.
pub fn remove_file(dir: &Path, name: &str) -> Result<(), String> {
    let p = dir.join(name);
    match if_there(std::fs::remove_file(&p)) {
        Ok(Some(())) => sync_dir(dir).map_err(at_path(dir)),
        Ok(None) => Ok(()),
        Err(e) => Err(format!("can't remove {}: {e}", p.display())),
    }
}

/// What a call on a file gave; None when the file isn't there.
fn if_there<T>(r: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        r => r.map(Some),
    }
}

/// An error's text, after the path P it is about.
fn at_path(p: &Path) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}: {e}", p.display())
}

/// Writes BYTES into P, a new file, mode 0600, synced.
fn write_new(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // autorewritten
    // create_new: never through a link left at P.
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    // The umask may have taken bits from the mode asked for.
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Syncs DIR itself: the names made, moved and removed in it.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir)?.sync_all()
}

// ---- several files changed as one ----

/// One change of `replace_all`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// NAME written with these bytes.
    Write(Vec<u8>),
    /// NAME removed (nothing when it isn't there).
    Remove,
}

/// What moves a file: `std::fs::rename`, or a test's that can fail.
type Rename<'a> = &'a dyn Fn(&Path, &Path) -> std::io::Result<()>;

/// One change of `replace_all_by`, and where its files are.
struct Step<'a> {
    name: &'a str,
    change: &'a Change,
    /// Whether NAME is in SECRETS: its files that go are zeroed first (what
    /// an earlier call left is, whatever this says).
    secret: bool,
    /// NAME itself.
    live: PathBuf,
    /// `NAME.staged`: the new file, until it is renamed over NAME.
    staged: PathBuf,
    /// `NAME.old`: the earlier file, held until every change is made.
    held: PathBuf,
}

impl<'a> Step<'a> {
    fn new(dir: &Path, name: &'a str, change: &'a Change, secret: bool) -> Self {
        Step {
            name,
            change,
            secret,
            live: dir.join(name),
            staged: dir.join(format!("{name}.staged")),
            held: dir.join(format!("{name}.old")),
        }
    }

    /// Whether the held copy is there and is another file than NAME.
    fn held_differs(&self) -> bool {
        let id = |p: &Path| p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
        let (live, held) = (id(&self.live), id(&self.held));
        held.is_some() && held != live
    }

    /// Writes the new file, and holds the earlier one.
    fn stage(&self) -> std::io::Result<()> {
        if let Change::Write(bytes) = self.change {
            write_new(&self.staged, bytes)?;
        }
        match if_there(self.live.symlink_metadata())? {
            None => Ok(()),
            Some(m) if m.is_file() => std::fs::hard_link(&self.live, &self.held),
            Some(_) => Err(std::io::Error::other("not a plain file")),
        }
    }

    /// Makes the change itself.
    fn make(&self, rename: Rename<'_>) -> std::io::Result<()> {
        match self.change {
            Change::Write(_) => rename(&self.staged, &self.live),
            Change::Remove => if_there(std::fs::remove_file(&self.live)).map(|_| ()),
        }
    }

    /// Puts NAME back as it was: the earlier file, or none where there was
    /// none.  An error says what the user must do.
    fn undo(&self, rename: Rename<'_>) -> Result<(), String> {
        // autorewritten
        if self.held.symlink_metadata().is_ok() {
            rename(&self.held, &self.live).map_err(|e| {
                format!(
                    "the earlier {} couldn't be put back ({e}) and is kept as {}: rename it to {}",
                    self.name,
                    self.held.display(),
                    self.live.display()
                )
            })
        } else {
            drop_file(&self.live, self.secret).map_err(|e| {
                format!(
                    "{} is new and couldn't be removed ({e}): remove it",
                    self.live.display()
                )
            })
        }
    }

    /// Removes the staged file and the held copy of a change that wasn't
    /// made, or was undone.  A held copy that is another file than NAME
    /// couldn't be put back, and stays.
    fn clean(&self) {
        let _ = drop_file(&self.staged, self.secret);
        if !self.held_differs() {
            let _ = std::fs::remove_file(&self.held);
        }
    }
}

/// P zeroed (when SECRET) and removed; nothing when it isn't there.
fn drop_file(p: &Path, secret: bool) -> std::io::Result<()> {
    let Some(m) = if_there(p.symlink_metadata())? else {
        return Ok(());
    };
    if secret && m.is_file() {
        crate::run::zero_file(p, m.len());
    }
    std::fs::remove_file(p)
}

/// Clears the leftovers of a setup that was killed between its renames, or
/// that couldn't put a file back.  While the last change's new file is still
/// staged, that change wasn't made: the held copies are the earlier files
/// that count, and go back.  Else all was made, and they only go.
fn clear_leftovers(steps: &[Step<'_>], rename: Rename<'_>) -> Result<(), String> {
    // autorewritten
    // Asked first: that file goes too, below.
    let unfinished = steps
        .last()
        .is_some_and(|last| last.staged.symlink_metadata().is_ok());
    for step in steps {
        let _ = drop_file(&step.staged, true);
        let differs = step.held_differs();
        if unfinished && differs {
            rename(&step.held, &step.live).map_err(|e| {
                format!(
                    "{} is the earlier {}, kept by a setup that stopped, and can't be put back ({e}): rename it to {}, then run setup again",
                    step.held.display(),
                    step.name,
                    step.live.display()
                )
            })?;
        } else {
            // One that is still the file itself (killed before its rename)
            // is only unlinked, never zeroed.
            let _ = drop_file(&step.held, differs);
        }
    }
    Ok(())
}

/// Undoes the first MADE of STEPS, and cleans up after them all, or all but
/// the last when a file couldn't be put back; says what the files now are.
fn undo_all(dir: &Path, steps: &[Step<'_>], made: usize, rename: Rename<'_>) -> String {
    // autorewritten
    let mut not_back: Vec<String> = steps[..made]
        .iter()
        .filter_map(|s| s.undo(rename).err())
        .collect();
    // The last change's new file stays when a file couldn't be put back: it
    // tells the next call to do that.
    let cleaned = steps.len() - usize::from(!not_back.is_empty());
    steps[..cleaned].iter().for_each(Step::clean);
    if let Err(e) = sync_dir(dir) {
        not_back.push(format!("{} couldn't be synced ({e})", dir.display()));
    }
    if not_back.is_empty() {
        return "the earlier files are back".into();
    }
    format!(
        "not all is as it was, and runs may fail until it is: {}",
        not_back.join("; ")
    )
}

/// CHANGES made in DIR (made when missing) as one: every new file written
/// first (`NAME.staged`, 0600, synced), each earlier file held as
/// `NAME.old` (a hard link), then the renames and removals in the order
/// given, one after another, the directory synced.  One that fails undoes
/// those before it (the earlier files back).  The held copies go last,
/// zeroed first when NAME is in SECRETS (an earlier password's blocks
/// aren't left as they were).  Put the file that makes the others count
/// (config.json), one that is written, last: while its new file is still
/// staged, the next call takes the changes for unfinished.
///
/// # Errors
///
/// Why not; the files are then as they were, but for those the error names
/// (a file that can't be put back stays as `NAME.old`, and the next call
/// puts it back first), and but for a last sync that fails, when they are
/// the new ones.
pub fn replace_all(dir: &Path, changes: &[(&str, Change)], secrets: &[&str]) -> Result<(), String> {
    replace_all_by(dir, changes, secrets, &|from, to| std::fs::rename(from, to))
}

/// `replace_all`, its files moved by RENAME (a test's can fail).
fn replace_all_by(
    dir: &Path,
    changes: &[(&str, Change)],
    secrets: &[&str],
    rename: Rename<'_>,
) -> Result<(), String> {
    // autorewritten
    ensure_dir(dir)?;
    let steps: Vec<Step<'_>> = changes
        .iter()
        .map(|(name, change)| Step::new(dir, name, change, secrets.contains(name)))
        .collect();
    let sync = || sync_dir(dir).map_err(at_path(dir));

    clear_leftovers(&steps, rename)?;

    for (i, step) in steps.iter().enumerate() {
        if let Err(e) = step.stage() {
            steps[..=i].iter().for_each(Step::clean);
            return Err(format!("can't write {}: {e}", step.live.display()));
        }
    }
    if let Err(e) = sync() {
        steps.iter().for_each(Step::clean);
        return Err(e);
    }

    for (i, step) in steps.iter().enumerate() {
        if let Err(e) = step.make(rename) {
            let now = undo_all(dir, &steps, i, rename);
            return Err(format!(
                "can't put {} in place: {e}; {now}",
                step.live.display()
            ));
        }
    }
    sync()?;

    // One that can't be removed now goes at the next call.
    for step in &steps {
        let _ = drop_file(&step.held, step.secret);
    }
    sync()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::{REPO_ID, minimal};
    use bko_holt::testutil::TempDir;
    use std::cell::RefCell;
    use std::fs;
    use std::io::{self, Read};
    use std::os::unix::fs::symlink;

    const ID: &str = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0";
    const STICK: &str = "11111111-2222-4333-8444-555555555555";
    const TIME: &str = "2026-12-01T02:00:03Z";

    /// NAME in D with TEXT, written without the code under test.
    fn put(d: &Path, name: &str, text: impl AsRef<[u8]>) {
        fs::write(d.join(name), text).unwrap();
        chmod(&d.join(name), 0o600);
    }

    /// A state directory in a new temporary directory, with the three files
    /// every setup writes.
    fn set_up() -> (TempDir, PathBuf) {
        let t = TempDir::new("bkob-state");
        let d = t.path().join("backotter");
        fs::create_dir(&d).unwrap();
        chmod(&d, 0o700);
        put(&d, CONFIG, minimal());
        put(&d, INSTALL_ID, format!("{ID}\n"));
        put(&d, PASSWORD, "old horse");
        (t, d)
    }

    /// config.json's text with the REST target URL.
    fn rest_config(url: &str) -> String {
        let mut c = Config::parse(&minimal()).unwrap();
        c.target = Target::Rest { url: url.into() };
        c.to_json().pretty()
    }

    fn read(d: &Path, name: &str) -> String {
        fs::read_to_string(d.join(name)).unwrap()
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn chmod(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Every file in D with its text, by name ("/" for a folder's).
    fn files(d: &Path) -> Vec<(String, String)> {
        let mut all: Vec<_> = fs::read_dir(d)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let text = if e.file_type().unwrap().is_dir() {
                    "/".into()
                } else {
                    fs::read_to_string(e.path()).unwrap()
                };
                (e.file_name().into_string().unwrap(), text)
            })
            .collect();
        all.sort();
        all
    }

    /// What is left in a file that was opened before it was removed.
    fn left_in(mut f: fs::File) -> Vec<u8> {
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        bytes
    }

    /// The system's text for removing P, a folder, as a file.
    fn folder_error(p: &Path) -> String {
        fs::remove_file(p).unwrap_err().to_string()
    }

    /// The system's text for looking at P, which can't be.
    fn look_error(p: &Path) -> String {
        fs::symlink_metadata(p).unwrap_err().to_string()
    }

    // The names, `State`, `load`.

    /// Other programs and earlier releases know these.
    #[test]
    fn names_on_disk() {
        for (name, on_disk) in [
            (STATE_DIR, "/var/lib/backotter"),
            (INSTALL_ID, "install-id"),
            (CONFIG, "config.json"),
            (PASSWORD, "password"),
            (REST_URL, "rest-url"),
            (SEQUENCE, "sequence"),
            (LAYOUTS_SINCE, "layouts-since"),
            (STICKS, "sticks.json"),
            (STICKS_FORMAT, "bko-backup-sticks"),
            (DAMAGED, "damaged"),
            (READ_ALL, "read-all"),
            (READ_PACKS, "read-packs"),
            (READ_SHARE, "read-share"),
            (PRUNED, "pruned"),
            (SETUP_MADE, "setup-made"),
            (RELEASE_SEEN, "release-seen"),
            (LVM_LIVE, "lvm-live"),
            (LVM_LIVE_FORMAT, "bko-backup-lvm-live"),
        ] {
            assert_eq!(name, on_disk);
        }
    }

    #[test]
    fn a_new_state_loads() {
        let (_t, d) = set_up();
        let st = load(&d).unwrap();
        assert_eq!(
            st,
            State {
                dir: d.clone(),
                install_id: InstallId::parse(ID).unwrap(),
                config: Config::parse(&minimal()).unwrap(),
                sequence: 0,
                layouts_since: None,
                sticks: Vec::new(),
                rest_login: false,
                lvm_live: Vec::new(),
            }
        );
        assert_eq!(st.password_file(), d.join("password"));
        assert_eq!(st.rest_url_file(), None);
    }

    #[test]
    fn a_full_state_loads() {
        let (_t, d) = set_up();
        let config = rest_config("rest:https://m@h:8000/0f1e");
        write_file(&d, CONFIG, config.as_bytes()).unwrap();
        write_file(&d, REST_URL, b"rest:https://m:p%40ss@h:8000/0f1e\n").unwrap();
        write_sequence(&d, 41).unwrap();
        write_sequence(&d, 42).unwrap();
        write_layouts_since(&d, REPO_ID, TIME).unwrap();
        write_sticks(&d, &[stick(STICK)]).unwrap();
        write_lvm_live(&d, &[held_lv("vg/srv")]).unwrap();
        let st = load(&d).unwrap();
        assert_eq!(
            st,
            State {
                dir: d.clone(),
                install_id: InstallId::parse(ID).unwrap(),
                config: Config::parse(&config).unwrap(),
                sequence: 42,
                layouts_since: Some(TIME.into()),
                sticks: vec![stick(STICK)],
                rest_login: true,
                lvm_live: vec![held_lv("vg/srv")],
            }
        );
        assert_eq!(st.rest_url_file(), Some(d.join("rest-url")));

        // Another repository's time is not this one's.
        write_layouts_since(&d, &"0".repeat(64), TIME).unwrap();
        assert_eq!(load(&d).unwrap().layouts_since, None);
    }

    #[test]
    fn not_set_up_yet() {
        let t = TempDir::new("bkob-state-none");
        let d = t.path().join("backotter");
        let stop = |what: &str| {
            let text = format!("{what} in {}: run `bko-backup setup` first", d.display());
            Stop::new(Exit::Usage, "not_set_up", text)
        };
        assert_eq!(load(&d).unwrap_err(), stop("no state"));
        ensure_dir(&d).unwrap();
        assert_eq!(load(&d).unwrap_err(), stop("no config.json"));
    }

    /// Every file is wrong at first, and put right one at a time: the first
    /// wrong one, in this order, is the one named.
    #[test]
    fn the_first_wrong_file_is_named() {
        let (_t, d) = set_up();
        let config = Config::parse("{}").unwrap_err();
        let good_config = minimal();
        // (name, wrong text, what is said, right text; "" for no file)
        let steps = [
            (
                CONFIG,
                "{}",
                format!("DIR/config.json: {config}"),
                good_config.as_str(),
            ),
            (
                INSTALL_ID,
                ".bad\n",
                "DIR/install-id: \".bad\" isn't an install ID".into(),
                "root-1\n",
            ),
            (PASSWORD, "", "DIR/password is empty".into(), "pw"),
            (
                REST_URL,
                "rest:https://m:pw@h/r\n",
                "DIR/rest-url: there, but the target isn't a REST server".into(),
                "",
            ),
            (
                SEQUENCE,
                "-1\n",
                "DIR/sequence: not a whole number".into(),
                " 7 \n",
            ),
            (
                LAYOUTS_SINCE,
                "{}",
                "DIR/layouts-since: no repository_id or layouts_since".into(),
                "",
            ),
            (
                STICKS,
                "{}",
                "DIR/sticks.json: not a bko-backup-sticks schema 1 file".into(),
                "",
            ),
            (
                LVM_LIVE,
                "{}",
                "DIR/lvm-live: not a bko-backup-lvm-live schema 1 file (setup again removes it)"
                    .into(),
                "",
            ),
        ];
        for (name, wrong, ..) in &steps {
            write_file(&d, name, wrong.as_bytes()).unwrap();
        }
        for (name, _, said, right) in &steps {
            let text = said.replace("DIR", &d.display().to_string());
            assert_eq!(
                load(&d).unwrap_err(),
                Stop::new(Exit::Usage, "bad_state", text)
            );
            if right.is_empty() {
                remove_file(&d, name).unwrap();
            } else {
                write_file(&d, name, right.as_bytes()).unwrap();
            }
        }
        assert_eq!(load(&d).unwrap().sequence, 7);
    }

    #[test]
    fn files_that_must_be_there() {
        let (_t, d) = set_up();
        for (name, said) in [(PASSWORD, ""), (INSTALL_ID, ": setup writes it first")] {
            remove_file(&d, name).unwrap();
            let text = format!("no {}{said}", d.join(name).display());
            assert_eq!(
                load(&d).unwrap_err(),
                Stop::new(Exit::Usage, "bad_state", text)
            );
        }
    }

    /// `load` looks at every file as `read_own` or `secret_meta` does.
    #[test]
    fn no_file_open_to_others_loads() {
        let (_t, d) = set_up();
        write_sequence(&d, 1).unwrap();
        write_layouts_since(&d, REPO_ID, TIME).unwrap();
        write_sticks(&d, &[]).unwrap();
        write_lvm_live(&d, &[held_lv("vg/srv")]).unwrap();
        let url = "rest:https://m@h/r";
        write_file(&d, CONFIG, rest_config(url).as_bytes()).unwrap();
        write_file(&d, REST_URL, b"rest:https://m:pw@h/r").unwrap();
        load(&d).unwrap();
        let refused = |p: &Path, open: u32, right: u32| {
            chmod(p, open);
            let text = format!(
                "{} is open to other users (mode {open:04o}): it must be {right:04o}",
                p.display()
            );
            assert_eq!(
                load(&d).unwrap_err(),
                Stop::new(Exit::Usage, "bad_state", text)
            );
            chmod(p, right);
        };
        refused(&d, 0o755, 0o700);
        for (name, _) in files(&d) {
            refused(&d.join(name), 0o640, 0o600);
        }
        load(&d).unwrap();
    }

    #[test]
    fn the_largest_files_read() {
        let (_t, d) = set_up();
        // (name, its text, the most bytes)
        for (name, text, max) in [
            (CONFIG, minimal(), 1_048_576),
            (INSTALL_ID, ID.to_string(), 65_536),
            (SEQUENCE, "7".to_string(), 65_536),
        ] {
            let mut full = text.clone().into_bytes();
            full.resize(max, b' ');
            write_file(&d, name, &full).unwrap();
            load(&d).unwrap();
            full.push(b' ');
            write_file(&d, name, &full).unwrap();
            let e = load(&d).unwrap_err();
            let p = d.join(name);
            assert_eq!(e.text, format!("{} is over {max} bytes", p.display()));
            write_file(&d, name, text.as_bytes()).unwrap();
        }
    }

    #[test]
    fn a_rest_login_needs_its_file() {
        let (_t, d) = set_up();
        let said = |config_url: &str, file: Option<&str>| {
            write_file(&d, CONFIG, rest_config(config_url).as_bytes()).unwrap();
            remove_file(&d, REST_URL).unwrap();
            if let Some(text) = file {
                write_file(&d, REST_URL, text.as_bytes()).unwrap();
            }
            load(&d).map(|st| st.rest_login).map_err(|e| e.text)
        };
        let p = d.join(REST_URL);
        assert_eq!(
            said("rest:https://m@h/r", None),
            Err(format!(
                "config.json's REST target has a login but {} is missing: run `bko-backup setup` again",
                p.display()
            ))
        );
        // The password isn't in what is said.
        assert_eq!(
            said("rest:https://m@h/r", Some("rest:https://m:pw@other/r\n")),
            Err(format!("{}: not config.json's target URL", p.display()))
        );
        assert_eq!(
            said("rest:https://m@h/r", Some("rest:https://m:pw@h/r")),
            Ok(true)
        );
        // No login: no file needed.
        assert_eq!(said("rest:https://h/r", None), Ok(false));
    }

    #[test]
    fn an_exclude_no_run_can_leave_out() {
        let (_t, d) = set_up();
        let mut st = load(&d).unwrap();
        assert_eq!(st.excludes_ok(), Ok(()));
        st.config.excludes = vec!["/srv/skip".into()];
        assert_eq!(st.excludes_ok(), Ok(()));
        // The first of the two is named.
        st.config.excludes.push("/srv/Smith, John".into());
        st.config.excludes.push("/srv/a,b".into());
        let why = config::exclude_ok("/srv/Smith, John").unwrap_err();
        let text = format!(
            "{}: {why}; then run `bko-backup setup` again",
            d.join(CONFIG).display()
        );
        assert_eq!(
            st.excludes_ok(),
            Err(Stop::new(Exit::Usage, "bad_state", text))
        );
        // `load` takes the file all the same.
        write_config(&d, &st.config).unwrap();
        assert_eq!(load(&d), Ok(st));
    }

    // The REST URL's login.

    #[test]
    fn logins_found() {
        for (url, found) in [
            ("rest:https://m@h:1/r", true),
            ("rest:https://m:pw@h", true),
            ("rest:https://h/r@x", false),
            ("rest:http://h:8000/r", false),
            ("m@h/r", true),
            ("/srv/r@x", false),
            ("", false),
        ] {
            assert_eq!(has_login(url), found, "{url}");
        }
    }

    #[test]
    fn passwords_put_in() {
        for (url, pw, full) in [
            (
                "rest:https://m@h:1/a/r",
                "p@s/s:é",
                Some("rest:https://m:p%40s%2Fs%3A%C3%A9@h:1/a/r"),
            ),
            ("rest:https://m@h", "p", Some("rest:https://m:p@h")),
            (
                "rest:https://m@h/r@x://y",
                "p",
                Some("rest:https://m:p@h/r@x://y"),
            ),
            ("rest:https://a@b@h/r", "p", Some("rest:https://a@b:p@h/r")),
            ("rest:https://m@h/r", "", None),
            ("rest:https://h/r", "p", None),
            ("rest:https://h/r@x", "p", None),
            ("rest:https://@h/r", "p", None),
            ("rest:https://m:x@h/r", "p", None),
            ("rest:https://m:@h/r", "p", None),
            ("m@h/r", "p", None),
            ("/srv/r", "p", None),
        ] {
            assert_eq!(with_password(url, pw).as_deref(), full, "{url} {pw}");
            if let Some(full) = full {
                assert_eq!(without_password(full), url);
            }
        }
    }

    #[test]
    fn passwords_taken_out() {
        for (url, plain) in [
            ("rest:https://m:pw@h:1/r", "rest:https://m@h:1/r"),
            ("rest:https://m:pw@h", "rest:https://m@h"),
            ("rest:https://m:a:b@h/r", "rest:https://m@h/r"),
            ("rest:https://m:a@b@h/r", "rest:https://m@h/r"),
            ("rest:https://:pw@h/r", "rest:https://@h/r"),
            // Nothing to take out.
            ("rest:https://m@h/r", "rest:https://m@h/r"),
            ("rest:http://h/m:r@x", "rest:http://h/m:r@x"),
            ("m:pw@h/r", "m:pw@h/r"),
            ("/srv/r", "/srv/r"),
        ] {
            assert_eq!(without_password(url), plain, "{url}");
        }
    }

    #[test]
    fn the_rest_url_is_the_targets() {
        let rest = |url: &str| Target::Rest { url: url.into() };
        let local = Config::parse(&minimal()).unwrap().target;
        let full = "rest:https://m:pw@h/r";
        for text in [full, "rest:https://m:pw@h/r\n", "rest:https://m:pw@h/r\n\n"] {
            assert_eq!(rest_url_matches(text, &rest("rest:https://m@h/r")), Ok(()));
        }
        let other = Err("not config.json's target URL".to_string());
        for target in [
            "rest:https://n@h/r",
            "rest:https://m@h/r/",
            "rest:https://h/r",
            full,
        ] {
            assert_eq!(rest_url_matches(full, &rest(target)), other, "{target}");
        }
        assert_eq!(
            rest_url_matches(full, &local),
            Err("there, but the target isn't a REST server".into())
        );
        // What is wrong with the URL itself comes first.
        for text in [
            "",
            "/srv/r",
            "rest:https://m:pw@h/",
            "rest:https://m:pw@h/r \n",
        ] {
            let why = config::rest_url_ok(text.trim_end_matches('\n'), true).unwrap_err();
            assert_eq!(rest_url_matches(text, &local), Err(why), "{text:?}");
        }
        assert_eq!(
            rest_url_matches("rest:https://m:pw@h/", &local),
            Err("no path: the URL names the machine's own repository".into())
        );
    }

    // The small files' text.

    fn stick(id: &str) -> StickWrite {
        StickWrite {
            stick_id: id.into(),
            written: "2026-12-02T03:04:05Z".into(),
            sequence: 42,
        }
    }

    fn held_lv(lv: &str) -> HeldLv {
        HeldLv {
            lv: lv.into(),
            path: "/srv".into(),
            pool: "vg/pool".into(),
            run: "20261221-101500".into(),
            why: "its data is 90.12% full".into(),
        }
    }

    #[test]
    fn times() {
        assert!(is_time(TIME));
        assert!(is_time("0000-99-99T99:99:99Z"));
        for bad in [
            "",
            "2026-12-01T02:00:03",
            "2026-12-01T02:00:03+00:00",
            "2026-12-01T02:00:03ZZ",
        ] {
            assert!(!is_time(bad), "{bad}");
        }
        // Every place counts.
        for i in 0..TIME.len() {
            for c in ["x", " ", "/", ":", "é"] {
                let mut t = TIME.to_string();
                t.replace_range(i..=i, c);
                assert_eq!(is_time(&t), t == TIME, "{t}");
            }
        }
        let wide = TIME.replacen("20", "é", 1);
        assert!(wide.len() == TIME.len() && !is_time(&wide));
    }

    /// The bytes on disk: other programs and releases read them.
    #[test]
    fn texts_written() {
        let (_t, d) = set_up();
        let config = Config::parse(&minimal()).unwrap();
        write_config(&d, &config).unwrap();
        write_install_id(&d, &InstallId::parse("root-1").unwrap()).unwrap();
        write_sequence(&d, u64::MAX).unwrap();
        write_layouts_since(&d, "r1", TIME).unwrap();
        write_sticks(&d, &[stick(STICK)]).unwrap();
        write_lvm_live(&d, &[held_lv("vg/srv")]).unwrap();
        for (name, text) in [
            (CONFIG, config.to_json().pretty().as_str()),
            (INSTALL_ID, "root-1\n"),
            (SEQUENCE, "18446744073709551615\n"),
            (
                LAYOUTS_SINCE,
                r#"{
  "repository_id": "r1",
  "layouts_since": "2026-12-01T02:00:03Z"
}
"#,
            ),
            (
                STICKS,
                r#"{
  "format": "bko-backup-sticks",
  "schema": 1,
  "sticks": [
    {
      "stick_id": "11111111-2222-4333-8444-555555555555",
      "written": "2026-12-02T03:04:05Z",
      "sequence": 42
    }
  ]
}
"#,
            ),
            (
                LVM_LIVE,
                r#"{
  "format": "bko-backup-lvm-live",
  "schema": 1,
  "lvs": [
    {
      "lv": "vg/srv",
      "path": "/srv",
      "pool": "vg/pool",
      "run": "20261221-101500",
      "why": "its data is 90.12% full"
    }
  ]
}
"#,
            ),
        ] {
            assert_eq!(read(&d, name), text, "{name}");
            assert_eq!(mode(&d.join(name)), 0o600, "{name}");
        }
    }

    #[test]
    fn lists_come_back_in_order() {
        let (_t, d) = set_up();
        let mut later = stick("99999999-2222-4333-8444-555555555555");
        later.sequence = 0;
        let sticks = [later, stick(STICK)];
        write_sticks(&d, &sticks).unwrap();
        assert_eq!(parse_sticks(&read(&d, STICKS)).unwrap(), sticks);
        // No sticks: a file with an empty list.
        write_sticks(&d, &[]).unwrap();
        assert_eq!(parse_sticks(&read(&d, STICKS)), Ok(Vec::new()));

        let lvs = [held_lv("vg/z"), held_lv("vg/a")];
        write_lvm_live(&d, &lvs).unwrap();
        assert_eq!(parse_lvm_live(&read(&d, LVM_LIVE)).unwrap(), lvs);
        // No LVs: no file.
        write_lvm_live(&d, &[]).unwrap();
        assert!(!d.join(LVM_LIVE).exists());
        write_lvm_live(&d, &[]).unwrap();
    }

    #[test]
    fn a_layouts_since_that_isnt_a_time() {
        let (_t, d) = set_up();
        let before = files(&d);
        assert_eq!(
            write_layouts_since(&d, REPO_ID, "yester\"day"),
            Err(r#"layouts_since "yester\"day" isn't a time"#.into())
        );
        assert_eq!(files(&d), before);
    }

    #[test]
    fn layouts_since_read() {
        let text = |t: &str| format!(r#"{{"repository_id": "r1", "layouts_since": "{t}"}}"#);
        assert_eq!(
            parse_layouts_since(&text(TIME), "r1"),
            Ok(Some(TIME.into()))
        );
        assert_eq!(parse_layouts_since(&text(TIME), "r2"), Ok(None));
        let neither = "no repository_id or layouts_since";
        for (text, why) in [
            ("[]", neither),
            (r#"{"repository_id": "r1"}"#, neither),
            (r#"{"layouts_since": "now"}"#, neither),
            (r#"{"repository_id": 1, "layouts_since": "now"}"#, neither),
            // The keys come before the time, the time before the repository.
            (
                r#"{"repository_id": "r2", "layouts_since": "now", "x": 1}"#,
                "keys other than repository_id and layouts_since",
            ),
            (
                r#"{"repository_id": "r2", "layouts_since": "now"}"#,
                r#""now" isn't a time"#,
            ),
        ] {
            assert_eq!(parse_layouts_since(text, "r1"), Err(why.into()), "{text}");
        }
    }

    #[test]
    fn no_json() {
        for text in ["", "{", "nope", "{} x"] {
            let why = format!("not JSON: {}", bko_holt::json::parse(text).unwrap_err());
            assert_eq!(parse_layouts_since(text, "r1").unwrap_err(), why);
            assert_eq!(parse_sticks(text).unwrap_err(), why);
            assert_eq!(parse_lvm_live(text).unwrap_err(), why);
        }
    }

    /// The checks both lists have: what is around the entries.
    #[test]
    fn list_files_refused() {
        type Said = fn(&str) -> String;
        let sticks: Said = |t| parse_sticks(t).unwrap_err();
        let lvs: Said = |t| parse_lvm_live(t).unwrap_err();
        for (format, key, said) in [
            ("bko-backup-sticks", "sticks", sticks),
            ("bko-backup-lvm-live", "lvs", lvs),
        ] {
            let not_one = format!("not a {format} schema 1 file");
            for text in [
                "[]".to_string(),
                format!(r#"{{"schema": 1, "{key}": []}}"#),
                format!(r#"{{"format": "x", "schema": 1, "{key}": []}}"#),
                format!(r#"{{"format": "{format}", "{key}": []}}"#),
                format!(r#"{{"format": "{format}", "schema": 2, "{key}": []}}"#),
                format!(r#"{{"format": "{format}", "schema": "1", "{key}": []}}"#),
            ] {
                assert_eq!(said(&text), not_one, "{text}");
            }
            for rest in [String::new(), format!(r#", "{key}": {{}}"#)] {
                let text = format!(r#"{{"format": "{format}", "schema": 1{rest}}}"#);
                assert_eq!(said(&text), format!("no {key} list"), "{text}");
            }
        }
    }

    /// A FORMAT file with these two entries in its list KEY.
    fn two_entries(format: &str, key: &str, first: &str, second: &str) -> String {
        format!(r#"{{"format": "{format}", "schema": 1, "{key}": [{first}, {second}]}}"#)
    }

    #[test]
    fn sticks_refused() {
        let first = format!(r#"{{"stick_id": "{ID}", "written": "{TIME}", "sequence": 1}}"#);
        let good = first.replace(ID, STICK);
        let parse =
            |second: &str| parse_sticks(&two_entries(STICKS_FORMAT, "sticks", &first, second));
        assert_eq!(parse(&good).unwrap().len(), 2);
        // The IDs are compared as they are written.
        assert_eq!(
            parse(&first.replace(ID, &ID.to_uppercase())).unwrap().len(),
            2
        );

        let fields = "sticks[1]: stick_id, written and sequence";
        let values = "sticks[1]: stick_id a UUID, written a time";
        for (from, to, why) in [
            ("\"stick_id\"", "\"x\"", fields),
            ("\"written\"", "\"x\"", fields),
            ("\"sequence\"", "\"x\"", fields),
            ("1}", "-1}", fields),
            ("1}", "\"1\"}", fields),
            (STICK, "x", values),
            (TIME, "x", values),
        ] {
            assert_eq!(
                parse(&good.replace(from, to)),
                Err(why.into()),
                "{from} {to}"
            );
        }
        assert_eq!(parse("7"), Err(fields.into()));
        assert_eq!(parse(&first), Err(format!("sticks[1]: {ID} twice")));
        // A wrong value comes before a second one.
        assert_eq!(parse(&first.replace(TIME, "x")), Err(values.into()));
    }

    #[test]
    fn held_lvs_refused() {
        let good = r#"{"lv": "vg/b", "path": "/b", "pool": "vg/pool", "run": "20261221-101500", "why": "w"}"#;
        let first = good.replace("vg/b", "vg/a");
        let parse =
            |second: &str| parse_lvm_live(&two_entries(LVM_LIVE_FORMAT, "lvs", &first, second));
        assert_eq!(parse(good).unwrap().len(), 2);

        let fields = "lvs[1]: lv, path, pool, run and why";
        let values = "lvs[1]: lv and pool VG/NAME, run a run's stamp";
        for key in ["lv", "path", "pool", "run", "why"] {
            let text = good.replace(&format!("\"{key}\""), "\"x\"");
            assert_eq!(parse(&text), Err(fields.into()), "{key}");
        }
        for name in ["", "b", "/b", "vg/", "vg/b/c", "vg//b"] {
            for whole in ["vg/b", "vg/pool"] {
                let text = good.replace(whole, name);
                assert_eq!(parse(&text), Err(values.into()), "{whole} {name}");
            }
        }
        assert_eq!(
            parse(&good.replace("20261221-101500", "x")),
            Err(values.into())
        );
        assert_eq!(parse(&first), Err("lvs[1]: vg/a twice".into()));
        assert_eq!(parse(&first.replace("vg/pool", "x")), Err(values.into()));
    }

    // The directory and its files.

    #[test]
    fn a_directory_made() {
        let t = TempDir::new("bkob-state-dir");
        let d = t.path().join("d");
        assert_eq!(check_dir(&d), Ok(false));
        // The second time it is there.
        for _ in 0..2 {
            ensure_dir(&d).unwrap();
            assert_eq!((check_dir(&d), mode(&d)), (Ok(true), 0o700));
        }
    }

    #[test]
    fn not_a_directory() {
        let (t, d) = set_up();
        let link = t.path().join("link");
        symlink(&d, &link).unwrap();
        let file = d.join(PASSWORD);
        for p in [&link, &file] {
            let why = Err(format!("{} isn't a directory", p.display()));
            assert_eq!(check_dir(p), why);
            assert_eq!(ensure_dir(p).map(|()| true), why);
            assert_eq!(write_file(p, "x", b"").map(|()| true), why);
        }
        // One that can't be looked at isn't taken for a missing one.
        let under = file.join("x");
        let why = format!("{}: {}", under.display(), look_error(&under));
        assert_eq!(check_dir(&under), Err(why));
    }

    /// Refused, not closed.
    #[test]
    fn a_directory_open_to_others() {
        let (_t, d) = set_up();
        for bits in [0o701, 0o710, 0o1770] {
            chmod(&d, bits);
            let why = format!(
                "{} is open to other users (mode {bits:04o}): it must be 0700",
                d.display()
            );
            assert_eq!(check_dir(&d), Err(why.clone()));
            assert_eq!(ensure_dir(&d), Err(why.clone()));
            assert_eq!(replace_all(&d, &[], &[]), Err(why));
            assert_eq!(mode(&d), bits);
        }
        chmod(&d, 0o500);
        assert_eq!(check_dir(&d), Ok(true));
        // Its files can be removed again.
        chmod(&d, 0o700);
    }

    /// `/` is another user's, or (the tests run as root) open to others.
    #[test]
    fn another_users_directory() {
        let (me, root) = (bko_holt::sys::euid(), fs::metadata("/").unwrap());
        let why = if root.uid() == me {
            let bits = root.mode() & 0o7777;
            format!("/ is open to other users (mode {bits:04o}): it must be 0700")
        } else {
            format!("/ belongs to user {}, not {me}", root.uid())
        };
        assert_eq!(check_dir(Path::new("/")), Err(why));
    }

    #[test]
    fn a_directory_that_cant_be_made() {
        let t = TempDir::new("bkob-state-parent");
        let d = t.path().join("none").join("d");
        let why = fs::create_dir(&d).unwrap_err();
        let said = Err(format!("can't make {}: {why}", d.display()));
        assert_eq!(ensure_dir(&d), said);
        assert_eq!(write_file(&d, "x", b""), said);
        assert_eq!(replace_all(&d, &[], &[]), said);
    }

    /// What both `secret_meta` and `read_own` say of NAME in D.
    fn file_refused(d: &Path, name: &str) -> String {
        let why = secret_meta(d, name).unwrap_err();
        assert_eq!(read_own(d, name, 9), Err(why.clone()));
        why
    }

    #[test]
    fn a_file_that_isnt_there() {
        let (_t, d) = set_up();
        assert!(secret_meta(&d, "none").unwrap().is_none());
        assert_eq!(read_own(&d, "none", 9), Ok(None));
        assert_eq!(read_state_file(&d, "none"), Ok(None));
        // One that can't be looked at isn't taken for a missing one.
        let under = d.join("password/x");
        assert_eq!(
            file_refused(&d, "password/x"),
            format!("{}: {}", under.display(), look_error(&under))
        );
    }

    #[test]
    fn plain_files_only() {
        let (_t, d) = set_up();
        assert_eq!(secret_meta(&d, PASSWORD).unwrap().unwrap().len(), 9);
        symlink(d.join(PASSWORD), d.join("link")).unwrap();
        symlink("nowhere", d.join("dangling")).unwrap();
        // The kind is said before the mode.
        fs::create_dir(d.join("folder")).unwrap();
        chmod(&d.join("folder"), 0o755);
        for name in ["link", "dangling", "folder"] {
            let p = d.join(name);
            assert_eq!(
                file_refused(&d, name),
                format!("{} isn't a plain file", p.display())
            );
        }
    }

    #[test]
    fn a_file_open_to_others() {
        let (_t, d) = set_up();
        let p = d.join(PASSWORD);
        for bits in [0o601, 0o604, 0o640, 0o4620] {
            chmod(&p, bits);
            assert_eq!(
                file_refused(&d, PASSWORD),
                format!(
                    "{} is open to other users (mode {bits:04o}): it must be 0600",
                    p.display()
                )
            );
        }
    }

    #[test]
    fn files_read_up_to_a_size() {
        let (_t, d) = set_up();
        let p = d.join(PASSWORD);
        assert_eq!(read_own(&d, PASSWORD, 9), Ok(Some("old horse".into())));
        assert_eq!(
            read_own(&d, PASSWORD, 8),
            Err(format!("{} is over 8 bytes", p.display()))
        );
        write_file(&d, PASSWORD, b"\xff").unwrap();
        let why = fs::read_to_string(&p).unwrap_err();
        assert_eq!(
            read_own(&d, PASSWORD, 9),
            Err(format!("{}: {why}", p.display()))
        );

        // 64 MiB and a byte, all of it a hole.
        write_file(&d, "big", b"").unwrap();
        assert_eq!(read_state_file(&d, "big"), Ok(Some(String::new())));
        let big = fs::OpenOptions::new()
            .write(true)
            .open(d.join("big"))
            .unwrap();
        big.set_len(67_108_865).unwrap();
        assert_eq!(
            read_state_file(&d, "big"),
            Err(format!(
                "{} is over 67108864 bytes",
                d.join("big").display()
            ))
        );
    }

    /// One that holds more than its size says (as /proc's do: a size of 0) is
    /// still read only up to the limit.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_longer_than_its_size() {
        let (d, name) = (Path::new("/proc/self"), "personality");
        let text = read(d, name);
        let len = text.len() as u64;
        assert_eq!(secret_meta(d, name).unwrap().unwrap().len(), 0);
        assert_eq!(read_own(d, name, len), Ok(Some(text)));
        assert_eq!(
            read_own(d, name, len - 1),
            Err(format!("/proc/self/personality is over {} bytes", len - 1))
        );
    }

    /// A write is a new file: what was at NAME, or left at NAME.new, isn't
    /// written through.
    #[test]
    fn files_written_anew() {
        let (_t, d) = set_up();
        let before = fs::File::open(d.join(PASSWORD)).unwrap();
        symlink(d.join(CONFIG), d.join("password.new")).unwrap();
        let config = read(&d, CONFIG);
        chmod(&d.join(PASSWORD), 0o644);
        write_file(&d, PASSWORD, b"new horse").unwrap();
        assert_eq!(read(&d, PASSWORD), "new horse");
        assert_eq!(mode(&d.join(PASSWORD)), 0o600);
        assert_eq!(read(&d, CONFIG), config);
        assert_eq!(left_in(before), b"old horse");
        assert_eq!(files(&d).len(), 3);
    }

    #[test]
    fn a_write_that_fails() {
        let (_t, d) = set_up();
        let p = d.join("f");
        // NAME.new can't be cleared: it stays, and nothing is written.
        let new = d.join("f.new");
        fs::create_dir(&new).unwrap();
        let why = folder_error(&new);
        assert_eq!(
            write_file(&d, "f", b"x"),
            Err(format!("can't write {}: {why}", p.display()))
        );
        assert!(new.is_dir() && !p.exists());
        fs::remove_dir(&new).unwrap();
        // NAME is a folder: the rename fails, and NAME.new goes.
        fs::create_dir(&p).unwrap();
        let probe = d.join("probe");
        fs::write(&probe, "").unwrap();
        let why = fs::rename(&probe, &p).unwrap_err();
        fs::remove_file(&probe).unwrap();
        assert_eq!(
            write_file(&d, "f", b"x"),
            Err(format!("can't write {}: {why}", p.display()))
        );
        assert!(p.is_dir() && !new.exists());
    }

    #[test]
    fn files_removed() {
        let (_t, d) = set_up();
        remove_file(&d, PASSWORD).unwrap();
        assert!(!d.join(PASSWORD).exists());
        remove_file(&d, PASSWORD).unwrap();
        remove_file(&d.join("none"), PASSWORD).unwrap();
        let p = d.join("folder");
        fs::create_dir(&p).unwrap();
        let why = folder_error(&p);
        assert_eq!(
            remove_file(&d, "folder"),
            Err(format!("can't remove {}: {why}", p.display()))
        );
    }

    // Several files changed as one.

    const SECRETS: [&str; 2] = [PASSWORD, REST_URL];

    fn write(text: &str) -> Change {
        Change::Write(text.into())
    }

    /// A setup's changes, on `set_up`'s files: one more file, one other, one
    /// gone, and config.json last.
    fn new_setup(pw: &str) -> [(&'static str, Change); 4] {
        [
            (REST_URL, write("new url")),
            (PASSWORD, write(pw)),
            (INSTALL_ID, Change::Remove),
            (CONFIG, write("{}")),
        ]
    }

    fn a_bad_disk() -> io::Error {
        io::Error::other("a bad disk")
    }

    /// `new_setup` made in D with every rename from one of FAILING failing;
    /// what it gave, and the renames asked for, in order: comparing them pins
    /// the order of the changes and of their undoing.
    fn setup_failing(d: &Path, pw: &str, failing: &[&str]) -> (Result<(), String>, Vec<String>) {
        let asked = RefCell::new(Vec::new());
        let result = replace_all_by(d, &new_setup(pw), &SECRETS, &|from, to| {
            let name = |p: &Path| {
                assert_eq!(p.parent(), Some(d));
                p.file_name().unwrap().to_str().unwrap().to_string()
            };
            asked
                .borrow_mut()
                .push(format!("{} to {}", name(from), name(to)));
            if failing.contains(&name(from).as_str()) {
                return Err(a_bad_disk());
            }
            fs::rename(from, to)
        });
        (result, asked.into_inner())
    }

    const STAGED_CONFIG: &str = "config.json.staged";

    #[test]
    fn replaced_as_one() {
        let (_t, d) = set_up();
        // Both held open: the password's blocks are zeroed, not the others'.
        let password = fs::File::open(d.join(PASSWORD)).unwrap();
        let id = fs::File::open(d.join(INSTALL_ID)).unwrap();
        let (result, renames) = setup_failing(&d, "new horse", &[]);
        assert_eq!(result, Ok(()));
        assert_eq!(
            renames,
            [
                "rest-url.staged to rest-url",
                "password.staged to password",
                "config.json.staged to config.json",
            ]
        );
        assert_eq!(
            files(&d),
            [
                (CONFIG, "{}"),
                (PASSWORD, "new horse"),
                (REST_URL, "new url")
            ]
            .map(|(n, t)| (n.to_string(), t.to_string()))
        );
        for name in [CONFIG, PASSWORD, REST_URL] {
            assert_eq!(mode(&d.join(name)), 0o600, "{name}");
        }
        assert_eq!(left_in(password), [0; 9]);
        assert_eq!(left_in(id), format!("{ID}\n").as_bytes());
    }

    #[test]
    fn nothing_to_replace() {
        let t = TempDir::new("bkob-state-made");
        let d = t.path().join("d");
        replace_all(&d, &[], &[]).unwrap();
        assert_eq!(mode(&d), 0o700);
        replace_all(&d, &[(PASSWORD, Change::Remove)], &SECRETS).unwrap();
        assert_eq!(files(&d), []);
    }

    /// Before the first rename every new file is written, and every earlier
    /// one held.
    #[test]
    fn all_is_staged_first() {
        let (_t, d) = set_up();
        let before = files(&d);
        let first = RefCell::new(None);
        replace_all_by(&d, &new_setup("new horse"), &SECRETS, &|from, to| {
            first.borrow_mut().get_or_insert_with(|| {
                for name in [CONFIG, PASSWORD, INSTALL_ID] {
                    let inode = |p: PathBuf| fs::symlink_metadata(p).unwrap().ino();
                    let held = d.join(format!("{name}.old"));
                    assert_eq!(inode(held), inode(d.join(name)), "{name}");
                }
                assert_eq!(mode(&d.join("password.staged")), 0o600);
                files(&d)
            });
            fs::rename(from, to)
        })
        .unwrap();
        let mut want = before.clone();
        want.extend(before.iter().map(|(n, t)| (format!("{n}.old"), t.clone())));
        for (name, text) in [
            (REST_URL, "new url"),
            (PASSWORD, "new horse"),
            (CONFIG, "{}"),
        ] {
            want.push((format!("{name}.staged"), text.into()));
        }
        want.sort();
        assert_eq!(first.into_inner(), Some(want));
    }

    #[test]
    fn a_file_that_cant_be_staged() {
        let (_t, d) = set_up();
        fs::remove_file(d.join(CONFIG)).unwrap();
        fs::create_dir(d.join(CONFIG)).unwrap();
        let before = files(&d);
        let (result, renames) = setup_failing(&d, "new horse", &[]);
        assert_eq!(
            result,
            Err(format!(
                "can't write {}: not a plain file",
                d.join(CONFIG).display()
            ))
        );
        assert!(renames.is_empty());
        assert_eq!(files(&d), before);
        // Nor can one whose staging place is taken; that stays.
        fs::remove_dir(d.join(CONFIG)).unwrap();
        fs::create_dir(d.join("password.staged")).unwrap();
        let before = files(&d);
        let e = setup_failing(&d, "new horse", &[]).0.unwrap_err();
        let p = d.join(PASSWORD);
        assert!(
            e.starts_with(&format!("can't write {}: ", p.display())),
            "{e}"
        );
        assert_eq!(files(&d), before);
    }

    /// A name no file can have isn't taken for one that isn't there.
    #[test]
    fn a_name_that_cant_be_looked_at() {
        let (_t, d) = set_up();
        let long = "x".repeat(300);
        let p = d.join(&long);
        assert_eq!(
            replace_all(&d, &[(&long, Change::Remove)], &[]),
            Err(format!("can't write {}: {}", p.display(), look_error(&p)))
        );
    }

    #[test]
    fn a_change_that_fails_undoes_the_rest() {
        let (_t, d) = set_up();
        let before = files(&d);
        let said = |name: &str| {
            Err(format!(
                "can't put {} in place: a bad disk; the earlier files are back",
                d.join(name).display()
            ))
        };
        let (result, renames) = setup_failing(&d, "new horse", &[STAGED_CONFIG]);
        assert_eq!(result, said(CONFIG));
        assert_eq!(
            renames,
            [
                "rest-url.staged to rest-url",
                "password.staged to password",
                "config.json.staged to config.json",
                "password.old to password",
                "install-id.old to install-id",
            ]
        );
        assert_eq!(files(&d), before);
        // The first of them: nothing to undo.
        let (result, renames) = setup_failing(&d, "new horse", &["rest-url.staged"]);
        assert_eq!(result, said(REST_URL));
        assert_eq!(renames, ["rest-url.staged to rest-url"]);
        assert_eq!(files(&d), before);
    }

    /// The new files that are dropped: a secret's zeroed, whether it was in
    /// place already or not, another's not.
    #[test]
    fn dropped_secrets_are_zeroed() {
        let (_t, d) = set_up();
        let new = RefCell::new(Vec::new());
        replace_all_by(&d, &new_setup("new horse"), &SECRETS, &|from, to| {
            if to.ends_with(PASSWORD) {
                for name in [REST_URL, "password.staged", STAGED_CONFIG] {
                    new.borrow_mut().push(fs::File::open(d.join(name)).unwrap());
                }
                return Err(a_bad_disk());
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        let left: Vec<_> = new.into_inner().into_iter().map(left_in).collect();
        assert_eq!(left, [vec![0; 7], vec![0; 9], b"{}".to_vec()]);
    }

    /// A removal that fails, and a new file that can't be taken away again.
    #[test]
    fn faults_of_removals() {
        let (_t, d) = set_up();
        let folder = |name: &str| {
            fs::remove_file(d.join(name)).unwrap();
            fs::create_dir(d.join(name)).unwrap();
        };
        let e = replace_all_by(&d, &new_setup("new horse"), &SECRETS, &|from, to| {
            fs::rename(from, to)?;
            if from.ends_with("password.staged") {
                folder(REST_URL);
                folder(INSTALL_ID);
            }
            Ok(())
        })
        .unwrap_err();
        let (url, id) = (d.join(REST_URL), d.join(INSTALL_ID));
        assert_eq!(
            e,
            format!(
                "can't put {} in place: {}; not all is as it was, and runs may fail until it is: {} is new and couldn't be removed ({}): remove it",
                id.display(),
                folder_error(&id),
                url.display(),
                folder_error(&url)
            )
        );
        assert_eq!(read(&d, PASSWORD), "old horse");
        assert_eq!(read(&d, STAGED_CONFIG), "{}");
        // The earlier install ID is still held.
        assert_eq!(read(&d, "install-id.old"), format!("{ID}\n"));
    }

    /// D is moved to AWAY before the first change: nothing is changed.
    #[test]
    fn a_first_sync_that_fails() {
        let (t, d) = set_up();
        let away = t.path().join("away");
        // The only rename puts a leftover back; a removal stages nothing.
        put(&d, "sequence.old", "1");
        put(&d, "sequence.staged", "2");
        let e = replace_all_by(&d, &[(SEQUENCE, Change::Remove)], &[], &|from, to| {
            fs::rename(from, to)?;
            fs::rename(&d, &away)
        })
        .unwrap_err();
        assert_eq!(e, format!("{}: {}", d.display(), look_error(&d)));
        assert_eq!(read(&away, SEQUENCE), "1");
    }

    /// D is moved to AWAY after the last change: the new files stay, and the
    /// earlier ones are still held.
    #[test]
    fn a_last_sync_that_fails() {
        let (t, d) = set_up();
        let away = t.path().join("away");
        let e = replace_all_by(&d, &new_setup("new horse"), &SECRETS, &|from, to| {
            fs::rename(from, to)?;
            if to.ends_with(CONFIG) {
                fs::rename(&d, &away)?;
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(e, format!("{}: {}", d.display(), look_error(&d)));
        assert_eq!(read(&away, CONFIG), "{}");
        assert_eq!(read(&away, PASSWORD), "new horse");
        assert_eq!(read(&away, "password.old"), "old horse");
    }

    /// What `new_setup` says when, as config.json is to be put in place, D is
    /// moved away, THEN is done, and the rename fails.
    fn moved_away(t: &TempDir, d: &Path, then: impl Fn()) -> String {
        replace_all_by(d, &new_setup("new horse"), &SECRETS, &|from, to| {
            if to.ends_with(CONFIG) {
                fs::rename(d, t.path().join("away"))?;
                then();
                return Err(a_bad_disk());
            }
            fs::rename(from, to)
        })
        .unwrap_err()
    }

    #[test]
    fn a_sync_that_fails_after_undoing() {
        let (t, d) = set_up();
        let e = moved_away(&t, &d, || {});
        assert_eq!(
            e,
            format!(
                "can't put {} in place: a bad disk; not all is as it was, and runs may fail until it is: {} couldn't be synced ({})",
                d.join(CONFIG).display(),
                d.display(),
                look_error(&d)
            )
        );
    }

    /// Every new file that can't be looked at is named, in the order given.
    #[test]
    fn a_file_in_the_directorys_place() {
        let (t, d) = set_up();
        let e = moved_away(&t, &d, || fs::write(&d, "").unwrap());
        let left = [REST_URL, PASSWORD, INSTALL_ID].map(|name| {
            let p = d.join(name);
            format!(
                "{} is new and couldn't be removed ({}): remove it",
                p.display(),
                look_error(&p)
            )
        });
        assert_eq!(
            e,
            format!(
                "can't put {} in place: a bad disk; not all is as it was, and runs may fail until it is: {}",
                d.join(CONFIG).display(),
                left.join("; ")
            )
        );
    }

    /// A file that can't be put back is kept, and named with what to do; the
    /// next setup puts it back before it changes anything.
    #[test]
    fn a_file_that_cant_be_put_back_is_kept() {
        let (_t, d) = set_up();
        let before = files(&d);
        let (old, p) = (d.join("password.old"), d.join(PASSWORD));
        let broken = [STAGED_CONFIG, "password.old"];
        let (result, _) = setup_failing(&d, "new horse", &broken);
        assert_eq!(
            result,
            Err(format!(
                "can't put {} in place: a bad disk; not all is as it was, and runs may fail until it is: the earlier password couldn't be put back (a bad disk) and is kept as {}: rename it to {}",
                d.join(CONFIG).display(),
                old.display(),
                p.display()
            ))
        );
        // The rest is back; config.json's new file tells the next setup, and
        // its held copy stays with it.
        let mut kept = before.clone();
        kept.retain(|(name, _)| name != PASSWORD);
        kept.push(("config.json.old".into(), read(&d, CONFIG)));
        kept.extend(
            [
                (PASSWORD, "new horse"),
                ("password.old", "old horse"),
                (STAGED_CONFIG, "{}"),
            ]
            .map(|(n, t)| (n.to_string(), t.to_string())),
        );
        kept.sort();
        assert_eq!(files(&d), kept.as_slice());

        // Still not to be put back: nothing is changed.
        let (result, renames) = setup_failing(&d, "third horse", &broken);
        assert_eq!(
            result,
            Err(format!(
                "{} is the earlier password, kept by a setup that stopped, and can't be put back (a bad disk): rename it to {}, then run setup again",
                old.display(),
                p.display()
            ))
        );
        assert_eq!(renames, ["password.old to password"]);
        assert_eq!(files(&d), kept);

        // Put back first: a setup that fails too leaves it in place.
        let (result, renames) = setup_failing(&d, "third horse", &[STAGED_CONFIG]);
        assert!(
            result
                .unwrap_err()
                .ends_with("; the earlier files are back")
        );
        assert_eq!(renames[0], "password.old to password");
        assert_eq!(files(&d), before);
    }

    #[test]
    fn every_file_not_put_back_is_named() {
        let (_t, d) = set_up();
        let failing = [STAGED_CONFIG, "password.old", "install-id.old"];
        let e = setup_failing(&d, "new horse", &failing).0.unwrap_err();
        let kept = |name: &str| {
            format!(
                "the earlier {name} couldn't be put back (a bad disk) and is kept as {}.old: rename it to {0}",
                d.join(name).display()
            )
        };
        let both = format!(" until it is: {}; {}", kept(PASSWORD), kept(INSTALL_ID));
        assert!(e.ends_with(&both), "{e}");
    }

    /// Killed once all was in place: the held copies only go, zeroed.  With
    /// or without a config.json before.
    #[test]
    fn leftovers_of_a_setup_that_was_done() {
        for first in [false, true] {
            let (_t, d) = set_up();
            if first {
                fs::remove_file(d.join(CONFIG)).unwrap();
            }
            let before = files(&d);
            fs::write(d.join("password.old"), "older").unwrap();
            fs::write(d.join("install-id.old"), "older").unwrap();
            fs::write(d.join("password.staged"), "newer").unwrap();
            let left = ["password.old", "install-id.old", "password.staged"]
                .map(|name| fs::File::open(d.join(name)).unwrap());
            let (result, renames) = setup_failing(&d, "new horse", &["rest-url.staged"]);
            assert!(
                result
                    .unwrap_err()
                    .ends_with("; the earlier files are back")
            );
            assert_eq!(renames, ["rest-url.staged to rest-url"]);
            assert_eq!(files(&d), before);
            for f in left {
                assert_eq!(left_in(f), [0; 5]);
            }
        }
    }

    /// Killed before config.json was in place: the earlier files go back,
    /// one that was removed too.
    #[test]
    fn leftovers_of_a_setup_that_wasnt_done() {
        for first in [false, true] {
            let (_t, d) = set_up();
            if first {
                fs::remove_file(d.join(CONFIG)).unwrap();
            }
            let before = files(&d);
            fs::rename(d.join(PASSWORD), d.join("password.old")).unwrap();
            fs::rename(d.join(INSTALL_ID), d.join("install-id.old")).unwrap();
            fs::write(d.join(PASSWORD), "new horse").unwrap();
            fs::write(d.join(STAGED_CONFIG), "{}").unwrap();
            let (result, renames) = setup_failing(&d, "third horse", &["rest-url.staged"]);
            assert!(
                result
                    .unwrap_err()
                    .ends_with("; the earlier files are back")
            );
            assert_eq!(
                renames,
                [
                    "password.old to password",
                    "install-id.old to install-id",
                    "rest-url.staged to rest-url",
                ]
            );
            assert_eq!(files(&d), before);
        }
    }

    /// Killed while the files were staged: a held copy is the file itself,
    /// so it is unlinked, never zeroed or renamed.
    #[test]
    fn a_held_copy_that_is_the_file_itself() {
        for staged in [false, true] {
            let (_t, d) = set_up();
            let before = files(&d);
            fs::hard_link(d.join(PASSWORD), d.join("password.old")).unwrap();
            if staged {
                fs::write(d.join(STAGED_CONFIG), "{}").unwrap();
            }
            let (result, renames) = setup_failing(&d, "new horse", &["rest-url.staged"]);
            assert!(
                result
                    .unwrap_err()
                    .ends_with("; the earlier files are back")
            );
            assert_eq!(renames, ["rest-url.staged to rest-url"]);
            assert_eq!(files(&d), before);
        }
    }

    /// Only the last change's new file tells: another's is a leftover.
    #[test]
    fn another_staged_file_tells_nothing() {
        let (_t, d) = set_up();
        fs::write(d.join("password.old"), "older").unwrap();
        fs::write(d.join("password.staged"), "newer").unwrap();
        let (result, renames) = setup_failing(&d, "new horse", &["password.old"]);
        assert_eq!(result, Ok(()));
        assert_eq!(renames.len(), 3);
        assert_eq!(read(&d, PASSWORD), "new horse");
    }

    /// A link left at a staging place, or in a file's place, isn't followed.
    #[test]
    fn links_arent_followed() {
        let (_t, d) = set_up();
        let config = read(&d, CONFIG);
        symlink(d.join(CONFIG), d.join("password.staged")).unwrap();
        symlink(d.join(CONFIG), d.join("password.old")).unwrap();
        let changes = [(PASSWORD, write("new horse")), (SEQUENCE, Change::Remove)];
        replace_all(&d, &changes, &SECRETS).unwrap();
        assert_eq!(
            (read(&d, PASSWORD), read(&d, CONFIG)),
            ("new horse".into(), config)
        );
        assert_eq!(files(&d).len(), 3);

        symlink(d.join(CONFIG), d.join(REST_URL)).unwrap();
        assert_eq!(
            replace_all(&d, &[(REST_URL, Change::Remove)], &SECRETS),
            Err(format!(
                "can't write {}: not a plain file",
                d.join(REST_URL).display()
            ))
        );
    }
}
