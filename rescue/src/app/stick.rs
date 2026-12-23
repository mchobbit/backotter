//! `bko-holt stick --json`'s document (holt-json.md, `bko-holt-stick`,
//! D11): the stick's config partition and the machines on it, read into
//! what the Machine screen shows.  Every string from it is cleaned before
//! it is shown; unknown values fail closed (Principle 6): a machine
//! whose `state` isn't `ok` can't be chosen, a `config.state` that isn't
//! `ok` is a stick with no settings.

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
    /// The backup tool left it out for the stick's room: CODE
    /// (`system_too_big`, `stick_full`, or None when it named another),
    /// BYTES the whole file's size, when bko-holt gave it.
    LeftOut { code: Option<&'static str>, bytes: Option<u64> },
    /// It carries none, and doesn't say why.
    None,
    /// Not said: a bko-holt from before the member, or one this doesn't
    /// read.  Nothing is said of it then.
    Unknown,
}

impl OnStick {
    fn read(v: Option<&Value>) -> OnStick {
        let Some(v) = v.filter(|v| v.as_object().is_some()) else { return OnStick::Unknown };
        match v.get_str("state") {
            Some("present") => OnStick::Present,
            Some("none") => OnStick::None,
            Some("left_out") => {
                let code = v.get_str("code").and_then(|c| LEFT_OUT_CODES.iter().copied().find(|&k| k == c));
                OnStick::LeftOut { code, bytes: code.and(v.get_u64("bytes")) }
            }
            _ => OnStick::Unknown,
        }
    }
}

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
    /// passed it on: a UTC time, or None when the stick says none.
    pub layouts_since: Option<String>,
    /// The row has the member at all, null or not: its bko-holt passes
    /// `layouts_since` on (from 26a79e4a), so a null means none, not
    /// "can't say" (review of open question 32).
    pub layouts_since_sent: bool,
}

impl Machine {
    /// It can be chosen: its settings are good, and its backups' address
    /// is one this stick can open (`repo::place`).
    pub fn ok(&self) -> bool {
        self.state == "ok" && self.hostname.is_some() && self.repo_url.as_deref().and_then(super::repo::place).is_some()
    }

    /// What to say of its layout before the password (holt-json.md's open
    /// question 18): None when it carries one, or when nothing is known;
    /// else why the stick holds none, and the advice for that reason alone.
    pub fn no_layout(&self) -> Option<(String, &'static str)> {
        match &self.layout {
            OnStick::Present | OnStick::Unknown => None,
            OnStick::None => Some((s::left_out_why(None, None, true), s::ADVICE_NONE)),
            OnStick::LeftOut { code, bytes } => Some((
                s::left_out_why(*code, *bytes, false),
                match code {
                    Some("stick_full") => s::ADVICE_ROOM,
                    Some("system_too_big") => s::ADVICE_TOO_BIG,
                    _ => "",
                },
            )),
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
        let t = self.layouts_since.as_deref()?;
        Some(super::time::parse_rfc3339(t).map_or(i64::MIN, |(s, _)| s))
    }

    /// The hostname, cleaned, or `(no name)`.
    pub fn name(&self) -> Clean {
        match &self.hostname {
            Some(h) => Clean::line(h, cap::HOSTNAME),
            None => Clean::ours(s::NO_NAME),
        }
    }
}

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

fn opt_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// `Debian 13`, `FreeBSD 15.0`.
pub fn os_label(os: &Value) -> Option<String> {
    let id = os.get("id").and_then(Value::as_str)?;
    let name = match OS_NAMES.iter().find(|(k, _)| *k == id) {
        Some((_, n)) => n.to_string(),
        None => {
            let mut c = id.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    };
    Some(match os.get("version_id").and_then(Value::as_str) {
        Some(v) if !v.is_empty() => format!("{name} {v}"),
        _ => name,
    })
}

/// The document, checked: its format and schema, and the version the api
/// document gave.
pub fn read(v: &Value, version: Option<&str>) -> Result<Stick, String> {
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
    let state = config.get_str("state").unwrap_or("unknown").to_string();
    let mut machines = Vec::new();
    if state == "ok" {
        for m in v.arr_at(&["machines"]).iter().take(64) {
            let repo = m.get("repository");
            machines.push(Machine {
                install_id: opt_str(m, "install_id").unwrap_or_default(),
                path: opt_str(m, "path"),
                state: m.get_str("state").unwrap_or("unknown").to_string(),
                why: opt_str(m, "why"),
                hostname: opt_str(m, "hostname"),
                os: m.get("os").and_then(os_label),
                written: opt_str(m, "written"),
                this_computer: m.get_bool("this_computer") == Some(true),
                repo_kind: repo.and_then(|r| opt_str(r, "kind")),
                repo_url: repo.and_then(|r| opt_str(r, "url")),
                repository_id: opt_str(m, "repository_id"),
                keyboard: m.get("keyboard").filter(|k| !k.is_null()).cloned(),
                time: m.get("time").filter(|t| !t.is_null()).cloned(),
                hint: opt_str(m, "password_hint"),
                layout: OnStick::read(m.get("layout")),
                // A string bko-holt checked, or a value it didn't send.
                layouts_since: match m.get("layouts_since") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(v.as_str().unwrap_or("").to_string()),
                },
                layouts_since_sent: m.get("layouts_since").is_some(),
            });
        }
    }
    // Two rows "this computer" would be a bko-holt bug: then none is.
    if machines.iter().filter(|m| m.this_computer).count() > 1 {
        for m in &mut machines {
            m.this_computer = false;
        }
    }
    let from_ram_copy = v.get_str("config_from") == Some("ram_copy");
    Ok(Stick { state, why: opt_str(config, "why"), dev: opt_str(config, "dev"), from_ram_copy, fat_id: None, machines })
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
