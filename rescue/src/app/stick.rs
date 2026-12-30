//! `bko-holt stick --json`'s document (holt-json.md, `bko-holt-stick`,
//! D11): the stick's config partition and the machines on it, read into
//! what the Machine screen shows.
//!
//! Every string from it is cleaned before it is shown.  Unknown values
//! fail closed (Principle 6): a machine whose `state` isn't `ok` can't be
//! chosen, and a stick whose `config.state` isn't `ok` has no settings.

use crate::json::Value;
use crate::text::{cap, Clean};

use super::strings as s;

/// The schema of `bko-holt-stick` this reads.
pub const SCHEMA: u64 = 1;

/// Operating systems' names as people know them, by os-release's `ID`
/// (or bko-holt's own for the BSDs, illumos and Haiku); any other is
/// shown as it is, its first letter in upper case.
pub const OS_NAMES: &[(&str, &str)] = &[
    ("debian", "Debian"),
    ("ubuntu", "Ubuntu"),
    ("fedora", "Fedora"),
    ("rhel", "RHEL"),
    ("rocky", "Rocky"),
    ("almalinux", "AlmaLinux"),
    ("centos", "CentOS"),
    ("opensuse-leap", "openSUSE Leap"),
    ("opensuse-tumbleweed", "openSUSE Tumbleweed"),
    ("opensuse-microos", "openSUSE MicroOS"),
    ("arch", "Arch"),
    ("endeavouros", "EndeavourOS"),
    ("manjaro", "Manjaro"),
    ("cachyos", "CachyOS"),
    ("garuda", "Garuda"),
    ("gentoo", "Gentoo"),
    ("void", "Void"),
    ("alpine", "Alpine"),
    ("nixos", "NixOS"),
    ("guix", "Guix"),
    ("linuxmint", "Mint"),
    ("pop", "Pop!_OS"),
    ("elementary", "elementary OS"),
    ("kali", "Kali"),
    ("slackware", "Slackware"),
    ("devuan", "Devuan"),
    ("mx", "MX"),
    ("artix", "Artix"),
    ("solus", "Solus"),
    ("chimera", "Chimera"),
    ("aerynos", "AerynOS"),
    ("proxmox", "Proxmox"),
    ("freebsd", "FreeBSD"),
    ("midnightbsd", "MidnightBSD"),
    ("netbsd", "NetBSD"),
    ("openbsd", "OpenBSD"),
    ("dragonfly", "DragonFly"),
    ("omnios", "OmniOS"),
    ("openindiana", "OpenIndiana"),
    ("illumos", "illumos"),
    ("haiku", "Haiku"),
];

/// The codes of `layout_left_out` bko-holt passes on (its stick.rs's
/// `LAYOUT_LEFT_OUT_CODES`); any other is taken as none named.
pub const LEFT_OUT_CODES: &[&str] = &["system_too_big", "stick_full"];

/// Whether the machine's system.json on the stick carries its disk layout
/// (the row's `layout`, holt-json.md's open question 18).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnStick {
    Present,
    /// The backup tool left it out for the stick's room.  `code` is one of
    /// `LEFT_OUT_CODES`, None when it named another; `bytes` the size of the
    /// whole file, when bko-holt gave it with such a code.
    LeftOut {
        code: Option<&'static str>,
        bytes: Option<u64>,
    },
    /// It carries none, and doesn't say why.
    None,
    /// Not said: a bko-holt from before the member, or one this doesn't
    /// read.  Nothing is said of it then.
    Unknown,
}

impl OnStick {
    fn read(layout: Option<&Value>) -> OnStick {
        // autorewritten
        let Some(layout) = layout else { return OnStick::Unknown };
        match layout.get_str("state") {
            Some("present") => OnStick::Present,
            Some("none") => OnStick::None,
            Some("left_out") => {
                let named = layout.get_str("code");
                let code = LEFT_OUT_CODES.iter().copied().find(|&code| named == Some(code));
                // A size means nothing without the reason it belongs to.
                OnStick::LeftOut { code, bytes: code.and(layout.get_u64("bytes")) }
            }
            _ => OnStick::Unknown,
        }
    }
}

/// The text of member K; an empty one says nothing, so it is None too.
fn opt_str(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).filter(|text| !text.is_empty()).map(str::to_string)
}

/// `Debian 13`, `FreeBSD 15.0`: a row's `os` in words, None without an `id`.
pub fn os_label(os: &Value) -> Option<String> {
    // autorewritten
    let id = os.get_str("id")?;
    let name = match OS_NAMES.iter().find(|(known, _)| *known == id) {
        Some((_, name)) => name.to_string(),
        None => capitalized(id),
    };
    Some(match opt_str(os, "version_id") {
        Some(version) => format!("{name} {version}"),
        None => name,
    })
}

fn capitalized(word: &str) -> String {
    let mut rest = word.chars();
    let first = rest.next();
    first.into_iter().flat_map(char::to_uppercase).chain(rest).collect()
}

/// The drive a local repository is on (bko-backup's `repository.drive`,
/// docs/design/bko-backup.md, "Targets and repository layout"): its file
/// system's UUID, the hints it is looked for by when the UUID can't be
/// (its label, its disk's serial, its type), and the repository's path
/// from the file system's top.  Every string is cleaned before it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub uuid: String,
    pub label: Option<String>,
    pub serial: Option<String>,
    pub fstype: Option<String>,
    pub path: String,
    /// The LUKS container its file system is in (an encrypted drive), by
    /// its UUID: all that is here of it while it is locked.  None too in a
    /// backup from before bko-backup named it.
    pub luks_uuid: Option<String>,
}

/// The longest UUID taken: a GPT or btrfs one is 36 characters, a FAT
/// serial 9, an NTFS one 16.
pub const DRIVE_UUID_MAX: usize = 64;

/// The most characters of each string from the document in `Drive::words`.
const DRIVE_WORD_MAX: usize = 48;

impl Drive {
    /// The row's `repository.drive`, when its UUID and path are ones this
    /// can look for.  Anything else is none (fail closed: the machine's
    /// address then decides whether it can be chosen).  A hint or a LUKS
    /// UUID that can't be used is only left out: the drive can be looked for
    /// without it.
    pub fn read(v: Option<&Value>) -> Option<Drive> {
        // autorewritten
        let v = v?;
        let uuid = |key| opt_str(v, key).filter(|uuid| is_uuid(uuid));
        let hint = |key| {
            let text = v.get_str(key)?.trim();
            (!text.is_empty() && !text.contains(char::is_control)).then(|| text.to_string())
        };
        Some(Drive {
            uuid: uuid("uuid")?,
            label: hint("label"),
            serial: hint("serial"),
            fstype: hint("fstype"),
            path: opt_str(v, "path").filter(|path| is_path_from_top(path))?,
            luks_uuid: uuid("luks_uuid"),
        })
    }

    /// How the screens name it, cleaned: `the drive labelled L (encrypted,
    /// ext4, serial S)`, with only what is known in the brackets; by its
    /// file system's UUID when it has no label.
    pub fn words(&self) -> String {
        // autorewritten
        let clean = |text: &str| Clean::line(text, DRIVE_WORD_MAX).as_str().to_string();
        let name = match &self.label {
            Some(label) => s::drive_labelled(&clean(label)),
            None => s::drive_by_uuid(&clean(&self.uuid)),
        };
        let encrypted = self.luks_uuid.is_some().then(|| s::DRIVE_ENCRYPTED.to_string());
        let fstype = self.fstype.as_deref().map(clean);
        let serial = self.serial.as_deref().map(|serial| s::drive_serial(&clean(serial)));
        let details: Vec<String> = [encrypted, fstype, serial].into_iter().flatten().collect();
        if details.is_empty() {
            name
        } else {
            format!("{name} ({})", details.join(", "))
        }
    }
}

/// Letters, digits and `-` only, so it can't lead out of a folder it is
/// looked up in.
fn is_uuid(text: &str) -> bool {
    text.len() <= DRIVE_UUID_MAX && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Plain names from the file system's top down: no `.`, `..` or empty one
/// (so nothing absolute: that starts with an empty name), no control
/// character.
fn is_path_from_top(path: &str) -> bool {
    path.len() <= cap::LINE && !path.contains(char::is_control) && path.split('/').all(|name| !matches!(name, "" | "." | ".."))
}

/// The most machines taken from a document: bko-holt lists no more (its
/// stick.rs's `MACHINES_MAX`).
const MACHINES_MAX: usize = 64;

/// A machine on the stick: one row of the document's `machines`.
#[derive(Clone, Debug)]
pub struct Machine {
    pub install_id: String,
    /// Its system.json on the config partition, as bko-holt names it
    /// (`backotter/machines/ID/system.json`).
    pub path: Option<String>,
    /// `ok`, or why it can't be chosen (`checksum_bad`, ...).
    pub state: String,
    pub why: Option<String>,
    pub hostname: Option<String>,
    pub os: Option<String>,
    /// system.json's `written` (UTC), when the backup last wrote it.
    pub written: Option<String>,
    pub this_computer: bool,
    pub repo_kind: Option<String>,
    pub repo_url: Option<String>,
    /// A local repository's drive, by its file system (bko-backup's
    /// `repository.drive`): looked for on this computer's disks
    /// (drive.rs) in place of `repo_url`, which is null then.
    pub drive: Option<Drive>,
    pub repository_id: Option<String>,
    pub keyboard: Option<Value>,
    pub time: Option<Value>,
    /// The password hint: shown after two wrong passwords, never logged,
    /// stripped from bug reports.
    pub hint: Option<String>,
    /// Whether its system.json carries the disk layout.
    pub layout: OnStick,
    /// When its backups began to hold their own system.json (the row's
    /// `layouts_since`, holt-json.md's open question 22), as bko-holt
    /// passed it on: a UTC time, or None when the stick says none.  Empty
    /// for a value that isn't a string: `layouts_since_secs` then fails
    /// closed.
    pub layouts_since: Option<String>,
    /// The row has the member at all, null or not: its bko-holt passes
    /// `layouts_since` on (from 26a79e4a), so a null means none, not
    /// "can't say" (review of open question 32).
    pub layouts_since_sent: bool,
}

impl Machine {
    fn read(row: &Value) -> Machine {
        // autorewritten
        let text = |key| opt_str(row, key);
        let section = |key| row.get(key).filter(|v| !v.is_null()).cloned();
        let repository = row.get("repository").unwrap_or(&Value::Null);
        let layouts_since = row.get("layouts_since");
        Machine {
            install_id: text("install_id").unwrap_or_default(),
            path: text("path"),
            state: state_of(row),
            why: text("why"),
            hostname: text("hostname"),
            os: row.get("os").and_then(os_label),
            written: text("written"),
            this_computer: row.get_bool("this_computer") == Some(true),
            repo_kind: opt_str(repository, "kind"),
            repo_url: opt_str(repository, "url"),
            drive: Drive::read(repository.get("drive")),
            repository_id: text("repository_id"),
            keyboard: section("keyboard"),
            time: section("time"),
            hint: text("password_hint"),
            layout: OnStick::read(row.get("layout")),
            layouts_since: layouts_since.filter(|v| !v.is_null()).map(|v| v.as_str().unwrap_or_default().to_string()),
            layouts_since_sent: layouts_since.is_some(),
        }
    }

    /// It can be chosen: its settings are good, and its backups' address
    /// is one this stick can open (`repo::place`), or their drive is one
    /// it can look for.
    pub fn ok(&self) -> bool {
        let can_open = |url: &String| super::repo::place(url).is_some();
        self.state == "ok" && self.hostname.is_some() && (self.drive.is_some() || self.repo_url.as_ref().is_some_and(can_open))
    }

    /// What to say of its layout before the password (holt-json.md's open
    /// question 18): None when it carries one, or when nothing is known;
    /// else why the stick holds none, and the advice for that reason alone
    /// (empty when the reason has no name).
    pub fn no_layout(&self) -> Option<(String, &'static str)> {
        // autorewritten
        match self.layout {
            OnStick::Present | OnStick::Unknown => None,
            OnStick::None => Some((s::left_out_why(None, None, true), s::ADVICE_NONE)),
            OnStick::LeftOut { code, bytes } => {
                let advice = match code {
                    Some("stick_full") => s::ADVICE_ROOM,
                    Some("system_too_big") => s::ADVICE_TOO_BIG,
                    _ => "",
                };
                Some((s::left_out_why(code, bytes, false), advice))
            }
        }
    }

    /// Its layout was left out as too big for any stick (`system_too_big`):
    /// another stick can't hold it either, so the advice never offers one.
    pub fn layout_too_big(&self) -> bool {
        matches!(self.layout, OnStick::LeftOut { code: Some("system_too_big"), .. })
    }

    /// `layouts_since` as seconds since 1970: a backup at or after it
    /// holds its own layout, or failed its check (open question 22).  One
    /// this can't read is taken as the earliest time (fail closed: every
    /// backup then must hold its own).
    pub fn layouts_since_secs(&self) -> Option<i64> {
        let since = self.layouts_since.as_deref()?;
        Some(super::time::parse_rfc3339(since).map_or(i64::MIN, |(secs, _offset)| secs))
    }

    /// The hostname, cleaned, or `(no name)`.
    pub fn name(&self) -> Clean {
        match &self.hostname {
            Some(hostname) => Clean::line(hostname, cap::HOSTNAME),
            None => Clean::ours(s::NO_NAME),
        }
    }
}

/// The stick's config partition, and the machines on it.
#[derive(Clone, Debug)]
pub struct Stick {
    /// `ok`, `missing`, `damaged`, `two_sticks`, `unreadable`, or a state
    /// this doesn't know (then: no settings).
    pub state: String,
    pub why: Option<String>,
    /// Partition N's device, for the reports.
    pub dev: Option<String>,
    /// Read from the copy made at boot, the stick this system was started
    /// from gone (`config_from` `ram_copy`, docs/design/rescue-ram.md, R5b):
    /// nothing can be saved to the stick (R5c).
    pub from_ram_copy: bool,
    /// Partition N's FAT serial and labels, read off `dev` when bko-rescue
    /// read this document (Linux, from the stick): before it writes there,
    /// `dev` must still have them (docs/design/rescue-ram.md, L4).  None:
    /// not read, nothing to check.
    pub fat_id: Option<super::pending::FatId>,
    pub machines: Vec<Machine>,
}

/// The document, checked: its format and schema, and that it is from
/// `version`, the bko-holt the api document named (when both give one).
pub fn read(v: &Value, version: Option<&str>) -> Result<Stick, String> {
    // autorewritten
    if v.get_str("format") != Some("bko-holt-stick") {
        return Err("not a bko-holt-stick document".to_string());
    }
    if v.get_u64("schema") != Some(SCHEMA) {
        return Err(format!("bko-holt-stick schema {:?}, not {SCHEMA}", v.get("schema").map(Value::compact)));
    }
    if let (Some(want), Some(got)) = (version, v.get_str("version")) {
        if want != got {
            return Err(format!("written by bko-holt {got}, not {want}"));
        }
    }
    let config = v.get("config").ok_or("no config")?;
    let state = state_of(config);
    Ok(Stick {
        // A stick with no settings has no machines to choose, whatever the
        // document lists.
        machines: if state == "ok" { machines_in(v) } else { Vec::new() },
        state,
        why: opt_str(config, "why"),
        dev: opt_str(config, "dev"),
        from_ram_copy: v.get_str("config_from") == Some("ram_copy"),
        fat_id: None,
    })
}

fn machines_in(document: &Value) -> Vec<Machine> {
    // autorewritten
    let rows = document.arr_at(&["machines"]);
    let mut machines: Vec<Machine> = rows.iter().take(MACHINES_MAX).map(Machine::read).collect();
    // Two rows "this computer" would be a bko-holt bug: then none is.
    if machines.iter().filter(|m| m.this_computer).count() > 1 {
        for m in &mut machines {
            m.this_computer = false;
        }
    }
    machines
}

/// The `state` of a row or of the config partition.  One that isn't given
/// is `unknown`: anything but `ok` fails closed.
fn state_of(v: &Value) -> String {
    v.get_str("state").unwrap_or("unknown").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenario(name: &str, call: &str) -> Value {
        let p = format!("{}/../testvm/rescue/scenarios/{name}/{call}/stdout", env!("CARGO_MANIFEST_DIR"));
        crate::json::parse(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap()
    }

    #[test]
    fn the_recorded_sticks() {
        let st = read(&scenario("stick-three", "02-stick"), Some("0.2.6")).unwrap();
        assert_eq!(st.state, "ok");
        let names: Vec<_> = st.machines.iter().map(|m| (m.hostname.clone().unwrap(), m.os.clone().unwrap())).collect();
        assert_eq!(names[0], ("lovelace".to_string(), "Debian 13".to_string()));
        assert_eq!(names[2], ("hopper".to_string(), "FreeBSD 15.0".to_string()));
        assert!(st.machines.iter().all(|m| m.ok() && !m.this_computer));
        assert_eq!(st.machines[0].hint.as_deref(), Some("the boat's name, then the year we moved"));
        let st = read(&scenario("stick-this-computer", "02-stick"), None).unwrap();
        assert!(st.machines[0].this_computer);
        let st = read(&scenario("stick-failing", "02-stick"), None).unwrap();
        let states: Vec<&str> = st.machines.iter().map(|m| m.state.as_str()).collect();
        assert!(states.contains(&"checksum_bad") && states.contains(&"schema_unknown"));
        assert_eq!(st.machines.iter().filter(|m| m.ok()).count(), 1);
        let st = read(&scenario("stick-missing", "02-stick"), None).unwrap();
        assert_eq!((st.state.as_str(), st.machines.len()), ("missing", 0));
        assert!(read(&scenario("stick-three", "02-stick"), Some("0.3.0")).is_err(), "another version");
        assert!(read(&crate::json::parse(r#"{"format":"bko-holt-stick","schema":2}"#).unwrap(), None).is_err());
    }

    #[test]
    fn a_local_drive_by_its_file_system() {
        // bko-backup's `repository.drive` (its `url` null): the machine can
        // be chosen by it; one this can't look for is none, and the row
        // with no address then can't be chosen.
        let mut v = scenario("stick-three", "02-stick");
        let set = |v: &mut Value, r: &str| {
            if let Some(Value::Arr(ms)) = v.get_mut("machines") {
                ms[0].put("repository", crate::json::parse(r).unwrap());
            }
        };
        set(&mut v, r#"{"kind":"local","url":null,"drive":{"uuid":"1b2c3d4e-0000-4000-8000-000000000001","label":" BKO BACKUP ","serial":"WX12","fstype":"ext4","path":"backotter/machines/x/repo"}}"#);
        let m = &read(&v, None).unwrap().machines[0];
        assert!(m.ok() && m.repo_url.is_none());
        let d = m.drive.clone().unwrap();
        assert_eq!((d.uuid.as_str(), d.label.as_deref(), d.serial.as_deref(), d.fstype.as_deref(), d.path.as_str()), ("1b2c3d4e-0000-4000-8000-000000000001", Some("BKO BACKUP"), Some("WX12"), Some("ext4"), "backotter/machines/x/repo"));
        assert_eq!(d.words(), "the drive labelled BKO BACKUP (ext4, serial WX12)");
        set(&mut v, r#"{"kind":"local","url":null,"drive":{"uuid":"ABCD-1234","label":null,"serial":null,"fstype":null,"path":"backotter/machines/x/repo"}}"#);
        let m = &read(&v, None).unwrap().machines[0];
        assert_eq!(m.drive.as_ref().unwrap().words(), "the drive with file system UUID ABCD-1234");
        assert!(d.luks_uuid.is_none() && m.drive.as_ref().unwrap().luks_uuid.is_none(), "a document without the key");
        // In a LUKS container; one named by no UUID is none, the drive kept.
        for (luks, want, words) in [
            (r#""5a5a5a5a-0000-4000-8000-000000000005""#, Some("5a5a5a5a-0000-4000-8000-000000000005"), "the drive labelled BKO (encrypted, ext4)"),
            ("null", None, "the drive labelled BKO (ext4)"),
            (r#""../sdb1""#, None, "the drive labelled BKO (ext4)"),
            ("7", None, "the drive labelled BKO (ext4)"),
        ] {
            set(&mut v, &format!(r#"{{"kind":"local","url":null,"drive":{{"uuid":"ABCD-1234","label":"BKO","serial":null,"fstype":"ext4","path":"backotter/machines/x/repo","luks_uuid":{luks}}}}}"#));
            let d = read(&v, None).unwrap().machines[0].drive.clone().unwrap();
            assert_eq!((d.luks_uuid.as_deref(), d.words().as_str()), (want, words), "{luks}");
        }
        for bad in [
            r#"{"uuid":"","path":"backotter/machines/x/repo"}"#,
            r#"{"uuid":"../sdb1","path":"backotter/machines/x/repo"}"#,
            r#"{"uuid":"a b","path":"backotter/machines/x/repo"}"#,
            r#"{"uuid":"u","path":"/run/bko-backup/target/backotter/machines/x/repo"}"#,
            r#"{"uuid":"u","path":"backotter/../../etc"}"#,
            r#"{"uuid":"u","path":"backotter//repo"}"#,
            r#"{"uuid":"u"}"#,
            r#""sdb1""#,
        ] {
            set(&mut v, &format!(r#"{{"kind":"local","url":null,"drive":{bad}}}"#));
            let m = &read(&v, None).unwrap().machines[0];
            assert!(m.drive.is_none() && !m.ok(), "{bad}");
        }
        // An older backup's private path (BB10's proof, finding 1): read
        // as before, an absolute path, no drive.
        set(&mut v, r#"{"kind":"local","url":"/run/bko-backup/target/backotter/machines/x/repo"}"#);
        let m = &read(&v, None).unwrap().machines[0];
        assert!(m.ok() && m.drive.is_none());
        assert_eq!(m.repo_url.as_deref(), Some("/run/bko-backup/target/backotter/machines/x/repo"));
    }

    #[test]
    fn layouts_since_as_a_time() {
        // Open question 22: absent or null is none; a time is its seconds;
        // anything else is the earliest time (fail closed).
        let mut v = scenario("stick-three", "02-stick");
        assert!(read(&v, None).unwrap().machines.iter().all(|m| m.layouts_since.is_none() && m.layouts_since_secs().is_none() && !m.layouts_since_sent));
        let set = |v: &mut Value, x: Value| {
            if let Some(Value::Arr(ms)) = v.get_mut("machines") {
                ms[0].put("layouts_since", x);
            }
        };
        set(&mut v, Value::from("2026-11-21T00:00:00Z"));
        let m = &read(&v, None).unwrap().machines[0];
        assert_eq!(m.layouts_since_secs(), Some(1_795_219_200));
        for bad in [Value::from("yesterday"), Value::from(7u64), Value::from("")] {
            set(&mut v, bad.clone());
            assert_eq!(read(&v, None).unwrap().machines[0].layouts_since_secs(), Some(i64::MIN), "{bad:?}");
        }
        assert!(read(&v, None).unwrap().machines[0].layouts_since_sent);
        set(&mut v, Value::Null);
        let m = &read(&v, None).unwrap().machines[0];
        assert!(m.layouts_since_secs().is_none() && m.layouts_since_sent, "null: sent, and none");
    }
}
