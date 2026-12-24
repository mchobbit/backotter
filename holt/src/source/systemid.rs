//! The LVM system ID of the installed system, worked out from its files as
//! its lvm2 does (`_init_system_id`, lib/commands/toolcontext.c): a VG with
//! that ID is the machine's own, though LVM on the stick takes it for
//! another host's.

use crate::json::Value;
use crate::probe::lvm::parse_config;

/// lvm2's `LVM_APPLICATION_ID`, for `appmachineid`.
const APP_ID: [u8; 16] = [
    0xf6, 0x44, 0x06, 0x83, 0x2c, 0x21, 0x40, 0xe8, 0xac, 0x54, 0x22, 0xd1, 0x08, 0x9a, 0xae, 0x03,
];

/// lvm2's `NAME_LEN`.
const MAX_ID: usize = 128;

/// The system IDs whose VGs the installed system opens: its own, and
/// lvmlocal.conf's `extra_system_ids`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Own {
    ids: Vec<String>,
    /// Its ID where that is its hostname.
    host: Option<String>,
}

impl Own {
    /// Whether ID is one of them.  A hostname may be given to the kernel
    /// short or in full: either form of it counts.
    pub fn has(&self, id: &str) -> bool {
        let short_of =
            |short: &str, full: &str| !short.contains('.') && full.split('.').next() == Some(short);
        self.ids.iter().any(|i| i == id)
            || self
                .host
                .as_ref()
                .is_some_and(|h| h == id || short_of(id, h) || short_of(h, id))
    }
}

/// `Own`, worked out.  READ gives a file of it (the path
/// from its root): Some(None) where there is none, None where it can't be
/// read.  None: they can't be worked out.
pub fn own_ids(read: &dyn Fn(&str) -> Option<Option<String>>) -> Option<Own> {
    // One tree in LVM, lvmlocal.conf's settings before lvm.conf's.
    let mut confs = Vec::new();
    for f in ["etc/lvm/lvmlocal.conf", "etc/lvm/lvm.conf"] {
        confs.extend(read(f)?);
    }
    // Host tags bring in files of their own (lvm_TAG.conf).
    for t in &confs {
        if words(t, "tags") > 0
            && !matches!(parse_config(t).ok()?.get("tags"), Some(Value::Obj(o)) if o.is_empty())
        {
            return None;
        }
    }
    let get = |section: &str, key: &str| -> Option<Option<Value>> {
        for t in &confs {
            if let Some(v) = setting(t, section, key)? {
                return Some(Some(v));
            }
        }
        Some(None)
    };
    let text = |v: Option<Value>| v?.as_str().map(str::to_string);
    let mut ids: Vec<String> = match get("local", "extra_system_ids")? {
        Some(Value::Arr(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(v) => vec![v.as_str()?.to_string()],
        None => Vec::new(),
    };
    let source = match get("global", "system_id_source")? {
        Some(v) => v.as_str()?.to_string(),
        None => return Some(Own { ids, host: None }),
    };
    let file = |path: &str| first_line(&read(path)??);
    let machine_id = || {
        // `global/etc` moves it.
        if get("global", "etc")?.is_some() {
            return None;
        }
        file("etc/machine-id").filter(|m| m.len() == 32)
    };
    let own = match source.to_ascii_lowercase().as_str() {
        "none" => return Some(Own { ids, host: None }),
        "uname" => {
            let host = as_id(&file("etc/hostname")?)?;
            return Some(Own {
                ids,
                host: Some(host),
            });
        }
        "lvmlocal" => text(get("local", "system_id")?)?,
        "machineid" | "machine-id" => machine_id()?,
        "appmachineid" => app_specific(&machine_id()?)?,
        "file" => file(&text(get("global", "system_id_file")?)?)?,
        _ => return None,
    };
    ids.push(as_id(&own)?);
    Some(Own { ids, host: None })
}

/// How often a configuration names WORD, comments and strings aside.
fn words(text: &str, word: &str) -> usize {
    text.lines()
        .map(|l| {
            let mut quoted = false;
            let mut bare = String::new();
            let mut it = l.chars();
            while let Some(c) = it.next() {
                match c {
                    '\\' if quoted => {
                        it.next();
                    }
                    '"' => {
                        quoted = !quoted;
                        bare.push(' ');
                    }
                    '#' if !quoted => break,
                    _ if !quoted => bare.push(c),
                    _ => {}
                }
            }
            bare.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| *w == word)
                .count()
        })
        .sum()
}

/// SECTION/KEY in a configuration: Some(None) where it isn't set, None
/// where what it is can't be told (named twice, or somewhere else).
fn setting(text: &str, section: &str, key: &str) -> Option<Option<Value>> {
    match words(text, key) {
        0 => return Some(None),
        1 => {}
        _ => return None,
    }
    let v = parse_config(text).ok()?;
    let found = v
        .at(&[section, key])
        .or_else(|| v.get(&format!("{section}/{key}")))?;
    Some(Some(found.clone()))
}

/// The first line of a file that isn't blank or a comment, as lvm2 reads an
/// ID from one.
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split('#').next())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// `system_id_from_string`: from its first letter or digit on, the
/// characters an ID may have.
fn as_id(s: &str) -> Option<String> {
    let id: String = s
        .chars()
        .skip_while(|c| !c.is_ascii_alphanumeric())
        .filter(|c| c.is_ascii_alphanumeric() || "._-+".contains(*c))
        .take(MAX_ID)
        .collect();
    (!id.is_empty() && !id.starts_with("localhost")).then_some(id)
}

/// `sd_id128_get_machine_app_specific`: the first half of
/// HMAC-SHA256(machine ID, application ID), marked a version 4 UUID.
fn app_specific(machine_id: &str) -> Option<String> {
    let id = crate::ovlorigin::unhex(machine_id).filter(|m| m.len() == 16)?;
    let pad = |x: u8| -> Vec<u8> {
        (0..64)
            .map(|i| id.get(i).copied().unwrap_or(0) ^ x)
            .collect()
    };
    let inner = crate::bytes::sha256(&[pad(0x36), APP_ID.to_vec()].concat());
    let mut h = crate::bytes::sha256(&[pad(0x5c), inner.to_vec()].concat());
    h[6] = (h[6] & 0x0f) | 0x40;
    h[8] = (h[8] & 0x3f) | 0x80;
    Some(crate::bytes::hex(&h[..16]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(files: &[(&str, &str)]) -> Option<Own> {
        own_ids(&|p| {
            Some(
                files
                    .iter()
                    .find(|(f, _)| p.trim_start_matches('/') == *f)
                    .map(|(_, t)| (*t).to_string()),
            )
        })
    }

    #[test]
    fn the_installed_systems_own_id_by_each_source() {
        const MID: &str = "0123456789abcdef0123456789abcdef";
        let conf = |source: &str| {
            format!(
                "# system_id_source = \"uname\"\nglobal {{\n\tumask = 077\n\tsystem_id_source = \"{source}\"\n\tsystem_id_file = \"/etc/lvm/id\"\n}}\n"
            )
        };
        let with = |source: &str| {
            ids(&[
                ("etc/lvm/lvm.conf", &conf(source)),
                (
                    "etc/lvm/lvmlocal.conf",
                    "local {\n # system_id = \"no\"\n system_id = \" this box!\"\n extra_system_ids = [ \"old\" ]\n}\n",
                ),
                ("etc/lvm/id", "\n# mine\n  file-id # here\nmore\n"),
                ("etc/hostname", "nas.example\n"),
                ("etc/machine-id", &format!("{MID}\n")),
            ])
        };
        for (source, id) in [
            ("uname", "nas.example"),
            ("lvmlocal", "thisbox"),
            ("machineid", MID),
            // systemd-id128 --app-specific=f644... of it.
            ("appmachineid", "e04dc1622fd546c992a77a2d2421761f"),
            ("file", "file-id"),
        ] {
            let own = with(source).unwrap();
            assert!(own.has("old") && own.has(id), "{source}: {own:?}");
            assert!(!own.has("other") && !own.has("na"), "{source}: {own:?}");
        }
        let none = with("none").unwrap();
        assert!(none.has("old") && !none.has("thisbox"));
        assert_eq!(with("dmi"), None);
        assert_eq!(ids(&[]), Some(Own::default()));
        // lvm.conf as shipped: all of it commented out, but for sections.
        assert_eq!(
            ids(&[(
                "etc/lvm/lvm.conf",
                "global {\n\t# system_id_source = \"none\"\n}\ntags {\n}\n"
            )]),
            Some(Own::default())
        );
    }

    #[test]
    fn a_hostname_is_own_short_or_in_full() {
        let own = |host: &str| {
            ids(&[
                (
                    "etc/lvm/lvm.conf",
                    "global { system_id_source = \"uname\" }",
                ),
                ("etc/hostname", host),
            ])
            .unwrap()
        };
        assert!(own("nas.example.org").has("nas") && own("nas").has("nas.example.org"));
        assert!(
            !own("nas.example.org").has("nas.other.org") && !own("nas").has("nas2.example.org")
        );
        // Only a hostname's.
        let local = ids(&[
            (
                "etc/lvm/lvm.conf",
                "global { system_id_source = \"lvmlocal\" }",
            ),
            ("etc/lvm/lvmlocal.conf", "local { system_id = \"nas.a\" }"),
        ]);
        assert!(!local.unwrap().has("nas"));
    }

    #[test]
    fn an_id_that_cant_be_worked_out_is_none() {
        let uname = "global { system_id_source = \"uname\" }\n";
        for files in [
            // No hostname, or none LVM takes.
            &[("etc/lvm/lvm.conf", uname)][..],
            &[("etc/lvm/lvm.conf", uname), ("etc/hostname", "localhost\n")],
            &[
                ("etc/lvm/lvm.conf", "global/system_id_source=\"machineid\""),
                ("etc/machine-id", "uninitialized\n"),
            ],
            // Set twice, not LVM's syntax, host tags.
            &[
                (
                    "etc/lvm/lvm.conf",
                    "global { system_id_source = \"uname\" }\nglobal { system_id_source = \"none\" }\n",
                ),
                ("etc/hostname", "nas\n"),
            ],
            &[
                ("etc/lvm/lvm.conf", "global { system_id_source = \"uname\""),
                ("etc/hostname", "nas\n"),
            ],
            &[("etc/lvm/lvm.conf", "tags { hosttags = 1 }\n")],
        ] {
            assert_eq!(ids(files), None, "{files:?}");
        }
        assert_eq!(own_ids(&|_| None), None);
    }
}
