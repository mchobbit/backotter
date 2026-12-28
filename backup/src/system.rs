//! The machine's system.json, as each snapshot carries it at
//! `/.bko-holt/system.json` and the stick's copy is written from it
//! (docs/design/bko-backup.md, "system.json"; stick-config.md's envelope):
//! a port of bko-store's `system-json` (stick/layer/usr/local/bin/bko-store),
//! with its `system_id` and `layouts_since`, and the `sequence` rule.
//! `snapshot_root` (bko-store's `root_meta`) is rootmeta.rs.
//!
//! Built in RAM; the run writes it (BB6).  The fields both write are
//! bko-store's, value for value and key for key in the same order
//! (`tests/bko_store.rs` runs bko-store on the same inputs).  What bko-store
//! doesn't write, or writes otherwise, on purpose:
//!
//! - `machine.dmi` (the dump's `host.dmi`: `system_uuid`, `vendor`,
//!   `product`), `os.secure_boot` (the dump's `firmware.secure_boot`),
//!   `backup.capture` (the capture table), `password_hint`: bko-store has
//!   none of them;
//! - `requirements.zfs_features`: every feature enabled or active on the
//!   dump's imported pools, where bko-store always writes `[]`;
//! - `backup.repository.kind`: `rest` for a REST target, where bko-store
//!   always writes `local`;
//! - `backup.repository` of a local drive: `url` null and `drive` (the
//!   file system's UUID, label, disk serial, type, and the repository's
//!   path from its top), where bko-store writes the path it was given:
//!   the path a run reaches the drive by is its own namespace's, which
//!   bko-rescue can't open (BB10's proof, finding 1; bko-backup.md,
//!   "Targets and repository layout");
//! - `keyboard.at_setup`: setup's answer, where bko-store always writes
//!   null (it keeps one the dump had; so does this, given none);
//! - `os`'s `id`, `version_id` and `pretty_name` are the dump's own (the
//!   dump read os-release with bko-holt's parser, shell quoting undone);
//!   bko-store reads the file again and only strips one pair of quotes, so
//!   a value with a backslash escape in it differs;
//! - `keyboard` and `time` are measured against `SECTION_MAX` as bko-holt's
//!   stick reader measures them (`Value::compact`, UTF-8 as it is), where
//!   bko-store counts Python's ASCII-escaped form, longer for non-ASCII
//!   text: a section between the two sizes is kept here and left out
//!   there;
//! - `sequence` and `layouts_since` follow this tool's rules (`next_sequence`,
//!   `earliest`), not bko-stick-backup's (a snapshot count, one source);
//! - a time bko-store takes without a zone or with `+HHMM` is refused here
//!   (`rustic::parse::utc`): every writer writes `Z` or `+HH:MM`;
//! - `snapshot_root` (rootmeta.rs) refuses a time outside what an i64 of
//!   nanoseconds holds (1677-2262), where bko-store writes Python's exact
//!   integer;
//! - the text is bko-holt's `pretty()` (arrays of scalars on one line,
//!   UTF-8 as it is), not Python's `indent=2`: the same JSON, other bytes.

use crate::config::Keyboard;
use crate::installid::InstallId;
use crate::rustic::parse::{Snapshot, utc};
use bko_holt::json::{Obj, Value};
use std::fmt::Write as _;

/// system.json's `format` and the one `schema` written.
pub const FORMAT: &str = "backotter-system";
pub const SCHEMA: u64 = 1;

/// The dump's `format`.
pub const DUMP_FORMAT: &str = "bko-holt";

/// The layout's key for the root directory's own metadata.
pub const ROOT_KEY: &str = bko_holt::load::rootmeta::KEY;

/// What `written_by` says: this program and its version.
pub fn written_by() -> String {
    format!("bko-backup {}", crate::api::VERSION)
}

/// How a file system was captured (docs/design/bko-backup.md,
/// "Consistency model"): system.json's `backup.capture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Every file as it was at one moment (a btrfs, ZFS or LVM snapshot).
    Snapshot,
    /// Mounted read-only by the system, or not mounted: nothing wrote it.
    Quiescent,
    /// Read live, and its listing the same before and after.
    LiveUnchanged,
    /// Read live: files read at different moments.
    Live,
}

impl How {
    pub fn as_str(self) -> &'static str {
        match self {
            How::Snapshot => "snapshot",
            How::Quiescent => "quiescent",
            How::LiveUnchanged => "live-unchanged",
            How::Live => "live",
        }
    }
}

/// One row of the capture table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// Where it is in the tree (`/`, `/boot/efi`).
    pub path: String,
    pub fstype: String,
    pub how: How,
}

/// The repository as system.json names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repository {
    /// A local drive, by its file system (`repository.drive`; `url`
    /// null): what a run writes, since a path the run mounted it at is
    /// its own namespace's, and one a desktop mounted it at is that
    /// boot's (BB10's proof, finding 1).
    Drive(Drive),
    /// A repository by its path alone (`url`): bko-store's form, and the
    /// proof tool's; a run never writes it.
    Local { url: String },
    /// A rest-server: `rest:http[s]://[USER@]HOST[:PORT]/PATH`, never with a
    /// password.
    Rest { url: String },
}

/// The backup drive a local repository is on, as bko-rescue finds it
/// (`repository.drive`): its file system's UUID, the label and the disk's
/// serial as hints when the UUID can't be looked up, its type, and the
/// repository's path from the file system's top (as a plain mount of it
/// shows it: `backotter/machines/<install-id>/repo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub uuid: String,
    pub label: Option<String>,
    pub serial: Option<String>,
    pub fstype: Option<String>,
    pub path: String,
    /// The LUKS container the file system is in, by its UUID (`luks_uuid`,
    /// a key only an encrypted drive has): all bko-rescue sees of the
    /// drive while it is locked.
    pub luks_uuid: Option<String>,
}

/// What the machine says of the drive with the file system UUID it holds
/// (`Host::drive_facts`): each when it can be told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriveFacts {
    pub label: Option<String>,
    pub serial: Option<String>,
    pub fstype: Option<String>,
    pub luks_uuid: Option<String>,
}

impl Drive {
    /// The drive of file system UUID with FACTS, its repository at PATH
    /// from its top.
    pub fn new(uuid: &str, facts: DriveFacts, path: &str) -> Drive {
        // autoreviewed: original kept
        let keep = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        Drive {
            uuid: uuid.to_string(),
            label: keep(facts.label),
            serial: keep(facts.serial),
            fstype: keep(facts.fstype),
            path: path.to_string(),
            luks_uuid: keep(facts.luks_uuid),
        }
    }

    /// How setup and the run name it: `file system UUID U (label L, type T,
    /// on the disk with serial S, in the LUKS container C)`, each hint when
    /// known.
    pub fn words(&self) -> String {
        // autoreviewed: original kept
        let mut hints = Vec::new();
        if let Some(l) = &self.label {
            hints.push(format!("label {l}"));
        }
        if let Some(t) = &self.fstype {
            hints.push(t.clone());
        }
        if let Some(s) = &self.serial {
            hints.push(format!("on the disk with serial {s}"));
        }
        if let Some(u) = &self.luks_uuid {
            hints.push(format!("in the LUKS container {u}"));
        }
        if hints.is_empty() {
            format!("file system UUID {}", self.uuid)
        } else {
            format!("file system UUID {} ({})", self.uuid, hints.join(", "))
        }
    }

    /// Why it can't go in system.json: no UUID, or a path that isn't one
    /// from the drive's top (absolute, empty, with `.` or `..`, or a
    /// control character).
    fn refusal(&self) -> Option<String> {
        // autoreviewed: original kept
        let bad = |s: &str| s.is_empty() || s.chars().any(char::is_control);
        if bad(&self.uuid) || self.uuid.contains('/') {
            return Some(format!("the drive's file system UUID {:?}", self.uuid));
        }
        if bad(&self.path)
            || self.path.starts_with('/')
            || self
                .path
                .split('/')
                .any(|c| c.is_empty() || c == "." || c == "..")
        {
            return Some(format!(
                "the repository's path on the drive {:?} isn't one from its top",
                self.path
            ));
        }
        None
    }
}

/// What one system.json is made of, besides the dump's own facts.
#[derive(Debug, Clone)]
pub struct Inputs<'a> {
    /// The dump (`bko_holt::dump_layout`'s text, parsed).
    pub layout: &'a Value,
    pub install_id: &'a InstallId,
    /// `next_sequence`'s.
    pub sequence: u64,
    /// When it is written: seconds since 1970.
    pub written: u64,
    /// `written_by()`, but in tests.
    pub written_by: String,
    pub repository: Repository,
    /// The repository's `config` id.
    pub repository_id: String,
    /// The root directory's own metadata (rootmeta.rs), put in the layout
    /// as `snapshot_root`; None leaves the layout's as it is.
    pub snapshot_root: Option<Value>,
    pub capture: Vec<Capture>,
    /// Setup's answer: `keyboard.at_setup`.
    pub at_setup: Option<&'a Keyboard>,
    /// `earliest`'s; None leaves the key out.
    pub layouts_since: Option<String>,
    /// `layouts_since` is None because a backup that may hold one couldn't
    /// be read (`SINCE_UNREAD_KEY`).
    pub since_unread: bool,
    pub password_hint: Option<String>,
}

/// The system.json of INPUTS (bko-store's `system_json`).
///
/// # Errors
///
/// The layout isn't a bko-holt dump, the drive has no UUID or the
/// repository no path from its top, a REST URL holds a password, or
/// `layouts_since` isn't a time.
pub fn build(inputs: &Inputs<'_>) -> Result<Value, String> {
    // autorewritten
    let dump = inputs.layout;
    if dump.get_str("format") != Some(DUMP_FORMAT) {
        return Err("the layout isn't a bko-holt dump".into());
    }
    let mut layout = dump.clone();
    if let Some(root) = &inputs.snapshot_root {
        layout.put(ROOT_KEY, root.clone());
    }
    let requirements = Obj::new()
        .set("zfs_features", zfs_features(dump))
        .set("kernel_modules", Value::Arr(Vec::new()));

    let mut doc = Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("sequence", inputs.sequence)
        .set("written", bko_holt::report::rfc3339(inputs.written))
        .set("written_by", &inputs.written_by)
        .set("machine", machine(dump, inputs.install_id))
        .set("os", os(dump))
        .set("backup", backup(inputs)?)
        .set("requirements", requirements)
        .set("layout", layout)
        .set_some("keyboard", section(dump, "keyboard", inputs.at_setup))
        .set_some("time", section(dump, "time", None));
    if let Some(t) = &inputs.layouts_since {
        let since = stamp(t).ok_or_else(|| format!("layouts_since {t:?} isn't a time"))?;
        doc.put(bko_holt::stick::LAYOUTS_SINCE_KEY, since);
    } else if inputs.since_unread {
        doc.put(SINCE_UNREAD_KEY, true);
    }
    let hint = inputs.password_hint.as_ref().filter(|h| !h.is_empty());
    doc.put_some(bko_holt::stick::HINT_KEY, hint);
    Ok(doc.build())
}

/// The dump's text at PATH; None (null in system.json) when it is empty.
fn known_text<'a>(dump: &'a Value, path: &[&str]) -> Option<&'a str> {
    dump.str_at(path).filter(|text| !text.is_empty())
}

fn machine(dump: &Value, id: &InstallId) -> Obj {
    Obj::new()
        .set("install_id", system_id(id))
        .set("folder", id.as_str())
        .set("hostname", known_text(dump, &["host", "hostname"]))
        .set("dmi", dmi(dump))
}

fn os(dump: &Value) -> Obj {
    Obj::new()
        .set("id", known_text(dump, &["os", "id"]))
        .set("version_id", known_text(dump, &["os", "version_id"]))
        .set("pretty_name", known_text(dump, &["os", "pretty_name"]))
        .set("kernel", known_text(dump, &["os", "kernel_release"]))
        .set("boot_mode", known_text(dump, &["firmware", "mode"]))
        .set("secure_boot", dump.bool_at(&["firmware", "secure_boot"]))
}

fn backup(inputs: &Inputs<'_>) -> Result<Obj, String> {
    // autorewritten
    let capture = inputs.capture.iter().map(|row| {
        Obj::new()
            .set("path", &row.path)
            .set("fstype", &row.fstype)
            .set("how", row.how.as_str())
            .build()
    });
    let id = Some(&inputs.repository_id).filter(|id| !id.is_empty());
    Ok(Obj::new()
        .set("engine", "rustic")
        .set("repository", repository(&inputs.repository)?)
        .set("repository_id", id)
        .set("credential", Obj::new().set("kind", "prompt"))
        .set("capture", Value::Arr(capture.collect())))
}

/// `backup.repository`, or why it can't be written.
fn repository(repository: &Repository) -> Result<Obj, String> {
    // autorewritten
    match repository {
        Repository::Drive(drive) => {
            if let Some(why) = drive.refusal() {
                return Err(why);
            }
            // A hint nobody knows is null, but only an encrypted drive has
            // the key `luks_uuid`.
            let drive = Obj::new()
                .set("uuid", &drive.uuid)
                .set("label", drive.label.as_ref())
                .set("serial", drive.serial.as_ref())
                .set("fstype", drive.fstype.as_ref())
                .set("path", &drive.path)
                .set_some("luks_uuid", drive.luks_uuid.as_ref());
            Ok(Obj::new()
                .set("kind", "local")
                .set("url", Value::Null)
                .set("drive", drive))
        }
        Repository::Local { url } => Ok(Obj::new().set("kind", "local").set("url", url)),
        Repository::Rest { url } => {
            if crate::state::without_password(url) != *url {
                return Err("the REST URL holds a password: system.json never does".into());
            }
            Ok(Obj::new().set("kind", "rest").set("url", url))
        }
    }
}

/// DOC as the snapshot's file holds it: bko-holt's `pretty()`.
///
/// # Errors
///
/// It is bigger than `bko-holt snapshot-layout` reads.
pub fn render(doc: &Value) -> Result<String, String> {
    // autorewritten
    let text = doc.pretty();
    let len = text.len();
    let max = bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX;
    if len as u64 > max {
        return Err(format!(
            "system.json is {len} bytes, more than bko-holt snapshot-layout reads ({max})"
        ));
    }
    Ok(text)
}

/// KEY's value in the object KV made V, in its place, or added last (as a
/// Python dict's item assignment).
fn put(kv: &mut Vec<(String, Value)>, key: &str, v: Value) {
    if let Some(slot) = kv.iter_mut().find(|(k, _)| k == key) {
        slot.1 = v;
    } else {
        kv.push((key.to_string(), v));
    }
}

/// `machine.dmi` from the dump's `host.dmi`; null without one.
fn dmi(lay: &Value) -> Value {
    // autoreviewed: original kept
    let Some(d) = lay.at(&["host", "dmi"]).filter(|d| d.as_object().is_some()) else {
        return Value::Null;
    };
    let s = |k: &str| d.get_str(k).filter(|s| !s.is_empty()).map(str::to_string);
    Obj::new()
        .set("system_uuid", s("product_uuid"))
        .set("vendor", s("sys_vendor"))
        .set("product", s("product_name"))
        .build()
}

/// Every feature enabled or active on the dump's imported pools, sorted,
/// each once.
pub fn zfs_features(lay: &Value) -> Value {
    // autoreviewed: original kept
    let mut out: Vec<String> = Vec::new();
    for pool in lay.arr_at(&["storage", "zfs", "tools", "imported_pools"]) {
        for (name, state) in pool
            .get("features")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if matches!(state.as_str(), Some("enabled" | "active")) {
                out.push(name.clone());
            }
        }
    }
    out.sort();
    out.dedup();
    Value::from(out)
}

/// The dump's KEY section as system.json's top level carries it, `keyboard`
/// with `at_setup` (setup's answer; else the dump's own, else null); None
/// when the dump has none or it is over `SECTION_MAX` as bko-holt's stick
/// reader measures it (bko-store's `section`).
fn section(lay: &Value, key: &str, at_setup: Option<&Keyboard>) -> Option<Value> {
    // autoreviewed: original kept
    let Some(Value::Obj(kv)) = lay.get(key) else {
        return None;
    };
    let mut kv = kv.clone();
    if key == "keyboard" {
        match at_setup {
            Some(k) => put(&mut kv, "at_setup", keyboard_value(k)),
            None if !kv.iter().any(|(k, _)| k == "at_setup") => {
                kv.push(("at_setup".into(), Value::Null));
            }
            None => {}
        }
    }
    let v = Value::Obj(kv);
    (v.compact().len() <= bko_holt::stick::SECTION_MAX).then_some(v)
}

/// `keyboard.at_setup`: `{"layout": L, "variant": V}` or `"ssh"`.
pub fn keyboard_value(k: &Keyboard) -> Value {
    match k {
        Keyboard::Xkb { layout, variant } => Obj::new()
            .set("layout", layout.as_str())
            .set("variant", variant.as_str())
            .build(),
        Keyboard::Ssh => Value::from("ssh"),
    }
}

// ---- machine.install_id ---------------------------------------------------

/// The namespace bko-store derives a machine's UUID in from a folder name
/// that holds none.
const NAMESPACE: [u8; 16] = [
    0x5f, 0x0e, 0x6b, 0x9c, 0x7d, 0x0a, 0x4a, 0x52, 0x9b, 0x38, 0x6b, 0x6f, 0x74, 0x74, 0x65, 0x72,
];

/// The UUID system.json names a machine by (bko-store's `system_id`): its
/// install ID when that is a UUID; for `root-<UUID>`, that UUID; else a
/// version 5 UUID of the name in bko-store's namespace (always the same
/// for the same name).  Lowercase.
pub fn system_id(id: &InstallId) -> String {
    id.uuid()
        .unwrap_or_else(|| uuid5(&NAMESPACE, id.as_str().as_bytes()))
}

/// RFC 4122's version 5 UUID of NAME in namespace NS (Python's
/// `uuid.uuid5`): the first 16 bytes of a SHA-1, with the version (5) and
/// the variant (binary 10) written over their top bits.
pub fn uuid5(ns: &[u8; 16], name: &[u8]) -> String {
    // autorewritten
    let mut hash = sha1(&[ns, name].concat());
    hash[6] = 0x50 | (hash[6] & 0x0f);
    hash[8] = 0x80 | (hash[8] & 0x3f);

    let mut uuid = String::with_capacity(36);
    for (i, byte) in hash[..16].iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            uuid.push('-');
        }
        let _ = write!(uuid, "{byte:02x}");
    }
    uuid
}

/// SHA-1 of DATA (FIPS 180-4), for `uuid5` alone.
#[allow(clippy::many_single_char_names, reason = "FIPS 180-4's names")]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    // autorewritten
    // The message ends in a 1 bit, zeros, and DATA's length in bits as the
    // last 8 bytes of a 64-byte block.
    let bits = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    message.resize((message.len() + 8).next_multiple_of(64) - 8, 0);
    message.extend_from_slice(&bits.to_be_bytes());

    let mut hash: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (word, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for t in 16..80 {
            w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = hash;
        for (t, word) in w.iter().enumerate() {
            let (f, k) = match t {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let mixed = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            (a, b, c, d, e) = (mixed, a, b.rotate_left(30), c, d);
        }
        for (sum, x) in hash.iter_mut().zip([a, b, c, d, e]) {
            *sum = sum.wrapping_add(x);
        }
    }

    let mut out = [0; 20];
    for (bytes, word) in out.chunks_exact_mut(4).zip(hash) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---- sequence ---------------------------------------------------------------

/// The new system.json's `sequence`: one more than the largest of the
/// state file's (0 before the first) and every `sequence` in the own
/// system.json files the run has read (`seen`: at least the newest
/// checked snapshot's and the newest snapshot's).  The largest seen, not
/// the newest snapshot's alone: "newest" is by snapshot time, the clock's,
/// and a clock set back after running ahead leaves a later backup with an
/// earlier time and a higher sequence (stick-config.md: which copy is
/// newer never depends on clocks).  Never a snapshot count, which a
/// forget lowers.
///
/// # Errors
///
/// It would pass the largest number.
pub fn next_sequence(state: u64, seen: impl IntoIterator<Item = u64>) -> Result<u64, String> {
    seen.into_iter()
        .fold(state, u64::max)
        .checked_add(1)
        .ok_or_else(|| "sequence can't go higher".to_string())
}

/// A system.json's `sequence`, when it is one of this format.
pub fn sequence_of(system: &Value) -> Option<u64> {
    if system.get_str("format") != Some(FORMAT) {
        return None;
    }
    system.get_u64("sequence")
}

// ---- layouts_since ----------------------------------------------------------

/// `true` in a system.json without `layouts_since` whose machine may have an
/// earlier one, in a backup that couldn't be read: the time of the backup
/// itself isn't it.  bko-stick-backup (bko-store) then writes this key on,
/// never a time of its own; a run looks in the backups before it
/// (`decide::carried`).
pub const SINCE_UNREAD_KEY: &str = "layouts_since_unread";

/// T, an RFC 3339 time, as `layouts_since` is written: UTC, whole seconds
/// rounded down, `YYYY-MM-DDTHH:MM:SSZ`.  None when it isn't a time, or is
/// before 1970.
pub fn stamp(t: &str) -> Option<String> {
    stamp_utc(utc(t)?)
}

/// `stamp` of a time read already (`utc`'s seconds and nanoseconds).
fn stamp_utc((secs, _): (i64, u32)) -> Option<String> {
    u64::try_from(secs).ok().map(bko_holt::report::rfc3339)
}

/// DOC's own `layouts_since`, when it has one that is a time.
fn own_since(doc: &Value) -> Option<String> {
    doc.get_str(bko_holt::stick::LAYOUTS_SINCE_KEY)
        .and_then(stamp)
}

/// The `layouts_since` a snapshot's own system.json gives (bko-store's
/// `layouts_since`): its own, when it has one that is a time; else, when it
/// is a system.json at all, the time of SNAPSHOT, the one it was read from
/// (the first whose read-back passed); else none.  SYSTEM None: the
/// snapshot holds none (bko-store's `-`).  `SINCE_UNREAD_KEY` isn't looked
/// at here: `decide::carried` reads on past such a backup.
pub fn snapshot_since(system: Option<&Value>, snapshot: Option<&Snapshot>) -> Option<String> {
    // autorewritten
    let system = system?;
    let own = own_since(system);
    if own.is_some() {
        return own;
    }
    if system.get_str("format") != Some(FORMAT) {
        return None;
    }
    stamp_utc(snapshot?.utc)
}

/// The stick's copy's `layouts_since`, when that copy is for `REPOSITORY_ID`
/// (it belongs to the repository: stick-config.md, "A snapshot whose
/// read-back failed", step 4).
pub fn stick_since(stick: &Value, repository_id: &str) -> Option<String> {
    if stick.str_at(&["backup", "repository_id"]) != Some(repository_id) {
        return None;
    }
    own_since(stick)
}

/// The earliest of CANDIDATES that is a time (the state file's for this
/// repository, the stick's copy's, `snapshot_since` of the newest own
/// system.json), as `stamp` writes it; None when none is.
pub fn earliest<I, S>(candidates: I) -> Option<String>
where
    I: IntoIterator<Item = Option<S>>,
    S: AsRef<str>,
{
    // autorewritten
    // Compared as times: their texts may be in different zones.
    candidates
        .into_iter()
        .flatten()
        .filter_map(|t| utc(t.as_ref()))
        .filter(|(secs, _)| *secs >= 0)
        .min()
        .and_then(stamp_utc)
}

/// The state's `layouts_since` after a run whose read-back passed (Run step
/// 12): KNOWN, the one the run's system.json carried, when there was one;
/// else the time of SNAPSHOT, the run's own, the first whose read-back
/// passed.
pub fn since_after_pass(known: Option<&str>, snapshot: &Snapshot) -> Option<String> {
    known.and_then(stamp).or_else(|| stamp_utc(snapshot.utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Keyboard;
    use crate::installid::{InstallId, is_uuid};
    use crate::rustic::parse::{Snapshot, snapshot};
    use bko_holt::json::{Value, parse};
    use bko_holt::stick::SECTION_MAX;

    const UUID: &str = "0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7";
    const REPO: &str = "a3f9000000000000000000000000000000000000000000000000000000000001";

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    fn install_id(text: &str) -> InstallId {
        InstallId::parse(text).unwrap()
    }

    fn dump() -> Value {
        // autorewritten
        json(
            r#"{"format": "bko-holt", "schema": 1,
                "host": {"hostname": "lovelace", "machine_id": "x",
                         "dmi": {"sys_vendor": "LENOVO", "product_name": "21CB",
                                 "product_uuid": "4C4C4544-0000-1111-2222-333344445555"}},
                "os": {"id": "ubuntu", "version_id": "26.04", "pretty_name": "Ubuntu 26.04 LTS",
                       "kernel_release": "7.0.0-30-generic"},
                "firmware": {"mode": "uefi", "secure_boot": true},
                "storage": {"zfs": {"tools": {"imported_pools": [
                    {"name": "bpool", "features": {"lz4_compress": "active", "encryption": "disabled",
                                                   "async_destroy": "enabled"}},
                    {"name": "rpool", "features": {"encryption": "active", "lz4_compress": "active"}}]}}},
                "keyboard": {"canonical": {"layout": "de", "variant": ""}},
                "time": {"zone": "Europe/Berlin"}}"#,
        )
    }

    fn drive() -> Drive {
        // autorewritten
        Drive::new(
            "1b2c3d4e-0000-4000-8000-000000000001",
            DriveFacts {
                label: Some("BKO BACKUP".into()),
                serial: Some(" WX12 ".into()),
                fstype: Some("ext4".into()),
                luks_uuid: None,
            },
            &format!("backotter/machines/{UUID}/repo"),
        )
    }

    fn inputs<'a>(layout: &'a Value, install_id: &'a InstallId) -> Inputs<'a> {
        // autorewritten
        Inputs {
            layout,
            install_id,
            sequence: 3,
            written: 1_796_000_000,
            written_by: "bko-backup 0.1.0".into(),
            repository: Repository::Drive(drive()),
            repository_id: REPO.into(),
            snapshot_root: None,
            capture: vec![Capture {
                path: "/".into(),
                fstype: "btrfs".into(),
                how: How::Snapshot,
            }],
            at_setup: None,
            layouts_since: None,
            since_unread: false,
            password_hint: None,
        }
    }

    /// The system.json of dump LAYOUT, everything else as `inputs` has it.
    fn built(layout: &str) -> Value {
        build(&inputs(&json(layout), &install_id(UUID))).unwrap()
    }

    /// `backup.repository` for R, or why it is refused.
    fn repository_of(r: Repository) -> Result<String, String> {
        let lay = dump();
        let id = install_id(UUID);
        let mut i = inputs(&lay, &id);
        i.repository = r;
        build(&i).map(|doc| compact_at(&doc, &["backup", "repository"]))
    }

    fn compact_at(doc: &Value, path: &[&str]) -> String {
        doc.at(path).unwrap().compact()
    }

    fn keys(v: &Value) -> Vec<&str> {
        let members = v.as_object().unwrap();
        members.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn the_whole_document() {
        // autorewritten
        let lay = dump();
        let doc = build(&inputs(&lay, &install_id(UUID))).unwrap();
        let expected = json(&format!(
            r#"{{"format": "backotter-system", "schema": 1, "sequence": 3,
                "written": "2026-11-30T00:53:20Z", "written_by": "bko-backup 0.1.0",
                "machine": {{"install_id": "{UUID}", "folder": "{UUID}", "hostname": "lovelace",
                    "dmi": {{"system_uuid": "4C4C4544-0000-1111-2222-333344445555",
                             "vendor": "LENOVO", "product": "21CB"}}}},
                "os": {{"id": "ubuntu", "version_id": "26.04", "pretty_name": "Ubuntu 26.04 LTS",
                    "kernel": "7.0.0-30-generic", "boot_mode": "uefi", "secure_boot": true}},
                "backup": {{"engine": "rustic",
                    "repository": {{"kind": "local", "url": null, "drive": {{
                        "uuid": "1b2c3d4e-0000-4000-8000-000000000001", "label": "BKO BACKUP",
                        "serial": "WX12", "fstype": "ext4",
                        "path": "backotter/machines/{UUID}/repo"}}}},
                    "repository_id": "{REPO}", "credential": {{"kind": "prompt"}},
                    "capture": [{{"path": "/", "fstype": "btrfs", "how": "snapshot"}}]}},
                "requirements": {{
                    "zfs_features": ["async_destroy", "encryption", "lz4_compress"],
                    "kernel_modules": []}},
                "layout": {},
                "keyboard": {{"canonical": {{"layout": "de", "variant": ""}}, "at_setup": null}},
                "time": {{"zone": "Europe/Berlin"}}}}"#,
            lay.compact()
        ));
        // As text, which shows the keys' order too.
        assert_eq!(doc.compact(), expected.compact());

        // What bko-holt reads of it takes it.
        let text = render(&doc).unwrap();
        assert!(text.ends_with("}\n"));
        assert_eq!(parse(&text).unwrap(), doc);
    }

    #[test]
    fn the_keys_only_some_have() {
        // autorewritten
        let lay = dump();
        let id = install_id("root-0B7E2A1C-4D5E-4F60-8A71-92B3C4D5E6F7");
        let mut i = inputs(&lay, &id);
        i.layouts_since = Some("2026-12-01T03:00:03.9+01:00".into());
        i.password_hint = Some("the blue one".into());
        let doc = build(&i).unwrap();
        assert_eq!(doc.str_at(&["machine", "install_id"]), Some(UUID));
        assert_eq!(doc.str_at(&["machine", "folder"]), Some(id.as_str()));
        assert_eq!(doc.get_str("layouts_since"), Some("2026-12-01T02:00:03Z"));
        assert_eq!(doc.get_str("password_hint"), Some("the blue one"));
        assert!(keys(&doc).ends_with(&["keyboard", "time", "layouts_since", "password_hint"]));

        // A known time wins over "couldn't be read".
        i.since_unread = true;
        assert_eq!(build(&i).unwrap(), doc);
        // Not known, for a backup that couldn't be read: said, so that
        // bko-stick-backup doesn't take this backup for the first.
        i.layouts_since = None;
        let doc = build(&i).unwrap();
        assert_eq!(doc.get(SINCE_UNREAD_KEY), Some(&Value::Bool(true)));
        assert!(keys(&doc).ends_with(&["time", "layouts_since_unread", "password_hint"]));

        // An empty hint or repository ID is none.
        i.password_hint = Some(String::new());
        i.repository_id = String::new();
        let doc = build(&i).unwrap();
        assert_eq!(doc.get("password_hint"), None);
        assert_eq!(doc.at(&["backup", "repository_id"]), Some(&Value::Null));
    }

    #[test]
    fn snapshot_root_goes_in_the_layouts_copy() {
        // autorewritten
        let id = install_id(UUID);
        let root = json(r#"{"schema": 1, "mode": 493}"#);
        for (lay, with_root) in [
            (
                r#"{"format": "bko-holt", "os": {}}"#,
                r#"{"format":"bko-holt","os":{},"snapshot_root":{"schema":1,"mode":493}}"#,
            ),
            (
                r#"{"format": "bko-holt", "snapshot_root": 1, "os": {}}"#,
                r#"{"format":"bko-holt","snapshot_root":{"schema":1,"mode":493},"os":{}}"#,
            ),
        ] {
            let lay = json(lay);
            let mut i = inputs(&lay, &id);
            // Without one, the layout goes in as it is.
            assert_eq!(build(&i).unwrap().get("layout"), Some(&lay));
            i.snapshot_root = Some(root.clone());
            assert_eq!(compact_at(&build(&i).unwrap(), &["layout"]), with_root);
        }
    }

    #[test]
    fn a_dump_that_says_little() {
        // autorewritten
        // No keyboard or time that is an object, no dmi, no features.
        let doc = built(r#"{"format": "bko-holt", "keyboard": "de", "time": null}"#);
        assert_eq!(keys(&doc).last(), Some(&"layout"));
        assert_eq!(
            compact_at(&doc, &["machine"]),
            format!(r#"{{"install_id":"{UUID}","folder":"{UUID}","hostname":null,"dmi":null}}"#)
        );
        assert_eq!(
            compact_at(&doc, &["os"]),
            r#"{"id":null,"version_id":null,"pretty_name":null,"kernel":null,"boot_mode":null,"secure_boot":null}"#
        );
        assert_eq!(compact_at(&doc, &["requirements", "zfs_features"]), "[]");

        // Empty text and other types are null; a space is text.
        let doc = built(
            r#"{"format": "bko-holt", "host": {"hostname": "", "dmi": {"sys_vendor": "", "product_name": " "}},
                "os": {"id": 7, "version_id": " "}, "firmware": {"mode": "bios", "secure_boot": "true"}}"#,
        );
        assert_eq!(doc.at(&["machine", "hostname"]), Some(&Value::Null));
        assert_eq!(
            compact_at(&doc, &["machine", "dmi"]),
            r#"{"system_uuid":null,"vendor":null,"product":" "}"#
        );
        assert_eq!(
            compact_at(&doc, &["os"]),
            r#"{"id":null,"version_id":" ","pretty_name":null,"kernel":null,"boot_mode":"bios","secure_boot":null}"#
        );
    }

    #[test]
    fn features_of_odd_pools() {
        let lay = json(
            r#"{"storage": {"zfs": {"tools": {"imported_pools": [
                7, {"features": ["a"]}, {"features": {"b": "active", "Z": "enabled", "c": "Active", "d": true}}]}}}}"#,
        );
        assert_eq!(zfs_features(&lay).compact(), r#"["Z","b"]"#);
    }

    #[test]
    fn at_setup() {
        // autorewritten
        let id = install_id(UUID);
        let bepo = Keyboard::Xkb {
            layout: "fr".into(),
            variant: "bepo".into(),
        };
        let plain = r#"{"canonical":null}"#;
        let answered = r#"{"at_setup":"ssh","canonical":null}"#;
        for (dumped, setup, written) in [
            (plain, None, r#"{"canonical":null,"at_setup":null}"#),
            (
                plain,
                Some(&Keyboard::Ssh),
                r#"{"canonical":null,"at_setup":"ssh"}"#,
            ),
            // A dump's own is kept when setup gave none, else replaced.
            (answered, None, answered),
            (
                answered,
                Some(&bepo),
                r#"{"at_setup":{"layout":"fr","variant":"bepo"},"canonical":null}"#,
            ),
        ] {
            let lay = json(&format!(
                r#"{{"format": "bko-holt", "keyboard": {dumped}, "time": {{"zone": "UTC"}}}}"#
            ));
            let mut i = inputs(&lay, &id);
            i.at_setup = setup;
            let doc = build(&i).unwrap();
            assert_eq!(compact_at(&doc, &["keyboard"]), written);
            assert_eq!(compact_at(&doc, &["time"]), r#"{"zone":"UTC"}"#);
        }
        // Setup's answer alone makes no keyboard section.
        let lay = json(r#"{"format": "bko-holt"}"#);
        let mut i = inputs(&lay, &id);
        i.at_setup = Some(&bepo);
        assert_eq!(build(&i).unwrap().get("keyboard"), None);
    }

    #[test]
    fn a_section_over_the_limit_is_left_out() {
        // autorewritten
        // Measured in bytes ("é" is two), with at_setup in it.
        let room = SECTION_MAX - r#"{"a":"é","at_setup":null}"#.len();
        for (padding, fits) in [(room, true), (room + 1, false)] {
            let doc = built(&format!(
                r#"{{"format": "bko-holt", "keyboard": {{"a": "é{}"}}, "time": {{}}}}"#,
                "y".repeat(padding)
            ));
            assert_eq!(doc.get("keyboard").is_some(), fits, "{padding}");
            assert!(doc.get("time").is_some());
        }
    }

    #[test]
    fn a_local_drive_by_its_file_system() {
        // autorewritten
        // BB10's proof, finding 1: the drive by its UUID (label, serial
        // and type the hints), the repository's path from its top; no
        // path of the run's namespace anywhere.
        let path = "backotter/machines/x/repo";
        assert_eq!(
            drive().words(),
            "file system UUID 1b2c3d4e-0000-4000-8000-000000000001 (label BKO BACKUP, ext4, on the disk with serial WX12)"
        );
        // Hints it can't tell are null, the keys kept.
        let blank = Drive::new(
            "ABCD-1234",
            DriveFacts {
                label: Some("  ".into()),
                ..DriveFacts::default()
            },
            path,
        );
        assert_eq!(blank.words(), "file system UUID ABCD-1234");
        assert_eq!(
            repository_of(Repository::Drive(blank)).unwrap(),
            r#"{"kind":"local","url":null,"drive":{"uuid":"ABCD-1234","label":null,"serial":null,"fstype":null,"path":"backotter/machines/x/repo"}}"#
        );
        // Encrypted: its LUKS container too, a key a plain drive's hasn't.
        let locked = Drive::new(
            "ABCD-1234",
            DriveFacts {
                fstype: Some("ext4".into()),
                luks_uuid: Some("5a5a5a5a-0000-4000-8000-000000000005\n".into()),
                ..DriveFacts::default()
            },
            path,
        );
        assert_eq!(
            locked.words(),
            "file system UUID ABCD-1234 (ext4, in the LUKS container 5a5a5a5a-0000-4000-8000-000000000005)"
        );
        assert_eq!(
            repository_of(Repository::Drive(locked)).unwrap(),
            r#"{"kind":"local","url":null,"drive":{"uuid":"ABCD-1234","label":null,"serial":null,"fstype":"ext4","path":"backotter/machines/x/repo","luks_uuid":"5a5a5a5a-0000-4000-8000-000000000005"}}"#
        );
    }

    #[test]
    fn drives_refused() {
        // autorewritten
        let refusal = |uuid: &str, path: &str| {
            let drive = Drive::new(uuid, DriveFacts::default(), path);
            repository_of(Repository::Drive(drive)).err()
        };
        assert_eq!(refusal("a b", "backotter/.../my repo"), None);
        // The UUID is looked at first.
        for uuid in ["", "a/b", "u\n", "u\x7f"] {
            assert_eq!(
                refusal(uuid, ""),
                Some(format!("the drive's file system UUID {uuid:?}"))
            );
        }
        for path in [
            "",
            "/run/bko-backup/target/backotter/machines/x/repo",
            "backotter/../x/repo",
            "backotter//repo",
            "./repo",
            "repo/",
            "repo\n",
            "re\x7fpo",
        ] {
            assert_eq!(
                refusal("u", path),
                Some(format!(
                    "the repository's path on the drive {path:?} isn't one from its top"
                ))
            );
        }
    }

    #[test]
    fn a_repository_by_its_url() {
        // autorewritten
        let rest = |url: &str| repository_of(Repository::Rest { url: url.into() });
        assert_eq!(
            rest("rest:https://bko@nas:8000/x").unwrap(),
            r#"{"kind":"rest","url":"rest:https://bko@nas:8000/x"}"#
        );
        // An empty password is one too.
        for url in [
            "rest:https://bko:secret@nas:8000/x",
            "rest:https://bko:@nas:8000/x",
        ] {
            assert_eq!(
                rest(url).unwrap_err(),
                "the REST URL holds a password: system.json never does"
            );
        }
        // bko-store's form, by its path, is written as given.
        assert_eq!(
            repository_of(Repository::Local {
                url: "/mnt/x/repo".into()
            })
            .unwrap(),
            r#"{"kind":"local","url":"/mnt/x/repo"}"#
        );
    }

    #[test]
    fn which_error_wins() {
        // autorewritten
        let id = install_id(UUID);
        // Everything is wrong; then one thing after another is put right.
        let not_dumps = [
            r#"{"format": "bko-store-scan"}"#,
            "[]",
            r#"{"schema": 1}"#,
            r#""bko-holt""#,
        ];
        for bad in not_dumps {
            let lay = json(bad);
            let mut i = inputs(&lay, &id);
            i.repository = Repository::Drive(Drive::new("", DriveFacts::default(), ""));
            i.layouts_since = Some("yesterday".into());
            assert_eq!(
                build(&i).unwrap_err(),
                "the layout isn't a bko-holt dump",
                "{bad}"
            );
        }
        let lay = dump();
        let mut i = inputs(&lay, &id);
        i.repository = Repository::Drive(Drive::new("", DriveFacts::default(), ""));
        i.layouts_since = Some("yesterday".into());
        i.since_unread = true;
        assert_eq!(build(&i).unwrap_err(), r#"the drive's file system UUID """#);
        i.repository = Repository::Drive(drive());
        assert_eq!(
            build(&i).unwrap_err(),
            r#"layouts_since "yesterday" isn't a time"#
        );
    }

    #[test]
    fn system_ids() {
        // autorewritten
        const DNS: [u8; 16] = [
            0x6b, 0xa7, 0xb8, 0x10, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4,
            0x30, 0xc8,
        ];
        let id = |text: &str| system_id(&install_id(text));
        assert_eq!(id(UUID), UUID);
        assert_eq!(id(&UUID.to_uppercase()), UUID);
        assert_eq!(id(&format!("root-{UUID}")), UUID);
        // Python's uuid.uuid5, in the DNS namespace and in bko-store's
        // (tests/bko_store.rs compares with bko-store itself).
        assert_eq!(
            uuid5(&DNS, b"python.org"),
            "886313e1-3b8a-5372-9b90-0c9aee199e5d"
        );
        assert_eq!(id("x"), "ab20811f-b991-5e58-b723-87f132491fa1");
        // The whole name counts, its `root-` and its case too.
        assert_eq!(id("root-x"), "4615b3fa-5691-5848-b864-b98c701f56ce");
        assert_eq!(id("root-X"), "4412ff2e-6d53-58a9-993b-21de5adbe158");
        assert!(is_uuid(&id("root-12345678901234567890")));
    }

    #[test]
    fn sha1_vectors() {
        // autorewritten
        let hex = |data: &[u8]| {
            let mut hex = String::new();
            for byte in sha1(data) {
                write!(hex, "{byte:02x}").unwrap();
            }
            hex
        };
        // FIPS 180's own examples.
        assert_eq!(hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // So many `a`: around where the padding takes one more block (from
        // Python's hashlib), and FIPS 180's million.
        for (len, hash) in [
            (55, "c1c8bbdc22796e28c0e15163d20899b65621d65a"),
            (56, "c2db330f6083854c99d4b5bfb6e8f29f201be699"),
            (63, "03f09f5b158a7a8cdad920bddc29b81c18a551f5"),
            (64, "0098ba824b5c16427bd7a1122a5a442a25ec644d"),
            (119, "ee971065aaa017e0632a8ca6c77bb3bf8b1dfc56"),
            (120, "f34c1488385346a55709ba056ddd08280dd4c6d6"),
            (1_000_000, "34aa973cd4c4daa4f61eeb2bdbad27316534016f"),
        ] {
            assert_eq!(hex(&vec![b'a'; len]), hash, "{len}");
        }
    }

    #[test]
    fn the_next_sequence() {
        // autorewritten
        assert_eq!(next_sequence(0, None), Ok(1));
        assert_eq!(next_sequence(41, None), Ok(42));
        // A restored older state: the snapshot's own is larger.
        assert_eq!(next_sequence(5, Some(9)), Ok(10));
        // A lost snapshot (forgotten): the state's is larger.
        assert_eq!(next_sequence(9, Some(5)), Ok(10));
        // A clock set back: the newest by time (7) is not the largest (12).
        assert_eq!(next_sequence(0, [7, 12, 3]), Ok(13));
        assert_eq!(next_sequence(u64::MAX - 1, None), Ok(u64::MAX));
        let full = Err("sequence can't go higher".to_string());
        assert_eq!(next_sequence(u64::MAX, None), full);
        assert_eq!(next_sequence(0, [u64::MAX]), full);
    }

    #[test]
    fn the_sequence_of_a_system_json() {
        // autorewritten
        for (format, sequence, read) in [
            (FORMAT, "7", Some(7)),
            (FORMAT, "0", Some(0)),
            (FORMAT, "18446744073709551615", Some(u64::MAX)),
            (FORMAT, "-1", None),
            (FORMAT, "7.0", None),
            (FORMAT, r#""7""#, None),
            (DUMP_FORMAT, "7", None),
        ] {
            let doc = json(&format!(
                r#"{{"format": "{format}", "sequence": {sequence}}}"#
            ));
            assert_eq!(sequence_of(&doc), read, "{format} {sequence}");
        }
    }

    #[test]
    fn stamps() {
        // autorewritten
        for (time, stamped) in [
            ("2026-12-01T02:00:03Z", Some("2026-12-01T02:00:03Z")),
            (
                "2026-12-01T03:00:03.999+01:00",
                Some("2026-12-01T02:00:03Z"),
            ),
            ("1970-01-01T00:00:00Z", Some("1970-01-01T00:00:00Z")),
            // Before 1970, the second in UTC only.
            ("1969-12-31T23:59:59Z", None),
            ("1970-01-01T00:59:59+01:00", None),
            ("", None),
        ] {
            assert_eq!(stamp(time).as_deref(), stamped, "{time}");
        }
    }

    fn snapshot_at(time: &str) -> Snapshot {
        let id = "ab".repeat(32);
        snapshot(&json(&format!(
            r#"{{"id": "{id}", "time": "{time}", "tree": "t", "paths": ["/"], "tags": []}}"#
        )))
        .unwrap()
    }

    #[test]
    fn since_by_a_snapshots_system_json() {
        // autorewritten
        let taken = snapshot_at("2026-12-01T03:00:03.999999+01:00");
        let old = snapshot_at("1969-12-31T23:59:59Z");
        let since = |system: &str, snapshot| snapshot_since(Some(&json(system)), snapshot);

        // bko-store reads any document's own time, then wants a system.json.
        for format in ["backotter-system", "something"] {
            let system = format!(
                r#"{{"format": "{format}", "layouts_since": "2026-11-20T11:00:00+01:00"}}"#
            );
            assert_eq!(
                since(&system, Some(&taken)).as_deref(),
                Some("2026-11-20T10:00:00Z")
            );
        }
        assert_eq!(since(r#"{"format": "something"}"#, Some(&taken)), None);
        assert_eq!(snapshot_since(None, Some(&taken)), None);

        // Without a time of its own, the snapshot's.
        for system in [
            r#"{"format": "backotter-system"}"#,
            r#"{"format": "backotter-system", "layouts_since": "soon"}"#,
            r#"{"format": "backotter-system", "layouts_since": "1969-12-31T23:59:59Z"}"#,
        ] {
            assert_eq!(
                since(system, Some(&taken)).as_deref(),
                Some("2026-12-01T02:00:03Z"),
                "{system}"
            );
            assert_eq!(since(system, Some(&old)), None);
            assert_eq!(since(system, None), None);
        }
    }

    #[test]
    fn since_by_the_sticks_copy() {
        // autorewritten
        let stick = json(&format!(
            r#"{{"backup": {{"repository_id": "{REPO}"}}, "layouts_since": "2026-11-01T01:00:00+01:00"}}"#
        ));
        assert_eq!(
            stick_since(&stick, REPO).as_deref(),
            Some("2026-11-01T00:00:00Z")
        );
        assert_eq!(stick_since(&stick, "other"), None);
        // One that names no repository is for none.
        let stick = json(r#"{"layouts_since": "2026-11-01T00:00:00Z"}"#);
        assert_eq!(stick_since(&stick, ""), None);
    }

    #[test]
    fn the_earliest_since() {
        // autorewritten
        // By the time, not the text; no time and one before 1970 don't count.
        assert_eq!(
            earliest([
                Some("2026-11-20T10:00:00Z"),
                None,
                Some("2026-11-20T10:00:00+01:00"),
                Some("1969-12-31T23:59:59Z"),
                Some("bad")
            ])
            .as_deref(),
            Some("2026-11-20T09:00:00Z")
        );
        assert_eq!(earliest::<_, &str>([None, None]), None);
    }

    #[test]
    fn since_after_a_pass() {
        // autorewritten
        let taken = snapshot_at("2026-12-01T03:00:03.999999+01:00");
        for (known, since) in [
            (Some("2026-11-20T11:00:00+01:00"), "2026-11-20T10:00:00Z"),
            (None, "2026-12-01T02:00:03Z"),
            (Some("soon"), "2026-12-01T02:00:03Z"),
        ] {
            assert_eq!(since_after_pass(known, &taken).as_deref(), Some(since));
        }
        let old = snapshot_at("1969-12-31T23:59:59Z");
        assert_eq!(since_after_pass(None, &old), None);
    }

    #[test]
    fn names() {
        // autorewritten
        assert_eq!(
            written_by(),
            format!("bko-backup {}", env!("CARGO_PKG_VERSION"))
        );
        let how = [How::Snapshot, How::Quiescent, How::LiveUnchanged, How::Live];
        assert_eq!(
            how.map(How::as_str),
            ["snapshot", "quiescent", "live-unchanged", "live"]
        );
        assert_eq!(ROOT_KEY, "snapshot_root");
    }
}
