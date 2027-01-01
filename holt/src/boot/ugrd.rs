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
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// What `parse_cryptsetup` makes of TEXT: each container as
    /// "NAME: KEY=VALUE KEY=VALUE", the lines it couldn't read, and the
    /// top-level key type.
    fn containers(text: &str) -> (Vec<String>, Vec<String>, Option<String>) {
        // autorewritten
        let (containers, unread, default_key_type) = parse_cryptsetup(text);
        let line = |(name, settings): (String, Vec<(String, String)>)| {
            let settings: Vec<String> = settings.iter().map(|(k, v)| format!("{k}={v}")).collect();
            format!("{name}: {}", settings.join(" "))
        };
        (
            containers.into_iter().map(line).collect(),
            unread,
            default_key_type,
        )
    }

    /// A whole configuration, comments, other settings and all.
    #[test]
    fn containers_of_a_config() {
        // autorewritten
        let (found, unread, default_key_type) = containers(
            r#"
modules = [
  "ugrd.crypto.cryptsetup",
  "ugrd.fs.btrfs", # btrfs
]
hostonly = true
cryptsetup_key_type = "gpg"  # all of them
cryptsetup.swap.path = "/dev/vda9"

[cryptsetup.root]
uuid = "1111-2222"  # the root
key_file = '/etc/keys/root.key'
include_key = true
[mounts.root]
uuid = "3333"
[cryptsetup."data vol"]
partuuid = "4444"
key_file = "/k\\x"
retries = 3
cryptsetup.swap.path = "/dev/vda8"
[cryptsetup]
swap.uuid = "6666"
home = { uuid = "5555" }
"#,
        );
        assert_eq!(
            found,
            [
                "swap: path=/dev/vda9 uuid=6666",
                "root: uuid=1111-2222 key_file=/etc/keys/root.key include_key=true",
                r"data vol: partuuid=4444 key_file=/k\x retries=3",
            ]
        );
        // A dotted key inside a table is that table's (cryptsetup."data
        // vol".cryptsetup.swap.path): not a setting of a container.
        assert_eq!(
            unread,
            [
                r#"cryptsetup.swap.path = "/dev/vda8""#,
                r#"home = { uuid = "5555" }"#
            ]
        );
        assert_eq!(default_key_type.as_deref(), Some("gpg"));
    }

    /// Each value as it is kept; the line is said where it can't be read.
    #[test]
    fn values() {
        // autorewritten
        for (value, kept) in [
            (r#""a b""#, Some("a b")),
            (r#""""#, Some("")),
            (r##""a#b"# c # d"##, Some("a#b")),
            ("'/dev/disk/by-id/a=b'", Some("/dev/disk/by-id/a=b")),
            (r#""it's \"q\" \\ \t\n""#, Some("it's \"q\" \\ \t\n")),
            (r#"'a\n"b"'  "#, Some(r#"a\n"b""#)),
            ("true", Some("true")),
            ("0x1f# c # d", Some("0x1f")),
            (r#""\u0041""#, None),
            (r#""a"#, None),
            (r#""a\"#, None),
            (r#""a" b"#, None),
            (r#""""a""""#, None),
            ("'''a'''", None),
            ("", None),
            ("# c", None),
            ("a b", None),
            ("a\u{a0}b", None),
            ("[1, 2]", None),
            ("{ a = 1 }", None),
        ] {
            let line = format!("key_file = {value}");
            let found = containers(&format!("[cryptsetup.c]\n{line}\n"));
            let expected = match kept {
                Some(kept) => (vec![format!("c: key_file={kept}")], vec![], None),
                None => (vec![], vec![line.trim().to_string()], None),
            };
            assert_eq!(found, expected, "{value}");
        }
    }

    /// Which table's a line is, and which lines under `cryptsetup` are said.
    #[test]
    fn tables_and_keys() {
        // autorewritten
        for (text, found, unread) in [
            // Quotes and spaces around a name's parts.
            (
                "[ 'cryptsetup' . \"a\" ] # c\n b = 1",
                &["a: b=1"][..],
                &[][..],
            ),
            ("cryptsetup.a.\"b c\" = 1", &["a: b c=1"], &[]),
            // A `[` further in starts no header or array.
            (
                "[cryptsetup.\"a[b\"]\nc = 'd[e'\nf = 1",
                &["a[b: c=d[e f=1"],
                &[],
            ),
            // A comment.
            ("[cryptsetup.a]\n# b = 1\n#", &[], &[]),
            // Lines that end in CR LF.
            (
                "[cryptsetup.a]\r\nb = 1\r\nword\r\n",
                &["a: b=1"],
                &["word"],
            ),
            // Twice the same: both kept, in their order.
            ("[cryptsetup.a]\nb = 1\nb = 2", &["a: b=1 b=2"], &[]),
            // Not three parts; a dot in quotes makes one more.
            ("cryptsetup = 1", &[], &["cryptsetup = 1"]),
            ("cryptsetup.a = 1", &[], &["cryptsetup.a = 1"]),
            ("[cryptsetup.a.b]\nc = 1", &[], &["c = 1"]),
            ("[cryptsetup.\"a.b\"]\nc = 1", &[], &["c = 1"]),
            // No setting at all.
            ("[cryptsetup.a]\nword", &[], &["word"]),
            ("word\n[mounts]\nword", &[], &[]),
            // The lines said, of every kind, are in the text's order.
            (
                "cryptsetup = 1\ncryptsetup_key_type = {}\n[cryptsetup.a]\nword\n[[cryptsetup]]\n[cryptsetup]\nb = {}",
                &[],
                &[
                    "cryptsetup = 1",
                    "cryptsetup_key_type = {}",
                    "word",
                    "[[cryptsetup]]",
                    "b = {}",
                ],
            ),
            // An empty part in a key: passed over.
            ("[cryptsetup.a]\n\"\" = 1\nb. = 2", &[], &[]),
            // A header that can't be split, or an array of tables: said if it
            // names cryptsetup, and nothing under it is a container's.
            (
                "[[cryptsetup.a]]\nb = 1\nword\ncryptsetup.a.b = 1\ncryptsetup_key_type = 1",
                &[],
                &["[[cryptsetup.a]]"],
            ),
            ("[ [cryptsetup.a]]", &[], &["[ [cryptsetup.a]]"]),
            ("[cryptsetup.a", &[], &["[cryptsetup.a"]),
            ("[cryptsetup..a]", &[], &["[cryptsetup..a]"]),
            ("[] # cryptsetup", &[], &["[] # cryptsetup"]),
            ("[[a]]\n[b\n[]", &[], &[]),
        ] {
            let (now, now_unread, default_key_type) = containers(text);
            assert_eq!(
                (&now[..], &now_unread[..]),
                (&strings(found)[..], &strings(unread)[..]),
                "{text}"
            );
            assert_eq!(default_key_type, None, "{text}");
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    /// The lines of an array up to its `]` are no settings, whatever they say.
    #[test]
    fn arrays_over_several_lines() {
        // autorewritten
        for (array, last) in [
            ("x = [", "]"),
            ("x = [ # ]", "] # c"),
            ("x = [", "] x"),
            ("x = [1,", "2] # c"),
            (". = [", "]"),
            ("[[b]]\nx = [", "]"),
            // A `#` in a string counts as a comment's, so this one goes on.
            (r#"x = ["a#b"]"#, "]"),
        ] {
            let text = format!(
                "{array}\ncryptsetup.a.b = 1\n# ]\n[cryptsetup.c]x\n{last}\n[cryptsetup.d]\nb = 1\n"
            );
            assert_eq!(
                containers(&text),
                (strings(&["d: b=1"]), vec![], None),
                "{array}"
            );
        }
        // On one line, it ends there.
        let (found, unread, _) = containers("x = [1] # c\ncryptsetup.a.b = 1");
        assert_eq!((found, unread), (strings(&["a: b=1"]), vec![]));
        // One of a container is said by its first line; one without an end
        // takes the rest.
        let (found, unread, _) = containers("[cryptsetup.a]\nb = [\n1,\n]\nc = [\nd = 1\n");
        assert_eq!((found, unread), (vec![], strings(&["b = [", "c = ["])));
    }

    /// Only the top level's `cryptsetup_key_type` is the default, the last.
    #[test]
    fn default_key_types() {
        // autorewritten
        for (text, default_key_type, unread) in [
            ("cryptsetup_key_type = 'gpg'", Some("gpg"), &[][..]),
            ("cryptsetup_key_type = ''", Some(""), &[]),
            (
                "cryptsetup_key_type = 'a'\ncryptsetup_key_type = 'b'",
                Some("b"),
                &[],
            ),
            (
                "cryptsetup_key_type = 'a'\ncryptsetup_key_type = {}",
                None,
                &["cryptsetup_key_type = {}"],
            ),
            ("[mounts]\ncryptsetup_key_type = 'gpg'", None, &[]),
            (
                "[cryptsetup]\ncryptsetup_key_type = 'gpg'",
                None,
                &["cryptsetup_key_type = 'gpg'"],
            ),
        ] {
            let expected = (
                vec![],
                strings(unread),
                default_key_type.map(str::to_string),
            );
            assert_eq!(containers(text), expected, "{text}");
        }
    }

    /// `json` for CONFIG, in a system that has the key file /etc/k.
    fn dumped(config: &str) -> Value {
        let t = Tree::new("ugrd-config");
        t.file(UGRD_CONFIG, config).file("/etc/k", "k");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        json(&sys).unwrap()
    }

    #[test]
    fn the_dump_of_a_config() {
        // autorewritten
        let v = dumped(
            "word\n[cryptsetup.root]\nuuid = '1-2'\npartuuid = '3-4'\npath = '/dev/sda2'\nkey_file = '/etc/k'\ninclude_key = true\n\
             [cryptsetup.b]\nkey_type = 'gpg'\nheader_file = '/h'\nword\n",
        );
        let expected = concat!(
            r#"{"conf":"/etc/ugrd/config.toml","cryptsetup":["#,
            r#"{"name":"root","device":"UUID=1-2","key_file":"/etc/k","options":[],"uuid":"1-2","partuuid":"3-4","path":"/dev/sda2","include_key":true,"key_type":null,"header_file":null,"key_present":true},"#,
            r#"{"name":"b","device":null,"key_file":null,"options":[],"uuid":null,"partuuid":null,"path":null,"include_key":false,"key_type":"gpg","header_file":"/h","key_present":null}"#,
            r#"],"unread_lines":["word"]}"#,
        );
        assert_eq!(v.compact(), expected);
        let empty = r#"{"conf":"/etc/ugrd/config.toml","cryptsetup":[],"unread_lines":[]}"#;
        assert_eq!(dumped("").compact(), empty);
    }

    #[test]
    fn no_config_no_json() {
        let t = Tree::new("ugrd-none");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(json(&sys), None);
    }

    /// FIELD of the one container that SETTINGS make.
    fn field(settings: &str, field: &str) -> Value {
        let v = dumped(&format!("[cryptsetup.c]\n{settings}\n"));
        v.at(&["cryptsetup", "0", field]).unwrap().clone()
    }

    #[test]
    fn the_device() {
        // autorewritten
        for (settings, device) in [
            (
                "path = '/dev/sda2'\npartuuid = '3'\nuuid = '1'",
                Some("UUID=1"),
            ),
            ("path = '/dev/sda2'\npartuuid = '3'", Some("PARTUUID=3")),
            ("path = '/dev/sda2'", Some("/dev/sda2")),
            // The last one counts.
            ("uuid = '1'\nuuid = '2'", Some("UUID=2")),
            ("retries = 3", None),
        ] {
            assert_eq!(field(settings, "device"), device.into(), "{settings}");
        }
    }

    /// The suffix that says why a key file makes no keyslot: the header's
    /// first, then the key type's, then the image's.
    #[test]
    fn the_key_file() {
        // autorewritten
        for (settings, key_file) in [
            ("include_key = true", "/etc/k"),
            ("include_key = 'true'", "/etc/k"),
            ("include_key = true\nkey_type = ''", "/etc/k"),
            ("include_key = 1", "/etc/k:ugrd-not-in-image"),
            ("retries = 3", "/etc/k:ugrd-not-in-image"),
            ("key_type = 'gpg'", "/etc/k:ugrd-key-type"),
            (
                "include_key = true\nkey_type = 'gpg'",
                "/etc/k:ugrd-key-type",
            ),
            (
                "key_type = 'gpg'\nheader_file = '/h'",
                "/etc/k:ugrd-detached-header",
            ),
            (
                "include_key = true\nheader_file = ''",
                "/etc/k:ugrd-detached-header",
            ),
        ] {
            let settings = format!("key_file = '/etc/k'\n{settings}");
            assert_eq!(field(&settings, "key_file"), key_file.into(), "{settings}");
        }
    }

    /// The container's own key type, else the default; an empty one is none,
    /// also instead of the default.
    #[test]
    fn the_key_type() {
        // autorewritten
        for (default, own, key_type) in [
            ("gpg", "", Some("gpg")),
            ("gpg", "key_type = 'x'", Some("x")),
            ("gpg", "key_type = ''", None),
            ("", "", None),
        ] {
            let v = dumped(&format!(
                "cryptsetup_key_type = '{default}'\n[cryptsetup.c]\nretries = 3\n{own}\n"
            ));
            let found = v.at(&["cryptsetup", "0", "key_type"]);
            assert_eq!(found, Some(&key_type.into()), "{default} {own}");
        }
    }

    /// Whether the key file is there: asked only of an absolute path, not
    /// one under /dev.
    #[test]
    fn the_key_file_there_or_not() {
        // autorewritten
        for (key_file, present) in [
            ("/etc/k", Some(true)),
            ("/etc/none", Some(false)),
            ("/etc", Some(false)),
            ("/etc/dev/k", Some(false)),
            ("/dev/sdb1", None),
            ("etc/k", None),
            ("", None),
        ] {
            let settings = format!("key_file = '{key_file}'");
            let found = field(&settings, "key_present");
            assert_eq!(found, present.into(), "{key_file}");
        }
    }
}
