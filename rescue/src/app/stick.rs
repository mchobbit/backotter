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

    /// What a member can hold instead of a text that says something.
    const NO_TEXT: [&str; 6] = ["null", r#""""#, "7", "true", "{}", r#"["x"]"#];

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"))
    }

    /// A `stick --json` recorded in testvm/rescue/scenarios.
    fn recorded(scenario: &str) -> Value {
        let path = format!("{}/../testvm/rescue/scenarios/{scenario}/02-stick/stdout", env!("CARGO_MANIFEST_DIR"));
        json(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
    }

    /// What is read from a document with this `config`, and MORE members.
    fn stick(config: &str, more: &str) -> Stick {
        read(&json(&format!(r#"{{"format":"bko-holt-stick","schema":1,"config":{config}{more}}}"#)), Some("0.2.6")).unwrap()
    }

    /// The machines of a good stick with these rows.
    fn machines(rows: &str) -> Vec<Machine> {
        stick(r#"{"state":"ok"}"#, &format!(r#","machines":[{rows}]"#)).machines
    }

    fn machine(row: &str) -> Machine {
        machines(row).remove(0)
    }

    /// What an empty row gives.
    fn blank_machine() -> Machine {
        // autorewritten
        Machine {
            install_id: String::new(),
            path: None,
            state: "unknown".to_string(),
            why: None,
            hostname: None,
            os: None,
            written: None,
            this_computer: false,
            repo_kind: None,
            repo_url: None,
            drive: None,
            repository_id: None,
            keyboard: None,
            time: None,
            hint: None,
            layout: OnStick::Unknown,
            layouts_since: None,
            layouts_since_sent: false,
        }
    }

    fn drive(text: &str) -> Option<Drive> {
        Drive::read(Some(&json(text)))
    }

    fn bare_drive(uuid: &str, path: &str) -> Drive {
        Drive { uuid: uuid.to_string(), label: None, serial: None, fstype: None, path: path.to_string(), luks_uuid: None }
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    /// `Machine` and `Stick` have no `==`: their `Debug` shows every field.
    #[track_caller]
    fn assert_same<T: std::fmt::Debug>(got: &T, want: &T, about: &str) {
        let (got, want) = (format!("{got:#?}"), format!("{want:#?}"));
        assert!(got == want, "{about}\ngot {got}\nwant {want}");
    }

    #[test]
    fn the_recorded_sticks() {
        // autorewritten
        // Each machine as `hostname, OS, state`, `*` when it can be chosen.
        for (scenario, state, want) in [
            ("stick-three", "ok", "lovelace, Debian 13, ok*; babbage, Fedora 45, ok*; hopper, FreeBSD 15.0, ok*"),
            (
                "stick-failing",
                "ok",
                "lovelace, Debian 13, ok*; babbage, Fedora 45, checksum_bad; hopper, FreeBSD 15.0, schema_unknown; \
                 turing, Debian 12, checksum_missing",
            ),
            ("stick-missing", "missing", ""),
        ] {
            let stick = read(&recorded(scenario), Some("0.2.6")).unwrap();
            let row = |m: &Machine| {
                format!("{}, {}, {}{}", m.name().as_str(), m.os.as_deref().unwrap(), m.state, if m.ok() { "*" } else { "" })
            };
            let rows: Vec<String> = stick.machines.iter().map(row).collect();
            assert_eq!((stick.state.as_str(), rows.join("; ").as_str()), (state, want), "{scenario}");
            // From a bko-holt before `layouts_since`, on another computer.
            assert!(stick.machines.iter().all(|m| !m.this_computer && !m.layouts_since_sent), "{scenario}");
        }
        // With no version from the api document any will do.
        let lovelace = read(&recorded("stick-three"), None).unwrap().machines.remove(0);
        assert_eq!(lovelace.hint.as_deref(), Some("the boat's name, then the year we moved"));
        assert!(read(&recorded("stick-this-computer"), None).unwrap().machines[0].this_computer);
    }

    #[test]
    fn a_document_this_cannot_read() {
        // autorewritten
        // In the order of the checks: each has the faults of those below it.
        for (doc, want) in [
            ("[]", "not a bko-holt-stick document"),
            (r#"{"schema":2,"version":"0.3.0"}"#, "not a bko-holt-stick document"),
            (r#"{"format":"bko-holt-stick-copy","schema":2,"version":"0.3.0"}"#, "not a bko-holt-stick document"),
            (r#"{"format":"bko-holt-stick","schema":2,"version":"0.3.0"}"#, r#"bko-holt-stick schema Some("2"), not 1"#),
            (r#"{"format":"bko-holt-stick","schema":"1","version":"0.3.0"}"#, r#"bko-holt-stick schema Some("\"1\""), not 1"#),
            (r#"{"format":"bko-holt-stick","version":"0.3.0"}"#, "bko-holt-stick schema None, not 1"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":"0.3.0"}"#, "written by bko-holt 0.3.0, not 0.2.6"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":"0.2"}"#, "written by bko-holt 0.2, not 0.2.6"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":"0.2.60"}"#, "written by bko-holt 0.2.60, not 0.2.6"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":""}"#, "written by bko-holt , not 0.2.6"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":"0.2.6"}"#, "no config"),
            (r#"{"format":"bko-holt-stick","schema":1,"version":null}"#, "no config"),
            (r#"{"format":"bko-holt-stick","schema":1}"#, "no config"),
        ] {
            assert_eq!(read(&json(doc), Some("0.2.6")).unwrap_err(), want, "{doc}");
        }
    }

    #[test]
    fn the_config_partition() {
        // autorewritten
        let bare = |state: &str| Stick {
            state: state.to_string(),
            why: None,
            dev: None,
            from_ram_copy: false,
            fat_id: None,
            machines: vec![],
        };
        let full = r#"{"state":"ok","why":"a reason","dev":"/dev/sdc3"}"#;
        let want = Stick { why: some("a reason"), dev: some("/dev/sdc3"), machines: vec![blank_machine()], ..bare("ok") };
        assert_same(&stick(full, r#","machines":[{}]"#), &want, full);
        // No settings but in state `ok`, whatever the document lists.
        for state in ["missing", "damaged", "two_sticks", "unreadable", "new_state", "OK", ""] {
            assert_same(&stick(&format!(r#"{{"state":"{state}"}}"#), r#","machines":[{}]"#), &bare(state), state);
        }
        for config in ["null", "7", "{}", r#"{"state":null}"#, r#"{"state":true,"why":"","dev":""}"#] {
            assert_same(&stick(config, r#","machines":[{}]"#), &bare("unknown"), config);
        }
        for (from, want) in [(r#""ram_copy""#, true), (r#""stick""#, false), ("null", false), ("true", false)] {
            assert_eq!(stick(full, &format!(r#","config_from":{from}"#)).from_ram_copy, want, "{from}");
        }
    }

    #[test]
    fn each_member_of_a_row_in_its_place() {
        // autorewritten
        let full_row = r#"{"install_id":"id-1","path":"backotter/machines/id-1/system.json","state":"ok","why":"a reason",
            "hostname":"lovelace","os":{"id":"debian","version_id":"13"},"written":"2026-11-22T01:00:11Z","this_computer":true,
            "repository":{"kind":"sftp","url":"sftp://nas.local/lovelace","drive":{"uuid":"ABCD-1234","path":"repo"}},
            "repository_id":"fb1e7ec9","keyboard":{"layout":"gb"},"time":{"zone":"UTC"},"password_hint":"the boat's name",
            "layout":{"state":"present"},"layouts_since":"2026-11-21T00:00:00Z"}"#;
        let full = Machine {
            install_id: "id-1".to_string(),
            path: some("backotter/machines/id-1/system.json"),
            state: "ok".to_string(),
            why: some("a reason"),
            hostname: some("lovelace"),
            os: some("Debian 13"),
            written: some("2026-11-22T01:00:11Z"),
            this_computer: true,
            repo_kind: some("sftp"),
            repo_url: some("sftp://nas.local/lovelace"),
            drive: Some(bare_drive("ABCD-1234", "repo")),
            repository_id: some("fb1e7ec9"),
            keyboard: Some(json(r#"{"layout":"gb"}"#)),
            time: Some(json(r#"{"zone":"UTC"}"#)),
            hint: some("the boat's name"),
            layout: OnStick::Present,
            layouts_since: some("2026-11-21T00:00:00Z"),
            layouts_since_sent: true,
        };
        assert_same(&machine(full_row), &full, "the full row");
        for row in ["{}", "null", "7", r#"{"os":{},"kind":"local","layout":{}}"#, r#"{"os":7,"repository":7,"layout":7}"#] {
            assert_same(&machine(row), &blank_machine(), row);
        }
        type Clear = fn(&mut Machine);
        // A text member that says nothing is as if it weren't there, and
        // changes no other.
        let clears: [(&str, Clear); 10] = [
            ("install_id", |m| m.install_id.clear()),
            ("path", |m| m.path = None),
            ("why", |m| m.why = None),
            ("hostname", |m| m.hostname = None),
            ("os", |m| m.os = None),
            ("written", |m| m.written = None),
            ("repository_id", |m| m.repository_id = None),
            ("password_hint", |m| m.hint = None),
            ("repository.kind", |m| m.repo_kind = None),
            ("repository.url", |m| m.repo_url = None),
        ];
        for (member, clear) in clears {
            for nothing in NO_TEXT {
                let mut row = json(full_row);
                match member.split_once('.') {
                    Some((outer, inner)) => row.get_mut(outer).unwrap().put(inner, json(nothing)),
                    None => row.put(member, json(nothing)),
                }
                let mut want = full.clone();
                clear(&mut want);
                assert_same(&machine(&row.compact()), &want, &format!("{member}: {nothing}"));
            }
        }
    }

    #[test]
    fn members_that_are_not_plain_texts() {
        // autorewritten
        // The state is kept as it is given, an empty one too.
        for (state, want) in [(r#""checksum_bad""#, "checksum_bad"), (r#""""#, ""), ("null", "unknown"), ("true", "unknown")] {
            assert_eq!(machine(&format!(r#"{{"state":{state}}}"#)).state, want, "{state}");
        }
        for (this, want) in [("true", true), ("false", false), ("null", false), ("1", false), (r#""true""#, false)] {
            assert_eq!(machine(&format!(r#"{{"this_computer":{this}}}"#)).this_computer, want, "{this}");
        }
        // Sections are passed on whatever they hold; only null is none.
        for section in ["null", "{}", r#""""#, "false", r#"{"a":[null]}"#] {
            let want = Some(json(section)).filter(|v| !v.is_null());
            let m = machine(&format!(r#"{{"keyboard":{section}}}"#));
            assert_eq!((m.keyboard, m.time), (want.clone(), None), "{section}");
            let m = machine(&format!(r#"{{"time":{section}}}"#));
            assert_eq!((m.keyboard, m.time), (None, want), "{section}");
        }
    }

    #[test]
    fn at_most_64_machines_and_one_this_computer() {
        // autorewritten
        // Of N rows, those of HERE "this computer": how many are read, and
        // which still are it.
        let read_rows = |n: usize, here: &[usize]| {
            let row = |i| format!(r#"{{"install_id":"{i}","this_computer":{}}}"#, here.contains(&i));
            let got = machines(&(0..n).map(row).collect::<Vec<_>>().join(","));
            assert!(got.iter().enumerate().all(|(i, m)| m.install_id == i.to_string()), "in their order");
            (got.len(), (0..got.len()).filter(|&i| got[i].this_computer).collect::<Vec<_>>())
        };
        assert_eq!(read_rows(0, &[]), (0, vec![]));
        assert_eq!(read_rows(3, &[1]), (3, vec![1]));
        assert_eq!(read_rows(3, &[0, 2]), (3, vec![]), "two would be a bko-holt bug: none is");
        assert_eq!(read_rows(3, &[0, 1, 2]), (3, vec![]));
        assert_eq!(read_rows(64, &[63]), (64, vec![63]));
        assert_eq!(read_rows(65, &[63, 64]), (64, vec![63]), "a row not read doesn't count");
        for no_list in ["", r#","machines":null"#, r#","machines":{"0":{}}"#] {
            assert!(stick(r#"{"state":"ok"}"#, no_list).machines.is_empty(), "{no_list}");
        }
    }

    #[test]
    fn a_machine_that_can_be_chosen() {
        // autorewritten
        let (sftp, private) = ("sftp://nas.local/x", "/run/bko-backup/target/backotter/machines/x/repo");
        let good_drive = r#"{"uuid":"ABCD-1234","path":"repo"}"#;
        for (state, hostname, url, drive, want) in [
            ("ok", "h", sftp, "null", true),
            // An older backup's private path (BB10's proof, finding 1):
            // read as before, an absolute path, no drive.
            ("ok", "h", private, "null", true),
            ("ok", "h", sftp, good_drive, true),
            // By its drive, its `url` null, or no address this can open.
            ("ok", "h", "", good_drive, true),
            ("ok", "h", "ftp://nas.local/x", good_drive, true),
            // A drive this can't look for is none: the address decides.
            ("ok", "h", sftp, r#""sdb1""#, true),
            ("ok", "h", "", r#""sdb1""#, false),
            ("ok", "h", "ftp://nas.local/x", "null", false),
            ("ok", "h", "", "null", false),
            ("ok", "", sftp, good_drive, false),
            ("checksum_bad", "h", sftp, good_drive, false),
            ("OK", "h", sftp, good_drive, false),
            ("", "h", sftp, good_drive, false),
        ] {
            let row = format!(r#"{{"state":"{state}","hostname":"{hostname}","repository":{{"url":"{url}","drive":{drive}}}}}"#);
            assert_eq!(machine(&row).ok(), want, "{row}");
        }
    }

    #[test]
    fn the_name_of_a_machine() {
        let (longest, too_long, cut) = ("h".repeat(64), "h".repeat(65), "h".repeat(63) + ">");
        for (hostname, want) in
            [(None, "(no name)"), (some("a\u{1b}[2J\nb"), "a?[2J?b"), (some(&longest), &longest), (some(&too_long), &cut)]
        {
            assert_eq!(Machine { hostname, ..blank_machine() }.name().as_str(), want);
        }
    }

    #[test]
    fn a_layout_left_out_and_what_is_said_of_it() {
        // autorewritten
        let (room, too_big) = (Some("stick_full"), Some("system_too_big"));
        for (code, bytes, known, size, advice) in [
            (r#""stick_full""#, "7", room, Some(7), s::ADVICE_ROOM),
            (r#""stick_full""#, r#""7""#, room, None, s::ADVICE_ROOM),
            (r#""system_too_big""#, "0", too_big, Some(0), s::ADVICE_TOO_BIG),
            (r#""system_too_big""#, "-1", too_big, None, s::ADVICE_TOO_BIG),
            // Another code is none named, and its size is dropped.
            (r#""stick_full_x""#, "7", None, None, ""),
            (r#""stick""#, "7", None, None, ""),
            ("null", "7", None, None, ""),
        ] {
            let m = machine(&format!(r#"{{"layout":{{"state":"left_out","code":{code},"bytes":{bytes}}}}}"#));
            assert_eq!(m.layout, OnStick::LeftOut { code: known, bytes: size }, "{code}, {bytes}");
            assert_eq!(m.no_layout(), Some((s::left_out_why(known, size, false), advice)), "{code}, {bytes}");
            assert_eq!(m.layout_too_big(), known == too_big, "{code}, {bytes}");
        }
        assert_eq!(machine(r#"{"layout":{"state":"left_out"}}"#).layout, OnStick::LeftOut { code: None, bytes: None });
    }

    #[test]
    fn a_layout_not_left_out() {
        // autorewritten
        let none = Some((s::left_out_why(None, None, true), s::ADVICE_NONE));
        for (layout, want, said) in [
            (r#"{"state":"present","code":"system_too_big","bytes":7}"#, OnStick::Present, None),
            (r#"{"state":"none","code":"system_too_big","bytes":7}"#, OnStick::None, none),
            (r#"{"state":"new_state"}"#, OnStick::Unknown, None),
            (r#"{"state":""}"#, OnStick::Unknown, None),
            (r#"{"code":"stick_full"}"#, OnStick::Unknown, None),
            (r#""present""#, OnStick::Unknown, None),
            ("null", OnStick::Unknown, None),
        ] {
            let m = machine(&format!(r#"{{"layout":{layout}}}"#));
            assert_eq!((&m.layout, m.no_layout(), m.layout_too_big()), (&want, said, false), "{layout}");
        }
    }

    #[test]
    fn layouts_since_as_a_time() {
        // autorewritten
        // Open question 22: absent or null is none; a time is its seconds;
        // anything else is the earliest time (fail closed).  Open question
        // 32: a null was sent all the same.
        for (row, text, secs, sent) in [
            ("{}", None, None, false),
            (r#"{"layouts_since":null}"#, None, None, true),
            (r#"{"layouts_since":"2026-11-21T00:00:00Z"}"#, Some("2026-11-21T00:00:00Z"), Some(1_795_219_200), true),
            (r#"{"layouts_since":"2026-11-21T01:00:00+01:00"}"#, Some("2026-11-21T01:00:00+01:00"), Some(1_795_219_200), true),
            (r#"{"layouts_since":"yesterday"}"#, Some("yesterday"), Some(i64::MIN), true),
            (r#"{"layouts_since":""}"#, Some(""), Some(i64::MIN), true),
            (r#"{"layouts_since":7}"#, Some(""), Some(i64::MIN), true),
        ] {
            let m = machine(row);
            assert_eq!((m.layouts_since.as_deref(), m.layouts_since_secs(), m.layouts_since_sent), (text, secs, sent), "{row}");
        }
    }

    #[test]
    fn names_of_operating_systems() {
        // autorewritten
        for (os, want) in [
            (r#"{"id":"debian","version_id":"13"}"#, Some("Debian 13")),
            (r#"{"id":"arch"}"#, Some("Arch")),
            (r#"{"id":"arch","version_id":""}"#, Some("Arch")),
            (r#"{"id":"arch","version_id":13}"#, Some("Arch")),
            // Not in the table, though near an id that is: as it is, but for
            // its first letter.
            (r#"{"id":"popOS-x","version_id":"2"}"#, Some("PopOS-x 2")),
            (r#"{"id":"cent"}"#, Some("Cent")),
            (r#"{"id":"Mx"}"#, Some("Mx")),
            (r#"{"id":"élan"}"#, Some("Élan")),
            (r#"{"id":"ßos"}"#, Some("SSos")),
            (r#"{"id":"7os"}"#, Some("7os")),
            // An empty id still counts as given.
            (r#"{"id":""}"#, Some("")),
            (r#"{"id":"","version_id":"2"}"#, Some(" 2")),
            (r#"{"id":null,"version_id":"2"}"#, None),
            (r#"{"version_id":"2"}"#, None),
            (r#""debian""#, None),
        ] {
            assert_eq!(os_label(&json(os)).as_deref(), want, "{os}");
        }
    }

    #[test]
    fn the_table_of_operating_systems() {
        // autorewritten
        // Most names are the id with its first letter in upper case; these,
        // in the table's order, are the ones that aren't.
        let mut odd = Vec::new();
        for (id, name) in OS_NAMES {
            assert_eq!(os_label(&json(&format!(r#"{{"id":"{id}"}}"#))).as_deref(), Some(*name), "an id that is there twice");
            if *name != id[..1].to_uppercase() + &id[1..] {
                odd.push(format!("{id}={name}"));
            }
        }
        let want = "rhel=RHEL, almalinux=AlmaLinux, centos=CentOS, opensuse-leap=openSUSE Leap, \
            opensuse-tumbleweed=openSUSE Tumbleweed, opensuse-microos=openSUSE MicroOS, endeavouros=EndeavourOS, \
            cachyos=CachyOS, nixos=NixOS, linuxmint=Mint, pop=Pop!_OS, elementary=elementary OS, mx=MX, aerynos=AerynOS, \
            freebsd=FreeBSD, midnightbsd=MidnightBSD, netbsd=NetBSD, openbsd=OpenBSD, dragonfly=DragonFly, omnios=OmniOS, \
            openindiana=OpenIndiana, illumos=illumos";
        assert_eq!(odd.join(", "), want);
        assert_eq!(OS_NAMES.len(), 41);
    }

    #[test]
    fn a_local_drive_by_its_file_system() {
        // autorewritten
        // bko-backup's `repository.drive`, each member in its place.
        let full = r#"{"uuid":"1b2c3d4e-0000-4000-8000-000000000001","label":"BKO","serial":"WX12","fstype":"ext4",
            "path":"backotter/machines/x/repo","luks_uuid":"5a5a-05"}"#;
        let want = Drive {
            label: some("BKO"),
            serial: some("WX12"),
            fstype: some("ext4"),
            luks_uuid: some("5a5a-05"),
            ..bare_drive("1b2c3d4e-0000-4000-8000-000000000001", "backotter/machines/x/repo")
        };
        assert_eq!(drive(full).as_ref(), Some(&want));
        assert_eq!(Drive::read(None), None);
        for bad in ["null", "7", r#""sdb1""#, "[]", "{}"] {
            assert_eq!(drive(bad), None, "{bad}");
        }

        let with = |key: &str, value: &str| {
            let mut v = json(full);
            v.put(key, json(value));
            Drive::read(Some(&v))
        };
        // Without its UUID or path it is none; without another, itself still.
        for nothing in NO_TEXT {
            assert_eq!((with("uuid", nothing), with("path", nothing)), (None, None), "{nothing}");
            assert_eq!(with("luks_uuid", nothing), Some(Drive { luks_uuid: None, ..want.clone() }), "{nothing}");
        }
        // Hints are trimmed, then none if a control character is left.
        let taken = [(r#"" BKO BACKUP ""#, some("BKO BACKUP")), (r#""\tWX12\n""#, some("WX12")), (r#""é/..""#, some("é/.."))];
        let not_taken = [r#"" \t ""#, r#""a\nb""#, r#""a\u0085b""#].into_iter().chain(NO_TEXT).map(|text| (text, None));
        for (text, hint) in taken.into_iter().chain(not_taken) {
            let (label, serial, fstype) = (hint.clone(), hint.clone(), hint);
            assert_eq!(with("label", text), Some(Drive { label, ..want.clone() }), "{text}");
            assert_eq!(with("serial", text), Some(Drive { serial, ..want.clone() }), "{text}");
            assert_eq!(with("fstype", text), Some(Drive { fstype, ..want.clone() }), "{text}");
        }
    }

    #[test]
    fn a_drive_this_can_look_for() {
        // autorewritten
        let (longest, too_long) = ("a".repeat(64), "a".repeat(65));
        let good = ["ABCD-1234", "azAZ09-", &longest].map(|uuid| (uuid, true));
        let bad = [&too_long, "../sdb1", "a b", "a_b", " a", "é"].map(|uuid| (uuid, false));
        for (uuid, good) in good.into_iter().chain(bad) {
            let as_uuid = drive(&format!(r#"{{"uuid":"{uuid}","path":"repo"}}"#));
            assert_eq!(as_uuid.map(|d| d.uuid), good.then(|| uuid.to_string()), "{uuid}");
            // A bad one of the LUKS container is none, the drive kept.
            let as_luks = drive(&format!(r#"{{"uuid":"u","path":"repo","luks_uuid":"{uuid}"}}"#));
            assert_eq!(as_luks.unwrap().luks_uuid, good.then(|| uuid.to_string()), "{uuid}");
        }

        let at = |path: &str| drive(&format!(r#"{{"uuid":"u","path":{}}}"#, Value::from(path).compact()));
        // At most 256 bytes, not characters: `é` is two.
        for path in ["backotter/machines/x/repo", "a b/é", "...", ".a/..b/c.", " ", &"p".repeat(256), &"é".repeat(128)] {
            assert_eq!(at(path), Some(bare_drive("u", path)));
        }
        let absolute = ["/", "/run/bko-backup/target/backotter/machines/x/repo"];
        let not_plain = ["a//b", "a/", ".", "./a", "a/./b", "a/.", "..", "../a", "backotter/../../etc", "a/.."];
        let control_or_long = ["a\nb", "a\u{7f}", "a\u{9b}b", &"p".repeat(257), &"é".repeat(129)];
        for path in absolute.iter().chain(&not_plain).chain(&control_or_long) {
            assert_eq!(at(path), None, "{path:?}");
        }
    }

    #[test]
    fn the_words_for_a_drive() {
        // autorewritten
        for (luks, fstype, serial, details) in [
            (None, None, None, ""),
            (some("5a5a"), None, None, " (encrypted)"),
            (None, some("ext4"), None, " (ext4)"),
            (None, None, some("WX12"), " (serial WX12)"),
            (some("5a5a"), some("ext4"), None, " (encrypted, ext4)"),
            (some("5a5a"), None, some("WX12"), " (encrypted, serial WX12)"),
            (None, some("ext4"), some("WX12"), " (ext4, serial WX12)"),
            (some("5a5a"), some("ext4"), some("WX12"), " (encrypted, ext4, serial WX12)"),
        ] {
            let mut d = Drive { luks_uuid: luks, fstype, serial, ..bare_drive("ABCD-1234", "repo") };
            assert_eq!(d.words(), format!("the drive with file system UUID ABCD-1234{details}"));
            d.label = some("BKO");
            assert_eq!(d.words(), format!("the drive labelled BKO{details}"));
        }

        // Each string is cleaned, a newline too, and cut at 48 characters,
        // the last `>`.
        let (longest, too_long, cut) = ("x".repeat(48), "x".repeat(49), "x".repeat(47) + ">");
        for (raw, shown) in [("a\u{1b}é\n\u{202e}", "a?é??"), (&longest, &longest), (&too_long, &cut)] {
            let mut d = Drive { serial: some(raw), fstype: some(raw), ..bare_drive(raw, "repo") };
            assert_eq!(d.words(), format!("the drive with file system UUID {shown} ({shown}, serial {shown})"));
            d.label = some(raw);
            assert_eq!(d.words(), format!("the drive labelled {shown} ({shown}, serial {shown})"));
        }
    }
}
