//! The LVM system ID of the installed system, worked out from its files as
//! its lvm2 does (`_init_system_id`, lib/commands/toolcontext.c): a VG with
//! that ID is the machine's own, though LVM on the stick takes it for
//! another host's.

use crate::json::Value;
use crate::probe::lvm::parse_config;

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
        // autorewritten
        let short_of = |short: &str, full: &str| {
            full.split_once('.')
                .is_some_and(|(name, _domain)| name == short)
        };
        self.ids.iter().any(|own| own == id)
            || self
                .host
                .as_ref()
                .is_some_and(|host| host == id || short_of(id, host) || short_of(host, id))
    }
}

/// `Own`, worked out.  READ gives a file of the installed system (the path
/// from its root): Some(None) where there is none, None where it can't be
/// read.  None: they can't be worked out.
pub fn own_ids(read: &dyn Fn(&str) -> Option<Option<String>>) -> Option<Own> {
    // autorewritten
    // One tree in LVM, lvmlocal.conf's settings before lvm.conf's.
    let texts = [read("etc/lvm/lvmlocal.conf")?, read("etc/lvm/lvm.conf")?];
    let confs: Vec<Conf> = texts.into_iter().flatten().map(Conf::new).collect();
    // Host tags bring in files of their own (lvm_TAG.conf).
    if confs.iter().any(Conf::may_have_tags) {
        return None;
    }
    // The first file that names the key decides.  Some(None): none does.
    // None: what it is can't be told.
    let get = |section: &str, key: &str| match confs.iter().find(|c| c.count(key) > 0) {
        Some(conf) => conf.setting(section, key).map(Some),
        None => Some(None),
    };
    let text = |section: &str, key: &str| get(section, key)??.as_str().map(str::to_string);
    let file = |path: &str| first_line(&read(path)??);
    let machine_id = || {
        // `global/etc` moves it.
        if get("global", "etc")?.is_some() {
            return None;
        }
        file("etc/machine-id").filter(|id| id.len() == 32)
    };

    let ids = match get("local", "extra_system_ids")? {
        None => Vec::new(),
        Some(Value::Arr(ids)) => ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(id) => vec![id.as_str()?.to_string()],
    };
    let mut own = Own { ids, host: None };
    let Some(source) = get("global", "system_id_source")? else {
        return Some(own);
    };
    let id = match source.as_str()?.to_ascii_lowercase().as_str() {
        "none" => return Some(own),
        "uname" => {
            own.host = Some(as_id(&file("etc/hostname")?)?);
            return Some(own);
        }
        "lvmlocal" => text("local", "system_id")?,
        "machineid" | "machine-id" => machine_id()?,
        "appmachineid" => app_specific(&machine_id()?)?,
        "file" => file(&text("global", "system_id_file")?)?,
        _ => return None,
    };
    own.ids.push(as_id(&id)?);
    Some(own)
}

/// One of LVM's configuration files.
struct Conf {
    text: String,
    /// The text without its comments and strings.
    bare: String,
}

impl Conf {
    fn new(text: String) -> Self {
        let bare = bare(&text);
        Self { text, bare }
    }

    /// How often it names WORD; `section/key` names both.
    fn count(&self, word: &str) -> usize {
        self.bare
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| *w == word)
            .count()
    }

    /// Whether it may set host tags: it names `tags`, and its `tags` section
    /// isn't known to be empty.
    fn may_have_tags(&self) -> bool {
        let empty = Value::Obj(Vec::new());
        self.count("tags") > 0
            && !parse_config(&self.text).is_ok_and(|conf| conf.get("tags") == Some(&empty))
    }

    /// KEY in SECTION, or SECTION/KEY, of a file that names KEY: None where
    /// what it is can't be told (KEY is named twice, or somewhere else, or
    /// the syntax isn't LVM's).
    fn setting(&self, section: &str, key: &str) -> Option<Value> {
        if self.count(key) != 1 {
            return None;
        }
        let conf = parse_config(&self.text).ok()?;
        conf.at(&[section, key])
            .or_else(|| conf.get(&format!("{section}/{key}")))
            .cloned()
    }
}

/// A configuration's TEXT without its comments, and with a space for each
/// string.  A string left open ends with its line.
fn bare(text: &str) -> String {
    // autorewritten
    let mut bare = String::new();
    for line in text.lines() {
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '#' => break,
                '"' => {
                    // To its closing quote; a backslash takes the next along.
                    while let Some(c) = chars.next().filter(|c| *c != '"') {
                        if c == '\\' {
                            chars.next();
                        }
                    }
                    bare.push(' ');
                }
                _ => bare.push(c),
            }
        }
        bare.push('\n');
    }
    bare
}

/// The first line of a file that isn't blank or a comment, as lvm2 reads an
/// ID from one.
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split('#').next())
        .map(str::trim)
        .find(|id| !id.is_empty())
        .map(str::to_string)
}

/// lvm2's `LVM_APPLICATION_ID`, for `appmachineid`.
const APP_ID: [u8; 16] = [
    0xf6, 0x44, 0x06, 0x83, 0x2c, 0x21, 0x40, 0xe8, 0xac, 0x54, 0x22, 0xd1, 0x08, 0x9a, 0xae, 0x03,
];

/// lvm2's `NAME_LEN`.
const MAX_ID: usize = 128;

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
