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

    /// A set-up state directory in a new temporary directory.
    fn set_up(t: &bko_holt::testutil::TempDir) -> PathBuf {
        let d = t.path().join("backotter");
        let c = Config::parse(&minimal()).unwrap();
        write_config(&d, &c).unwrap();
        write_install_id(
            &d,
            &InstallId::parse("0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0").unwrap(),
        )
        .unwrap();
        write_file(&d, PASSWORD, b"correct horse").unwrap();
        d
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().mode() & 0o7777
    }

    #[test]
    fn lvm_live() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-lvm");
        let d = set_up(&t);
        assert!(load(&d).unwrap().lvm_live.is_empty());
        let held = HeldLv {
            lv: "vg/srv".into(),
            path: "/srv".into(),
            pool: "vg/pool".into(),
            run: "20261221-101500".into(),
            why: "its data is 90.12% full".into(),
        };
        write_lvm_live(&d, std::slice::from_ref(&held)).unwrap();
        assert_eq!(mode(&d.join(LVM_LIVE)), 0o600);
        assert_eq!(load(&d).unwrap().lvm_live, std::slice::from_ref(&held));
        // Damaged: the run stops, naming it and setup.
        write_file(&d, LVM_LIVE, b"{}").unwrap();
        let e = load(&d).unwrap_err();
        assert!(
            e.text.contains("lvm-live") && e.text.contains("setup again"),
            "{}",
            e.text
        );
        for bad in [
            r#"{"format":"bko-backup-lvm-live","schema":1,"lvs":[{"lv":"srv","path":"/srv","pool":"vg/pool","run":"20261221-101500","why":"w"}]}"#,
            r#"{"format":"bko-backup-lvm-live","schema":1,"lvs":[{"lv":"vg/srv","path":"/srv","pool":"vg/pool","run":"yesterday","why":"w"}]}"#,
            r#"{"format":"bko-backup-lvm-live","schema":1,"lvs":[{"lv":"vg/srv","path":"/srv","pool":"vg/pool","run":"20261221-101500","why":"w"},{"lv":"vg/srv","path":"/srv","pool":"vg/pool","run":"20261221-101500","why":"w"}]}"#,
        ] {
            assert!(parse_lvm_live(bad).is_err(), "{bad}");
        }
        write_lvm_live(&d, &[]).unwrap();
        assert!(!d.join(LVM_LIVE).exists());
        assert!(load(&d).unwrap().lvm_live.is_empty());
    }

    #[test]
    fn replaced_as_one() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-all");
        let d = set_up(&t);
        write_file(&d, REST_URL, b"rest:http://u:p@h/x").unwrap();
        // The earlier password, held open: its inode is zeroed after.
        let old_pw = std::fs::File::open(d.join(PASSWORD)).unwrap();
        replace_all(
            &d,
            &[
                (PASSWORD, Change::Write(b"new horse".to_vec())),
                (REST_URL, Change::Remove),
                (CONFIG, Change::Write(minimal().into_bytes())),
            ],
            &[PASSWORD, REST_URL],
        )
        .unwrap();
        assert_eq!(std::fs::read(d.join(PASSWORD)).unwrap(), b"new horse");
        assert_eq!(mode(&d.join(PASSWORD)), 0o600);
        assert!(!d.join(REST_URL).exists());
        let mut was = Vec::new();
        std::io::Read::read_to_end(&mut &old_pw, &mut was).unwrap();
        assert!(was.iter().all(|b| *b == 0), "the earlier password zeroed");
        let names: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| Path::new(n)
                .extension()
                .is_none_or(|e| e != "old" && e != "staged")),
            "{names:?}"
        );
        // A rename that fails (CONFIG's place a folder): the earlier files
        // back, the password with them.
        std::fs::remove_file(d.join(CONFIG)).unwrap();
        std::fs::create_dir(d.join(CONFIG)).unwrap();
        std::fs::write(d.join(CONFIG).join("x"), b"x").unwrap();
        let e = replace_all(
            &d,
            &[
                (INSTALL_ID, Change::Write(b"x\n".to_vec())),
                (PASSWORD, Change::Write(b"third horse".to_vec())),
                (CONFIG, Change::Write(b"{}".to_vec())),
            ],
            &[PASSWORD],
        )
        .unwrap_err();
        assert!(e.contains(CONFIG), "{e}");
        assert_eq!(std::fs::read(d.join(PASSWORD)).unwrap(), b"new horse");
        assert_eq!(
            std::fs::read_to_string(d.join(INSTALL_ID)).unwrap(),
            "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0\n"
        );
        let names: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| Path::new(n)
                .extension()
                .is_none_or(|e| e != "old" && e != "staged")),
            "{names:?}"
        );
    }

    /// A file that can't be put back is kept, and named with what to do;
    /// the next setup puts it back before it changes anything.
    #[test]
    fn a_file_that_cant_be_put_back_is_kept() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-kept");
        let d = set_up(&t);
        std::fs::write(d.join(PASSWORD), b"old horse").unwrap();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        let config = read(CONFIG);
        let new = |pw: &str| {
            [
                (REST_URL, Change::Write(b"rest:http://u:p@h/x".to_vec())),
                (PASSWORD, Change::Write(pw.as_bytes().to_vec())),
                (CONFIG, Change::Write(b"{}".to_vec())),
            ]
        };
        let secrets = [PASSWORD, REST_URL];
        // config.json can't be put in place; the rest goes back.
        let eio = || Err(std::io::Error::other("a bad disk"));
        let e = replace_all_by(&d, &new("new horse"), &secrets, &|from, to| {
            if to.ends_with(CONFIG) {
                return eio();
            }
            std::fs::rename(from, to)
        })
        .unwrap_err();
        assert!(e.ends_with("a bad disk; the earlier files are back"), "{e}");
        assert_eq!((read(PASSWORD), read(CONFIG)), ("old horse".into(), config));
        assert!(!d.join(REST_URL).exists() && !d.join("password.old").exists());
        // Nor can the password be put back, nor the new rest-url (a folder
        // now) be removed.
        let broken = |from: &Path, to: &Path| {
            if to.ends_with(CONFIG) {
                std::fs::remove_file(d.join(REST_URL)).unwrap();
                std::fs::create_dir(d.join(REST_URL)).unwrap();
                return eio();
            }
            if from.ends_with("password.old") {
                return eio();
            }
            std::fs::rename(from, to)
        };
        let e = replace_all_by(&d, &new("new horse"), &secrets, &broken).unwrap_err();
        assert!(!e.contains("the earlier files are back"), "{e}");
        let (old, p) = (d.join("password.old"), d.join(PASSWORD));
        let rename = format!("kept as {}: rename it to {}", old.display(), p.display());
        assert!(e.contains(&rename), "{e}");
        let rest = format!(
            "{} is new and couldn't be removed",
            d.join(REST_URL).display()
        );
        assert!(e.contains(&rest), "{e}");
        assert_eq!(read("password.old"), "old horse");
        assert!(d.join("config.json.staged").exists());
        std::fs::remove_dir(d.join(REST_URL)).unwrap();
        // Setup again: still not to be put back, so nothing is changed.
        let e = replace_all_by(&d, &new("third horse"), &secrets, &broken).unwrap_err();
        assert!(e.contains("rename it to"), "{e}");
        assert_eq!(read("password.old"), "old horse");
        // Put back first: a setup that fails too leaves it in place.
        let e = replace_all_by(&d, &new("third horse"), &secrets, &|from, to| {
            if to.ends_with(CONFIG) {
                return eio();
            }
            std::fs::rename(from, to)
        })
        .unwrap_err();
        assert!(e.ends_with("the earlier files are back"), "{e}");
        assert_eq!(read(PASSWORD), "old horse");
        assert!(!d.join("config.json.staged").exists());
        // One killed once all was in place: the held copies only go.
        std::fs::write(d.join("password.old"), b"older").unwrap();
        std::fs::write(d.join("config.json.old"), b"older").unwrap();
        let e = replace_all_by(&d, &new("third horse"), &secrets, &|_, _| eio()).unwrap_err();
        assert!(e.ends_with("the earlier files are back"), "{e}");
        assert_eq!(read(PASSWORD), "old horse");
        replace_all(&d, &new("third horse"), &secrets).unwrap();
        assert_eq!(
            (read(PASSWORD), read(CONFIG)),
            ("third horse".into(), "{}".into())
        );
        assert!(!d.join("password.old").exists());
    }

    /// With no config.json before: a change that was complete isn't undone
    /// by the next setup, one that wasn't is.
    #[test]
    fn a_first_config_tells_too() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-first");
        let d = set_up(&t);
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        let new = |pw: &str| {
            [
                (PASSWORD, Change::Write(pw.as_bytes().to_vec())),
                (CONFIG, Change::Write(b"{}".to_vec())),
            ]
        };
        let fails = |pw: &str| {
            replace_all_by(&d, &new(pw), &[PASSWORD], &|from, to| {
                if to.ends_with(CONFIG) {
                    return Err(std::io::Error::other("a bad disk"));
                }
                std::fs::rename(from, to)
            })
            .unwrap_err()
        };
        // Killed once all was in place, the earlier password still held
        // (or zeroed already).
        std::fs::remove_file(d.join(CONFIG)).unwrap();
        replace_all(&d, &new("new horse"), &[PASSWORD]).unwrap();
        std::fs::write(d.join("password.old"), b"\0\0\0").unwrap();
        let e = fails("third horse");
        assert!(e.ends_with("the earlier files are back"), "{e}");
        assert_eq!(read(PASSWORD), "new horse");
        // Killed before config.json was in place: the earlier one is back.
        std::fs::remove_file(d.join(CONFIG)).unwrap();
        std::fs::write(d.join("password.old"), b"old horse").unwrap();
        std::fs::write(d.join("config.json.staged"), b"{}").unwrap();
        fails("third horse");
        assert_eq!(read(PASSWORD), "old horse");
        assert!(!d.join(CONFIG).exists() && !d.join("config.json.staged").exists());
    }

    #[test]
    fn written_then_read() {
        let t = bko_holt::testutil::TempDir::new("bkob-state");
        let d = set_up(&t);
        assert_eq!(mode(&d), 0o700);
        for f in [CONFIG, INSTALL_ID, PASSWORD] {
            assert_eq!(mode(&d.join(f)), 0o600, "{f}");
        }
        let s = load(&d).unwrap();
        assert_eq!(
            s.install_id.as_str(),
            "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
        );
        assert_eq!(s.sequence, 0);
        assert_eq!(s.layouts_since, None);
        assert!(s.sticks.is_empty() && !s.rest_login);
        assert_eq!(s.password_file(), d.join("password"));
        assert_eq!(s.rest_url_file(), None);

        write_sequence(&d, 41).unwrap();
        write_sequence(&d, 42).unwrap();
        write_layouts_since(&d, REPO_ID, "2026-12-01T02:00:03Z").unwrap();
        let sticks = vec![StickWrite {
            stick_id: "11111111-2222-4333-8444-555555555555".into(),
            written: "2026-12-02T03:04:05Z".into(),
            sequence: 42,
        }];
        write_sticks(&d, &sticks).unwrap();
        let s = load(&d).unwrap();
        assert_eq!(s.sequence, 42);
        assert_eq!(s.layouts_since.as_deref(), Some("2026-12-01T02:00:03Z"));
        assert_eq!(s.sticks, sticks);
        assert!(!d.join("sequence.new").exists());

        // Another repository's time is not this one's.
        write_layouts_since(&d, &"0".repeat(64), "2026-12-01T02:00:03Z").unwrap();
        assert_eq!(load(&d).unwrap().layouts_since, None);
        assert!(write_layouts_since(&d, REPO_ID, "yesterday").is_err());
    }

    #[test]
    fn not_set_up_yet() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-none");
        let d = t.path().join("backotter");
        let e = load(&d).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Usage, "not_set_up"));
        ensure_dir(&d).unwrap();
        let e = load(&d).unwrap_err();
        assert_eq!(e.code, "not_set_up");
        assert!(e.text.contains("no config.json"), "{}", e.text);
    }

    #[test]
    fn refusals() {
        let t = bko_holt::testutil::TempDir::new("bkob-state-bad");
        let d = set_up(&t);
        let why = |d: &Path| {
            let e = load(d).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_state"), "{}", e.text);
            e.text
        };
        let chmod = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };

        chmod(&d, 0o755);
        assert!(why(&d).contains("open to other users (mode 0755)"));
        chmod(&d, 0o700);

        chmod(&d.join(PASSWORD), 0o644);
        assert!(why(&d).contains("password is open to other users"));
        chmod(&d.join(PASSWORD), 0o600);

        write_file(&d, PASSWORD, b"").unwrap();
        assert!(why(&d).contains("is empty"));
        std::fs::remove_file(d.join(PASSWORD)).unwrap();
        assert!(why(&d).contains("no "));
        write_file(&d, PASSWORD, b"pw").unwrap();

        std::fs::remove_file(d.join(INSTALL_ID)).unwrap();
        assert!(why(&d).contains("setup writes it first"));
        write_file(&d, INSTALL_ID, b".bad\n").unwrap();
        assert!(why(&d).contains("isn't an install ID"));
        write_file(&d, INSTALL_ID, b"root-1234\n").unwrap();

        write_file(&d, SEQUENCE, b"x\n").unwrap();
        assert!(why(&d).contains("not a whole number"));
        std::fs::remove_file(d.join(SEQUENCE)).unwrap();

        write_file(
            &d,
            STICKS,
            br#"{"format": "bko-backup-sticks", "schema": 1, "sticks": [{"stick_id": "x"}]}"#,
        )
        .unwrap();
        assert!(why(&d).contains("sticks[0]"));
        std::fs::remove_file(d.join(STICKS)).unwrap();

        write_file(&d, LAYOUTS_SINCE, br#"{"repository_id": "a"}"#).unwrap();
        assert!(why(&d).contains("layouts-since"));
        std::fs::remove_file(d.join(LAYOUTS_SINCE)).unwrap();

        // A REST login's file with a local target.
        write_file(&d, REST_URL, b"rest:https://m:pw@h/r\n").unwrap();
        assert!(why(&d).contains("isn't a REST server"));
        std::fs::remove_file(d.join(REST_URL)).unwrap();

        // A link in place of a file is never followed.
        std::os::unix::fs::symlink(d.join(PASSWORD), d.join(SEQUENCE)).unwrap();
        assert!(why(&d).contains("isn't a plain file"));
        std::fs::remove_file(d.join(SEQUENCE)).unwrap();

        std::fs::write(d.join(CONFIG), "{}").unwrap();
        assert!(why(&d).contains("config.json: format"));

        assert!(
            load(&d.join(CONFIG))
                .unwrap_err()
                .text
                .contains("isn't a directory")
        );
    }

    #[test]
    fn an_exclude_no_run_can_leave_out() {
        let tmp = bko_holt::testutil::TempDir::new("bkob-state-excludes");
        let dir = set_up(&tmp);
        let mut cfg = Config::parse(&minimal()).unwrap();
        cfg.excludes = vec!["/srv/skip".into()];
        write_config(&dir, &cfg).unwrap();
        load(&dir).unwrap().excludes_ok().unwrap();
        cfg.excludes.push("/srv/Smith, John".into());
        write_config(&dir, &cfg).unwrap();
        let err = load(&dir).unwrap().excludes_ok().unwrap_err();
        assert_eq!((err.exit, err.code), (Exit::Usage, "bad_state"));
        assert!(
            err.text
                .contains("config.json: excludes: \"/srv/Smith, John\"")
                && err.text.contains("comma"),
            "{}",
            err.text
        );
    }

    #[test]
    fn rest_login() {
        let tmp = bko_holt::testutil::TempDir::new("bkob-state-rest");
        let dir = set_up(&tmp);
        let mut cfg = Config::parse(&minimal()).unwrap();
        cfg.target = Target::Rest {
            url: "rest:https://m@h:8000/0f1e".into(),
        };
        write_config(&dir, &cfg).unwrap();
        let err = load(&dir).unwrap_err();
        assert_eq!(err.exit, Exit::Usage);
        assert!(err.text.contains("has a login but"), "{}", err.text);
        write_file(&dir, REST_URL, b"rest:https://m:p%40ss@h:8000/0f1e\n").unwrap();
        let st = load(&dir).unwrap();
        assert!(st.rest_login);
        assert_eq!(st.rest_url_file(), Some(dir.join(REST_URL)));
        write_file(&dir, REST_URL, b"rest:https://m:pw@other:8000/0f1e\n").unwrap();
        let err = load(&dir).unwrap_err();
        assert!(
            err.text.contains("not config.json's target URL"),
            "{}",
            err.text
        );
        assert!(!err.text.contains("pw@"), "{}", err.text);

        // No login: no file needed.
        std::fs::remove_file(dir.join(REST_URL)).unwrap();
        cfg.target = Target::Rest {
            url: "rest:https://h:8000/0f1e".into(),
        };
        write_config(&dir, &cfg).unwrap();
        assert!(!load(&dir).unwrap().rest_login);
    }

    #[test]
    fn logins_found() {
        assert!(has_login("rest:https://m@h:1/r"));
        assert!(has_login("rest:https://m:pw@h/r"));
        assert!(!has_login("rest:https://h/r@x"));
        assert!(!has_login("rest:http://h:8000/r"));
        let u = with_password("rest:https://m@h:1/a/r", "p@s/s:é").unwrap();
        assert_eq!(u, "rest:https://m:p%40s%2Fs%3A%C3%A9@h:1/a/r");
        config::rest_url_ok(&u, true).unwrap();
        assert_eq!(without_password(&u), "rest:https://m@h:1/a/r");
        for bad in ["rest:https://h/r", "rest:https://m:x@h/r", "/srv/r"] {
            assert_eq!(with_password(bad, "p"), None, "{bad}");
        }
        assert_eq!(with_password("rest:https://m@h/r", ""), None);
    }

    #[test]
    fn passwords_taken_out() {
        assert_eq!(
            without_password("rest:https://m:pw@h:1/r"),
            "rest:https://m@h:1/r"
        );
        assert_eq!(without_password("rest:https://m@h/r"), "rest:https://m@h/r");
        assert_eq!(without_password("rest:http://h/r@x"), "rest:http://h/r@x");
        assert_eq!(
            without_password("rest:https://m:a:b@h/r"),
            "rest:https://m@h/r"
        );
    }

    #[test]
    fn times() {
        assert!(is_time("2026-12-01T02:00:03Z"));
        for bad in [
            "2026-12-01 02:00:03Z",
            "2026-12-01T02:00:03",
            "2026-12-01T02:00:03+00:00",
            "",
        ] {
            assert!(!is_time(bad), "{bad}");
        }
    }
}
