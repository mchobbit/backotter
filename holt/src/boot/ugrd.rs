//! ugrd's configuration, /etc/ugrd/config.toml (docs/design/gentoo-finish.md
//! GF7): as much of it as load needs, the LUKS containers ugrd's initramfs
//! opens (`[cryptsetup.NAME]` tables) and the key files it carries.  Part of
//! `crate::boot`; `boot.initramfs.ugrd` in Gentoo's dumps.
//!
//! Each container is written in crypttab's shape (`name`, `device`,
//! `key_file`, `options`), so load finds it where it finds crypttab's
//! (`Layout::crypttab_entry`): made with a temporary key, then the
//! restored key file's keyslot.  A key file ugrd doesn't put in the image
//! (`include_key` not true), one of a `key_type` (gpg, a command's; the
//! container's own or the top-level `cryptsetup_key_type`) or a detached
//! header (`header_file`) isn't a file whose bytes make a
//! keyslot: its `key_file` gets a `:ugrd-...` suffix, which no restorable
//! path has, and load asks for --key-file as for crypttab's `path:device`.

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// ugrd's own configuration file, which its installkernel hook and a bare
/// `ugrd` read.
pub(crate) const UGRD_CONFIG: &str = "/etc/ugrd/config.toml";

/// A TOML value as this reader keeps it: a string's contents, or a bare
/// value (true, false, a number) as written.  None for what it doesn't
/// read (arrays, inline tables, multi-line strings).
fn toml_value(v: &str) -> Option<String> {
    let v = v.trim();
    let q = v.chars().next()?;
    if q == '"' || q == '\'' {
        if v.starts_with("\"\"\"") || v.starts_with("'''") {
            return None;
        }
        let mut out = String::new();
        let mut chars = v[1..].chars();
        loop {
            match chars.next()? {
                c if c == q => break,
                '\\' if q == '"' => match chars.next()? {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    't' => out.push('\t'),
                    'n' => out.push('\n'),
                    _ => return None,
                },
                c => out.push(c),
            }
        }
        let rest = chars.as_str().trim();
        return (rest.is_empty() || rest.starts_with('#')).then_some(out);
    }
    let bare = v.split('#').next().unwrap_or("").trim();
    (!bare.is_empty() && !bare.starts_with(['[', '{']) && !bare.contains(char::is_whitespace))
        .then(|| bare.to_string())
}

/// A dotted TOML key's parts, quotes taken off (`cryptsetup."my root"`).
fn key_parts(k: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for p in k.split('.') {
        let p = p.trim();
        let p = p
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .or_else(|| p.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
            .unwrap_or(p);
        if p.is_empty() {
            return None;
        }
        out.push(p.to_string());
    }
    Some(out)
}

/// What `parse_cryptsetup` reads: the containers' settings by name, the
/// lines it couldn't read, and the top-level `cryptsetup_key_type`.
pub(crate) type Cryptsetup = (Vec<(String, Vec<(String, String)>)>, Vec<String>, Option<String>);

/// config.toml's `cryptsetup.NAME.KEY = VALUE` settings, by NAME in the
/// order first seen, the lines under `cryptsetup` this reader couldn't
/// read (said, not guessed at), and the top-level `cryptsetup_key_type`
/// (the `key_type` of a container that sets none: ugrd's cryptsetup.py,
/// `config.get("key_type", self.get("cryptsetup_key_type"))`).  Other
/// settings are ugrd's business: the restored file is the one ugrd reads.
pub(crate) fn parse_cryptsetup(text: &str) -> Cryptsetup {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut unread = Vec::new();
    let mut default_key_type = None;
    let mut table: Vec<String> = Vec::new();
    // A multi-line array's lines until its `]`: none of them is a key.
    let mut in_array = false;
    for line in text.lines() {
        let l = line.trim();
        if in_array {
            if l.starts_with(']') || l.split('#').next().unwrap_or("").trim_end().ends_with(']') {
                in_array = false;
            }
            continue;
        }
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(h) = l.strip_prefix('[') {
            let h = h.split('#').next().unwrap_or("").trim();
            table = h
                .strip_suffix(']')
                .filter(|h| !h.starts_with('['))
                .and_then(key_parts)
                .unwrap_or_default();
            if table.is_empty() {
                // An array of tables, or a header this reader can't split.
                table = vec![String::new()];
                if l.contains("cryptsetup") {
                    unread.push(l.to_string());
                }
            }
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            if table.first().map(String::as_str) == Some("cryptsetup") {
                unread.push(l.to_string());
            }
            continue;
        };
        let vt = v.trim();
        if vt.starts_with('[') && !vt.split('#').next().unwrap_or("").trim_end().ends_with(']') {
            in_array = true;
        }
        let Some(kp) = key_parts(k) else {
            continue;
        };
        let full: Vec<String> = table.iter().cloned().chain(kp).collect();
        if full == ["cryptsetup_key_type"] {
            default_key_type = toml_value(v);
            if default_key_type.is_none() {
                unread.push(l.to_string());
            }
            continue;
        }
        if full.first().map(String::as_str) != Some("cryptsetup") {
            continue;
        }
        match (full.len(), toml_value(v)) {
            (3, Some(val)) => {
                let i = match out.iter().position(|(n, _)| *n == full[1]) {
                    Some(i) => i,
                    None => {
                        out.push((full[1].clone(), Vec::new()));
                        out.len() - 1
                    }
                };
                out[i].1.push((full[2].clone(), val));
            }
            _ => unread.push(l.to_string()),
        }
    }
    (out, unread, default_key_type)
}

/// `boot.initramfs.ugrd`: the configuration's path, its containers in
/// crypttab's shape (plus `uuid`, `partuuid`, `path`, `include_key`,
/// `key_type`, `header_file` and `key_present`: the key file was there
/// when the dump was made), and `unread_lines`.  None without the file.
pub(super) fn json(sys: &Sys) -> Option<Value> {
    let text = sys.read(UGRD_CONFIG)?;
    let (tables, unread, default_key_type) = parse_cryptsetup(&text);
    let containers: Vec<Value> = tables
        .iter()
        .map(|(name, kv)| {
            let get = |k: &str| kv.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            let device = get("uuid")
                .map(|u| format!("UUID={u}"))
                .or_else(|| get("partuuid").map(|u| format!("PARTUUID={u}")))
                .or_else(|| get("path"));
            let include = get("include_key").as_deref() == Some("true");
            // Its own key_type, else the default; an empty one is none
            // (ugrd tests it for truth).
            let key_type = get("key_type")
                .or_else(|| default_key_type.clone())
                .filter(|t| !t.is_empty());
            let header = get("header_file");
            let key = get("key_file");
            let crypttab_key = key.as_ref().map(|k| {
                if header.is_some() {
                    format!("{k}:ugrd-detached-header")
                } else if key_type.is_some() {
                    format!("{k}:ugrd-key-type")
                } else if !include {
                    format!("{k}:ugrd-not-in-image")
                } else {
                    k.clone()
                }
            });
            let present = key
                .as_ref()
                .filter(|k| k.starts_with('/') && !k.starts_with("/dev/"))
                .map(|k| sys.is_file(k));
            Obj::new()
                .set("name", name.as_str())
                .set("device", device)
                .set("key_file", crypttab_key)
                .set("options", Vec::<String>::new())
                .set("uuid", get("uuid"))
                .set("partuuid", get("partuuid"))
                .set("path", get("path"))
                .set("include_key", include)
                .set("key_type", key_type)
                .set("header_file", header)
                .set("key_present", present)
                .build()
        })
        .collect();
    Some(
        Obj::new()
            .set("conf", UGRD_CONFIG)
            .set("cryptsetup", containers)
            .set("unread_lines", unread)
            .build(),
    )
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
