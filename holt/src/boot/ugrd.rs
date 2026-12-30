//! ugrd's configuration, /etc/ugrd/config.toml (docs/design/gentoo-finish.md
//! GF7): as much of it as load needs, the LUKS containers ugrd's initramfs
//! opens (`[cryptsetup.NAME]` tables) and the key files it carries.  Part of
//! `crate::boot`; `boot.initramfs.ugrd` in Gentoo's dumps.
//!
//! Each container is written in crypttab's shape (`name`, `device`,
//! `key_file`, `options`), so load finds it where it finds crypttab's
//! (`Layout::crypttab_entry`): made with a temporary key, then the
//! restored key file's keyslot.  Some key files' bytes make no keyslot of
//! the container: one that ugrd doesn't put in the image (`include_key` not
//! true), one of a `key_type` (gpg, a command's; the container's own or the
//! top-level `cryptsetup_key_type`), and that of a container with a detached
//! header (`header_file`).  Such a `key_file` gets a `:ugrd-...` suffix,
//! which no restorable path has, and load asks for --key-file as for
//! crypttab's `path:device`.

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// ugrd's own configuration file, which its installkernel hook and a bare
/// `ugrd` read.
pub(crate) const UGRD_CONFIG: &str = "/etc/ugrd/config.toml";

/// TEXT up to its first `#`, trimmed.  A `#` in quotes counts too, so the
/// one-line array `["a#b"]` is taken for one that goes on in the next lines.
fn before_comment(text: &str) -> &str {
    let before = text.split_once('#').map_or(text, |(before, _)| before);
    before.trim()
}

/// A TOML value as this reader keeps it: a string's contents, or a bare
/// value (true, false, a number) as written.  None for what it doesn't
/// read (arrays, inline tables, multi-line strings, other escapes than `\"`,
/// `\\`, `\t` and `\n`).
fn toml_value(text: &str) -> Option<String> {
    // autorewritten
    let text = text.trim();
    match text.chars().next()? {
        quote @ ('"' | '\'') => toml_string(&text[1..], quote),
        '[' | '{' => None,
        _ => {
            let bare = before_comment(text);
            let one_word = !bare.is_empty() && !bare.contains(char::is_whitespace);
            one_word.then(|| bare.to_string())
        }
    }
}

/// The contents of the string whose opening QUOTE stands before TEXT.  Only
/// a comment may follow the closing one: that rules out a multi-line string
/// (`"""`) too, an empty one with more after it.
fn toml_string(text: &str, quote: char) -> Option<String> {
    // autorewritten
    let mut contents = String::new();
    let mut chars = text.chars();
    loop {
        let c = match chars.next()? {
            c if c == quote => break,
            // (A '...' string has no escapes.)
            '\\' if quote == '"' => match chars.next()? {
                c @ ('"' | '\\') => c,
                't' => '\t',
                'n' => '\n',
                _ => return None,
            },
            c => c,
        };
        contents.push(c);
    }
    let after = before_comment(chars.as_str());
    after.is_empty().then_some(contents)
}

/// A dotted TOML key's parts, quotes taken off (`cryptsetup."my root"`).
/// None when one is empty.  A dot in quotes parts it too: a container with
/// one in its name has a part too many, so its settings are unread.
fn key_parts(key: &str) -> Option<Vec<&str>> {
    let parts = key.split('.').map(str::trim).map(|part| {
        let within = |quote: char| part.strip_prefix(quote)?.strip_suffix(quote);
        let name = within('"').or_else(|| within('\'')).unwrap_or(part);
        (!name.is_empty()).then_some(name)
    });
    parts.collect()
}

/// What `parse_cryptsetup` reads: the containers' settings by name, the
/// lines it couldn't read, and the top-level `cryptsetup_key_type`.
pub(crate) type Cryptsetup = (
    Vec<(String, Vec<(String, String)>)>,
    Vec<String>,
    Option<String>,
);

/// config.toml's `cryptsetup.NAME.KEY = VALUE` settings, by NAME in the
/// order first seen, the lines under `cryptsetup` this reader couldn't
/// read (said, not guessed at), and the top-level `cryptsetup_key_type`
/// (the `key_type` of a container that sets none: ugrd's cryptsetup.py,
/// `config.get("key_type", self.get("cryptsetup_key_type"))`).  Other
/// settings are ugrd's business: the restored file is the one ugrd reads.
pub(crate) fn parse_cryptsetup(text: &str) -> Cryptsetup {
    // autorewritten
    let mut containers: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut unread = Vec::new();
    let mut default_key_type = None;
    // The table the line is in, as its name's parts: [] at the top level,
    // None under an array of tables ([[NAME]]) or a header this reader can't
    // split.  Nothing there is taken for a container's.
    let mut table = Some(Vec::new());
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            table = before_comment(header)
                .strip_suffix(']')
                .filter(|name| !name.starts_with('['))
                .and_then(key_parts);
            if table.is_none() && line.contains("cryptsetup") {
                unread.push(line.to_string());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            if matches!(table.as_deref(), Some(["cryptsetup", ..])) {
                unread.push(line.to_string());
            }
            continue;
        };
        // An array over several lines: `find` moves past them, to the first
        // that starts or ends with `]`, so none is taken for a setting.
        let start = before_comment(value);
        if start.starts_with('[') && !start.ends_with(']') {
            lines.find(|l| l.starts_with(']') || before_comment(l).ends_with(']'));
        }
        let (Some(table), Some(key)) = (&table, key_parts(key)) else {
            continue;
        };
        let path = [&table[..], &key[..]].concat();
        match (&path[..], toml_value(value)) {
            (&["cryptsetup", name, setting], Some(value)) => {
                let setting = (setting.to_string(), value);
                match containers.iter_mut().find(|(n, _)| n == name) {
                    Some((_, settings)) => settings.push(setting),
                    None => containers.push((name.to_string(), vec![setting])),
                }
            }
            (["cryptsetup", ..], _) => unread.push(line.to_string()),
            (["cryptsetup_key_type"], value) => {
                if value.is_none() {
                    unread.push(line.to_string());
                }
                default_key_type = value;
            }
            _ => {}
        }
    }
    (containers, unread, default_key_type)
}

/// `boot.initramfs.ugrd`: the configuration's path, its containers
/// (`container`), and `unread_lines`.  None without the file.
pub(super) fn json(sys: &Sys) -> Option<Value> {
    // autorewritten
    let text = sys.read(UGRD_CONFIG)?;
    let (containers, unread, default_key_type) = parse_cryptsetup(&text);
    let containers: Vec<Value> = containers
        .iter()
        .map(|(name, settings)| container(sys, name, settings, default_key_type.as_deref()))
        .collect();
    let ugrd = Obj::new()
        .set("conf", UGRD_CONFIG)
        .set("cryptsetup", containers)
        .set("unread_lines", unread);
    Some(ugrd.build())
}

/// The container NAME in crypttab's shape, plus `uuid`, `partuuid`, `path`,
/// `include_key`, `key_type`, `header_file` and `key_present`: whether the
/// key file was there when the dump was made (null without a `key_file`, and
/// for one that isn't an absolute path or is under /dev).
fn container(
    sys: &Sys,
    name: &str,
    settings: &[(String, String)],
    default_key_type: Option<&str>,
) -> Value {
    // autorewritten
    // The last one, if a setting is there twice.
    let get = |key: &str| {
        let found = settings.iter().rev().find(|(k, _)| k == key);
        found.map(|(_, value)| value.as_str())
    };
    let (uuid, partuuid, path) = (get("uuid"), get("partuuid"), get("path"));
    let device = uuid
        .map(|u| format!("UUID={u}"))
        .or_else(|| partuuid.map(|u| format!("PARTUUID={u}")))
        .or_else(|| path.map(str::to_string));
    let key_file = get("key_file");
    let include_key = get("include_key") == Some("true");
    // Its own key_type, else the default; an empty one is none (ugrd tests
    // it for truth).
    let key_type = get("key_type")
        .or(default_key_type)
        .filter(|t| !t.is_empty());
    let header_file = get("header_file");
    // Why the key file's bytes make no keyslot, as the module's doc has it;
    // empty where they make one.
    let suffix = if header_file.is_some() {
        ":ugrd-detached-header"
    } else if key_type.is_some() {
        ":ugrd-key-type"
    } else if !include_key {
        ":ugrd-not-in-image"
    } else {
        ""
    };
    let key_present = key_file
        .filter(|k| k.starts_with('/') && !k.starts_with("/dev/"))
        .map(|k| sys.is_file(k));
    Obj::new()
        .set("name", name)
        .set("device", device)
        .set("key_file", key_file.map(|k| format!("{k}{suffix}")))
        .set("options", Vec::<String>::new())
        .set("uuid", uuid)
        .set("partuuid", partuuid)
        .set("path", path)
        .set("include_key", include_key)
        .set("key_type", key_type)
        .set("header_file", header_file)
        .set("key_present", key_present)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cryptsetup_tables_read() {
        let (t, unread, kt) = parse_cryptsetup(
            "modules = [\n  \"ugrd.crypto.cryptsetup\",\n  \"ugrd.fs.btrfs\", # btrfs\n]\n\
             hostonly = true\ncryptsetup_key_type = \"gpg\"  # all of them\ncryptsetup.swap.path = \"/dev/vda9\"\n\n\
             [cryptsetup.root]\nuuid = \"1111-2222\"  # the root\nkey_file = '/etc/keys/root.key'\ninclude_key = true\n\
             [mounts.root]\nuuid = \"3333\"\n\
             [cryptsetup.\"data vol\"]\npartuuid = \"4444\"\nkey_file = \"/k\\\\x\"\nretries = 3\n\
             cryptsetup.swap.path = \"/dev/vda8\"\n\
             [cryptsetup]\nhome = { uuid = \"5555\" }\n",
        );
        assert_eq!(
            t,
            vec![
                ("swap".to_string(), vec![("path".to_string(), "/dev/vda9".to_string())]),
                (
                    "root".to_string(),
                    vec![
                        ("uuid".to_string(), "1111-2222".to_string()),
                        ("key_file".into(), "/etc/keys/root.key".into()),
                        ("include_key".into(), "true".into())
                    ]
                ),
                (
                    "data vol".to_string(),
                    vec![
                        ("partuuid".to_string(), "4444".to_string()),
                        ("key_file".into(), "/k\\x".into()),
                        ("retries".into(), "3".into())
                    ]
                ),
            ]
        );
        // A dotted key inside a table is that table's (cryptsetup."data
        // vol".cryptsetup.swap.path): not a setting of a container.
        assert_eq!(
            unread,
            vec!["cryptsetup.swap.path = \"/dev/vda8\"", "home = { uuid = \"5555\" }"]
        );
        assert_eq!(kt.as_deref(), Some("gpg"));
        // Only the top level's: a table's own key of that name isn't it.
        let (_, _, kt) = parse_cryptsetup("[mounts]\ncryptsetup_key_type = \"gpg\"\n");
        assert_eq!(kt, None);
    }
}
