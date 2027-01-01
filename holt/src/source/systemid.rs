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

/// lvm2's `NAME_LEN`.
const MAX_ID: usize = 128;

/// `system_id_from_string`: from its first letter or digit on, the
/// characters an ID may have.  None where that leaves nothing, or a name
/// that begins with "localhost".
fn as_id(s: &str) -> Option<String> {
    let id: String = s
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-+".contains(*c))
        .take(MAX_ID)
        .collect();
    (!id.is_empty() && !id.starts_with("localhost")).then_some(id)
}

/// lvm2's `LVM_APPLICATION_ID`, for `appmachineid`.
const APP_ID: [u8; 16] = 0xf644_0683_2c21_40e8_ac54_22d1_089a_ae03_u128.to_be_bytes();

/// `sd_id128_get_machine_app_specific`: the first half of
/// HMAC-SHA256(machine ID, application ID), marked a version 4 UUID.  None
/// where the ID isn't 32 lower-case hex digits.
fn app_specific(machine_id: &str) -> Option<String> {
    let key = crate::ovlorigin::unhex(machine_id).filter(|id| id.len() == 16)?;
    let mut uuid = crate::load::luks1digest::hmac_sha256(&key, &APP_ID);
    // The version, then the variant.
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    Some(crate::bytes::hex(&uuid[..16]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = "etc/lvm/lvmlocal.conf";
    const MAIN: &str = "etc/lvm/lvm.conf";
    const MACHINE_ID: &str = "0123456789abcdef0123456789abcdef";
    /// The text of a file that is there but can't be read.
    const UNREADABLE: &str = "\0";

    /// What `own_ids` makes of FILES, and the files it looks at, in order.
    fn own_and_looks(files: &[(&str, &str)]) -> (Option<Own>, Vec<String>) {
        // autorewritten
        let looks = std::cell::RefCell::new(Vec::new());
        let own = own_ids(&|path| {
            looks.borrow_mut().push(path.to_string());
            match files.iter().find(|(name, _)| *name == path) {
                Some((_, UNREADABLE)) => None,
                Some((_, text)) => Some(Some((*text).to_string())),
                None => Some(None),
            }
        });
        (own, looks.into_inner())
    }

    /// An `Own` of IDS, blanks between them, and of the hostname HOST.
    fn own(ids: &str, host: Option<&str>) -> Own {
        Own {
            ids: ids.split_whitespace().map(str::to_string).collect(),
            host: host.map(str::to_string),
        }
    }

    #[test]
    fn each_source_looks_at_its_own_file_once() {
        // autorewritten
        let nas = Some("nas.example");
        let machine = &format!("old {MACHINE_ID}");
        for (source, ids, host, look) in [
            ("none", "old", None, None),
            ("uname", "old", nas, Some("etc/hostname")),
            ("UName", "old", nas, Some("etc/hostname")),
            ("lvmlocal", "old Thisbox", None, None),
            ("machineid", machine, None, Some("etc/machine-id")),
            ("machine-id", machine, None, Some("etc/machine-id")),
            (
                "appmachineid",
                "old e04dc1622fd546c992a77a2d2421761f",
                None,
                Some("etc/machine-id"),
            ),
            // The path just as it is set.
            ("file", "old fileid", None, Some("/etc/lvm/id")),
        ] {
            let main = format!(
                "global {{\n\tsystem_id_source = \"{source}\"\n\tsystem_id_file = \"/etc/lvm/id\"\n}}\n"
            );
            let mut files = vec![
                (
                    LOCAL,
                    "local {\n system_id = \" This box!\"\n extra_system_ids = [ \"old\" ]\n}\n",
                ),
                (MAIN, &main),
                ("etc/hostname", "nas.example\n"),
                ("etc/machine-id", MACHINE_ID),
                ("/etc/lvm/id", "file id\n"),
            ];
            let looks: Vec<String> = [LOCAL, MAIN]
                .into_iter()
                .chain(look)
                .map(str::to_string)
                .collect();
            let found = (Some(own(ids, host)), looks.clone());
            assert_eq!(own_and_looks(&files), found, "{source}");

            // That file missing, unreadable, or without an ID.
            let Some(look) = look else { continue };
            for text in [None, Some(UNREADABLE), Some("# x\n"), Some("?!")] {
                files.retain(|(name, _)| *name != look);
                files.extend(text.map(|t| (look, t)));
                let none = (None, looks.clone());
                assert_eq!(own_and_looks(&files), none, "{source}: {text:?}");
            }
        }
    }

    #[test]
    fn an_early_end_looks_no_further() {
        // autorewritten
        let uname = r#"global { system_id_source = "uname" }"#;
        let machineid = r#"global { system_id_source = "machineid" etc = "/e" }"#;
        for (local, main, looks) in [
            (UNREADABLE, uname, 1),
            (uname, UNREADABLE, 2),
            ("tags { a { } }", uname, 2),
            ("local { extra_system_ids = 5 }", uname, 2),
            ("", machineid, 2),
            ("", &machineid.replace("machineid", "appmachineid"), 2),
            ("", r#"global { system_id_source = "file" }"#, 2),
        ] {
            let files = [
                (LOCAL, local),
                (MAIN, main),
                ("etc/hostname", "nas"),
                ("etc/machine-id", MACHINE_ID),
            ];
            let (found, looked) = own_and_looks(&files);
            assert_eq!((found, looked.len()), (None, looks), "{local:?} {main:?}");
        }
        assert_eq!(own_and_looks(&[]).0, Some(Own::default()));
    }

    #[test]
    fn what_the_configurations_set() {
        // autorewritten
        const SOURCE: &str = "global { system_id_source = \"lvmlocal\" }\n";
        for (local, main, ids) in [
            // As shipped: all of it commented out, but for sections.
            (
                "local {\n\t# system_id = \"\"\n}\n",
                "global {\n\t# system_id_source = \"none\"\n}\ntags {\n}\n",
                Some(""),
            ),
            // Either file may set either; lvmlocal.conf goes first, and what
            // it sets isn't looked up in lvm.conf.
            ("local { system_id = a }", SOURCE, Some("a")),
            (SOURCE, "local { system_id = a }", Some("a")),
            (
                "local { system_id = a }",
                &format!("{SOURCE} local {{ system_id = b system_id = c }}"),
                Some("a"),
            ),
            (
                "local { system_id = b system_id = c }",
                &format!("{SOURCE} local {{ system_id = a }}"),
                None,
            ),
            // The two spellings of a key.
            (
                r#"local/system_id = "a""#,
                "global/system_id_source=\"lvmlocal\"\r\n",
                Some("a"),
            ),
            // Not set, no text, no source we know, or in the wrong place.
            ("", SOURCE, None),
            ("local { system_id = 5 }", SOURCE, None),
            (r#"local { system_id = [ "a" ] }"#, SOURCE, None),
            ("system_id = a", SOURCE, None),
            ("global { system_id = a }", SOURCE, None),
            ("", "global { system_id_source = 1 }", None),
            ("", r#"global { system_id_source = "dmi" }"#, None),
            ("", r#"global { system_id_source = "" }"#, None),
            ("", r#"global { system_id_source = " none" }"#, None),
            ("", r#"local { system_id_source = "none" }"#, None),
            // Set twice, or the syntax isn't LVM's.
            ("local { system_id = a }", &SOURCE.repeat(2), None),
            ("", r#"global { system_id_source = "none""#, None),
            // A file that names no key of ours needn't be in LVM's syntax.
            (
                "local {",
                r#"global { system_id_source = "none" }"#,
                Some(""),
            ),
            // extra_system_ids: strings of a list, or one string.
            (
                r#"local { extra_system_ids = [ "b!", 5, a, [ "c" ] ] }"#,
                "",
                Some("b! a"),
            ),
            (r#"local { extra_system_ids = "b" }"#, "", Some("b")),
            ("local { extra_system_ids = [] }", "", Some("")),
            ("local { extra_system_ids = 5 }", "", None),
            // Host tags, in either file.
            ("tags { }", "tags { }", Some("")),
            ("tags { hosttags = 1 }", "", None),
            ("", "tags { hosttags = 1 }", None),
            ("", "tags/hosttags = 1", None),
            ("", "tags { a = 1 } tags { b = 1 }", None),
            ("", "tags = []", None),
            ("", "tags {", None),
            ("", "global { umask = 077 } # tags", Some("")),
        ] {
            let found = own_and_looks(&[(LOCAL, local), (MAIN, main)]).0;
            assert_eq!(found, ids.map(|i| own(i, None)), "{local:?} {main:?}");
        }
    }

    /// `global/etc` moves the machine ID: with `etc` as a word of lvm.conf the
    /// ID isn't known; in a comment, a string or a longer word it's no matter.
    #[test]
    fn a_word_in_a_comment_or_a_string_is_no_key() {
        // autorewritten
        for (line, known) in [
            ("a = 1", true),
            (r#"etc = "/etc""#, false),
            ("a = etc", false),
            ("a = /etc/lvm", false),
            ("a = my-etc", false),
            ("a = my.etc", false),
            ("a = \u{e9}etc", false),
            ("a = my_etc", true),
            ("a = etc2", true),
            ("a = ETC", true),
            ("a = b\netc = 1", false),
            // Comments.
            ("# etc", true),
            ("a = 1 # etc", true),
            ("a = 1 # \"\n etc = 1", false),
            (r#"a = "b #" etc = 1"#, false),
            // Strings, and what stands between them.
            (r#"a = "etc""#, true),
            (r#"a = [ "b", etc, "c" ]"#, false),
            (r#"a = [ "b", "etc" ]"#, true),
            (r#"a = "b"etc = 1"#, false),
            (r#"etc"b" = 1"#, false),
            (r#"a = e"b"tc"#, true),
            // A backslash escapes, in a string only.
            (r#"a = "\" etc""#, true),
            (r#"a = "\\" etc = 1"#, false),
            (r#"a = "\# etc""#, true),
            (r"a = \etc", false),
            // A string over two lines: the second is taken for bare words.
            ("a = \"b\n etc\"", false),
            ("a = \"b\\\n etc\"", false),
        ] {
            let main = format!("global {{\n {line}\n}}\n");
            let local = r#"global { system_id_source = "machineid" }"#;
            let files = [
                (LOCAL, local),
                (MAIN, &main),
                ("etc/machine-id", MACHINE_ID),
            ];
            let found = own_and_looks(&files).0;
            assert_eq!(found, known.then(|| own(MACHINE_ID, None)), "{line:?}");
        }
    }

    #[test]
    fn the_first_line_that_isnt_blank_or_a_comment() {
        // autorewritten
        for (text, id) in [
            ("a", Some("a")),
            ("a\nb\n", Some("a")),
            ("\n \t\r\n# c\n  # d\n  a b # e # f\r\ng\n", Some("ab")),
            ("a#b", Some("a")),
            ("", None),
            ("\n#a\n", None),
            // Only that line, whether or not it gives an ID.
            ("!\na", None),
        ] {
            let main = r#"global { system_id_source = "file" system_id_file = "f" }"#;
            let found = own_and_looks(&[(MAIN, main), ("f", text)]).0;
            assert_eq!(found, id.map(|id| own(id, None)), "{text:?}");
        }
        // A machine ID is 32 characters without the blanks around it.
        for (text, known) in [
            (format!(" {MACHINE_ID} \n"), true),
            (format!("{MACHINE_ID}0"), false),
            (MACHINE_ID[1..].to_string(), false),
            ("uninitialized\n".into(), false),
        ] {
            let main = r#"global { system_id_source = "machineid" }"#;
            let found = own_and_looks(&[(MAIN, main), ("etc/machine-id", &text)]).0;
            assert_eq!(found, known.then(|| own(MACHINE_ID, None)), "{text:?}");
        }
        // One that can't be hashed isn't taken as it is instead.
        let main = r#"global { system_id_source = "appmachineid" }"#;
        let upper = MACHINE_ID.to_uppercase();
        let found = own_and_looks(&[(MAIN, main), ("etc/machine-id", &upper)]).0;
        assert_eq!(found, None);
    }

    #[test]
    fn a_hostname_is_own_short_or_in_full() {
        // autorewritten
        for (name, id, is) in [
            ("nas", "nas", true),
            ("nas.a.org", "nas.a.org", true),
            ("nas.a.org", "nas", true),
            ("nas-1.a.org", "nas-1", true),
            ("nas", "nas.a.org", true),
            ("nas", "nas2", false),
            ("nas", "nas2.a.org", false),
            ("nas.a.org", "na", false),
            ("nas.a.org", "a", false),
            ("nas.a.org", "nas.b.org", false),
            ("nas.a.org", "nas.a", false),
            ("nas.a", "nas.a.org", false),
            ("nas", "NAS", false),
            ("nas", "", false),
        ] {
            assert_eq!(own("", Some(name)).has(id), is, "{name} {id}");
        }
        // Any other ID is itself only.
        let others = own("old nas.a box", None);
        for (id, is) in [
            ("old", true),
            ("OLD", false),
            ("nas.a", true),
            ("box", true),
            ("nas", false),
            ("box.a", false),
        ] {
            assert_eq!(others.has(id), is, "{id}");
        }
    }

    #[test]
    fn the_characters_of_an_id() {
        // autorewritten
        let (long, longest) = ("x!".repeat(129), "x".repeat(128));
        for (s, id) in [
            ("aZ09._-+", Some("aZ09._-+")),
            ("._-+ 7a", Some("7a")),
            ("a b/c:\u{e9}\u{663}_\"d\n", Some("abc_d")),
            ("\u{e9}-a", Some("a")),
            (&long, Some(&longest)),
            ("", None),
            ("._-+!", None),
            ("localhost", None),
            ("localhosts", None),
            ("-local host.localdomain", None),
            ("localhos", Some("localhos")),
            ("my.localhost", Some("my.localhost")),
            ("Localhost", Some("Localhost")),
        ] {
            assert_eq!(as_id(s).as_deref(), id, "{s:?}");
        }
    }

    /// The first ID is systemd-id128's.  The second is from Python's `hmac`: of
    /// that hash, every bit that marks a UUID has to be changed.
    #[test]
    fn the_application_specific_machine_id() {
        // autorewritten
        for (id, app) in [
            (MACHINE_ID, Some("e04dc1622fd546c992a77a2d2421761f")),
            (
                "00000000000000000000000000000002",
                Some("6d7eeb4851df4895afc2fb5a189c23bd"),
            ),
            ("", None),
            (&MACHINE_ID[2..], None),
            (&"0".repeat(34), None),
            (&MACHINE_ID.to_uppercase(), None),
            (&"g".repeat(32), None),
        ] {
            assert_eq!(app_specific(id).as_deref(), app, "{id}");
        }
    }
}
