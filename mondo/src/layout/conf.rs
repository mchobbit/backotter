//! Configuration files: mke2fs.conf, shell-like ones, the kernel command
//! line, `BOOTX64.CSV`, Mondo's own.

use super::NotUnderstood;
use super::tables::{bad, plain, rows};
use std::collections::BTreeMap;

/// `mke2fs.conf`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mke2fs {
    pub defaults: BTreeMap<String, String>,
    /// `[fs_types]`: `ext4`, `small` and so on.
    pub types: BTreeMap<String, BTreeMap<String, String>>,
}

/// What `mondorestore.cfg` says of the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// `boot-type`: `BIOS` or `UEFI`.
    pub boot_type: Option<String>,
    /// `bootloader.device`, `.name` and `.ver`.
    pub loader_device: Option<String>,
    pub loader_name: Option<String>,
    pub loader_version: Option<String>,
    /// Made with `-z`, which makes each kind where the source had the program
    /// for it.
    pub xattrs: bool,
    pub acls: bool,
    /// The sets are star's.
    pub star: bool,
}

/// # Errors
///
/// As every parser: a line that isn't understood.
pub fn mondo(text: &[u8]) -> Result<Config, NotUnderstood> {
    // autoreviewed: original kept
    const WHAT: &str = "mondorestore.cfg";
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for row in rows(WHAT, text) {
        let (n, line) = row?;
        // A key without a value is one Mondo found nothing for.
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let value = value.trim_ascii();
        if seen.insert(key, value).is_some_and(|old| old != value) {
            return Err(bad(WHAT, n, line));
        }
    }
    let get = |key| seen.get(key).filter(|v| !v.is_empty());
    let text = |key| get(key).map(|&v| v.to_owned());
    let yes = |v: &&str| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "1");
    Ok(Config {
        boot_type: text("boot-type"),
        loader_device: text("bootloader.device"),
        loader_name: text("bootloader.name"),
        loader_version: text("bootloader.ver"),
        xattrs: get("xattr").is_some_and(yes),
        acls: get("acl").is_some_and(yes),
        star: get("use-star").is_some_and(yes),
    })
}

/// The first of two values with one name counts, as for mke2fs.
///
/// # Errors
///
/// As `mondo`.
pub fn mke2fs(text: &[u8]) -> Result<Mke2fs, NotUnderstood> {
    // autoreviewed: original kept
    const WHAT: &str = "/etc/mke2fs.conf";
    let mut out = Mke2fs::default();
    let mut section = "";
    // The group a line is in: `ext4 = {`.
    let mut group: Option<&str> = None;
    for row in rows(WHAT, text) {
        let (n, line) = row?;
        let fault = || bad(WHAT, n, line);
        if line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            if group.is_some() {
                return Err(fault());
            }
            section = name.strip_suffix(']').ok_or_else(fault)?;
            continue;
        }
        if line == "}" {
            group.take().ok_or_else(fault)?;
            continue;
        }
        let (name, value) = line.split_once('=').ok_or_else(fault)?;
        let (name, value) = (name.trim_ascii(), value.trim_ascii());
        if name.is_empty() || section.is_empty() {
            return Err(fault());
        }
        if value == "{" {
            if group.replace(name).is_some() {
                return Err(fault());
            }
            continue;
        }
        let value = match value.strip_prefix('"') {
            Some(v) => v.strip_suffix('"').ok_or_else(fault)?,
            None => value,
        };
        let values = match (section, group) {
            ("defaults", None) => &mut out.defaults,
            ("fs_types", Some(g)) => out.types.entry(g.to_owned()).or_default(),
            // `[options]`, `[devices]`: of no use here.
            _ => continue,
        };
        values
            .entry(name.to_owned())
            .or_insert_with(|| value.to_owned());
    }
    match group {
        Some(g) => Err(bad(WHAT, 0, format!("{g} has no end"))),
        None => Ok(out),
    }
}

/// `NAME=value`: a map with the last value of each name, the one in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shell {
    last: BTreeMap<String, String>,
    /// The values that a later line of the same file is over, in their order.  That
    /// line can be in an `if`, and then nobody knows which was in force.
    pub over: Vec<(String, String)>,
}

impl std::ops::Deref for Shell {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.last
    }
}

impl std::ops::DerefMut for Shell {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.last
    }
}

impl Shell {
    /// NAME gets VALUE, over the one it has.
    pub(super) fn set(&mut self, name: &str, value: String) {
        if let Some(old) = self.last.insert(name.to_owned(), value) {
            self.over.push((name.to_owned(), old));
        }
    }

    /// Every value of NAME, the one in force first.
    pub(super) fn every<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        let last = self.last.get(name).into_iter();
        let over = self.over.iter().filter(move |(n, _)| n == name);
        last.chain(over.map(|(_, v)| v)).map(String::as_str)
    }
}

/// os-release, `/etc/default/grub` and the like: quotes as in the shell,
/// nothing expanded.  WHAT is the file's name, for the error.
///
/// # Errors
///
/// As `mondo`.
pub fn shell(what: &str, text: &[u8]) -> Result<Shell, NotUnderstood> {
    assignments(what, text, |_| false)
}

/// A file of `/etc/default/grub.d`, a script that those of GRUB run: Linux
/// Mint's has `set -e`.  What has no name of GRUB's in it is its own business.
///
/// # Errors
///
/// As `mondo`.
pub fn drop_in(what: &str, text: &[u8]) -> Result<Shell, NotUnderstood> {
    assignments(what, text, |line| !line.contains("GRUB_"))
}

/// SKIP: a line that is no assignment and doesn't matter.
fn assignments(
    what: &str,
    text: &[u8],
    skip: impl Fn(&str) -> bool,
) -> Result<Shell, NotUnderstood> {
    // autorewritten
    // The scripts of GRUB run this file; `systemd` and the like read theirs.
    let is_run = what.starts_with("/etc/default/grub");
    let mut out = Shell::default();
    for row in rows(what, text) {
        let (n, line) = row?;
        let bare = match line.strip_prefix("export ") {
            Some(exported) if is_run => exported.trim_ascii_start(),
            _ => line,
        };
        match assignment(bare) {
            Some((name, value)) => out.set(name, value),
            None if skip(line) => {}
            None => return Err(bad(what, n, line)),
        }
    }
    Ok(out)
}

fn assignment(text: &str) -> Option<(&str, String)> {
    let (name, value) = text.split_once('=')?;
    let is_name = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !is_name {
        return None;
    }
    Some((name, shell_value(value)?))
}

/// One word without its quotes, and perhaps a comment after it.  A command in
/// it, between backticks or `$(` and `)`, stays as text, with all there is on the line.
fn shell_value(text: &str) -> Option<String> {
    // autorewritten
    if let Some(inner) = text.strip_prefix('\'') {
        let (value, rest) = inner.split_once('\'')?;
        return only_comment(rest).then(|| value.to_owned());
    }
    let command = text.contains('`') || text.contains("$(");
    if command && !commands_end(text) {
        return None;
    }
    if let Some(inner) = text.strip_prefix('"') {
        // A command can have quotes of its own.
        let end = if command {
            inner.rfind('"')
        } else {
            unescaped(inner, '"').next()
        }?;
        return only_comment(&inner[end + 1..]).then(|| unescape(&inner[..end]));
    }
    if command {
        return Some(text.to_owned());
    }
    let (value, rest) = text.split_at(text.find([' ', '\t']).unwrap_or(text.len()));
    let special = value.contains(['"', '\'', '\\', ';', '|', '&', '<', '>', '(', ')']);
    (!special && only_comment(rest)).then(|| value.to_owned())
}

/// Whether REST, what is behind a value, is nothing or a comment: that has a
/// blank before its `#`.
fn only_comment(rest: &str) -> bool {
    let after = rest.trim_ascii_start();
    after.is_empty() || after.starts_with('#') && after.len() < rest.len()
}

/// Whether every command in TEXT has its end.
fn commands_end(text: &str) -> bool {
    unescaped(text, '`').count() % 2 == 0 && text.matches("$(").count() <= text.matches(')').count()
}

/// Where each MARK without a backslash before it is.
fn unescaped(text: &str, mark: char) -> impl Iterator<Item = usize> {
    let mut escaped = false;
    text.char_indices().filter_map(move |(at, c)| {
        let found = c == mark && !escaped;
        // One that is itself escaped escapes nothing.
        escaped = c == '\\' && !escaped;
        found.then_some(at)
    })
}

/// Inside `"`, a backslash only counts before these four.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let escaped = chars.next_if(|next| c == '\\' && ['\\', '"', '$', '`'].contains(next));
        out.push(escaped.unwrap_or(c));
    }
    out
}

/// The words of a kernel command line, in their order.
pub type Cmdline = Vec<(String, Option<String>)>;

/// Words of a command line, or of one kind in a menu: the kernel takes 2 KiB.
pub(super) const WORDS_MAX: usize = 4096;

/// The kernel's own reading: words by white space, `"` around a value or
/// around the whole word.
///
/// # Errors
///
/// As `mondo`, and a quote without its end.
pub fn cmdline(what: &str, text: &[u8]) -> Result<Cmdline, NotUnderstood> {
    // autorewritten
    let mut out = Cmdline::new();
    for row in rows(what, text) {
        let (n, line) = row?;
        out.extend(kernel_words(line).ok_or_else(|| bad(what, n, line))?);
        if out.len() > WORDS_MAX {
            return Err(bad(what, n, "it has too many words"));
        }
    }
    Ok(out)
}

fn kernel_words(line: &str) -> Option<Cmdline> {
    let mut quoted = false;
    let ends_word = |c: char| {
        quoted ^= c == '"';
        !quoted && c.is_ascii_whitespace()
    };
    let words = line.split(ends_word).filter(|word| !word.is_empty());
    let words = words.map(kernel_word).collect::<Option<_>>()?;
    (!quoted).then_some(words)
}

/// `None` if it has no key.
pub(super) fn kernel_word(word: &str) -> Option<(String, Option<String>)> {
    // autorewritten
    let whole = word.starts_with('"');
    let word = without_quotes(word);
    let (key, value) = match word.split_once('=') {
        // The quotes were around both: any others are text.
        Some((key, value)) if whole => (key, Some(value)),
        Some((key, value)) => (key, Some(without_quotes(value))),
        None => (word, None),
    };
    (!key.is_empty()).then(|| (key.to_owned(), value.map(str::to_owned)))
}

/// Only a `"` at the start makes one at the end count, and that can be missing.
fn without_quotes(text: &str) -> &str {
    match text.strip_prefix('"') {
        Some(inner) => inner.strip_suffix('"').unwrap_or(inner),
        None => text,
    }
}

/// TEXT as far as it is text: for a file that no parser can use, but which can
/// still have a word that speaks of encryption.
pub(super) fn legible(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    text.replace(|c: char| c.is_control() && c != '\n', " ")
}

/// TEXT without the lines that are comments.
pub(super) fn uncommented(text: &str) -> String {
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
    lines.flat_map(|l| [l, "\n"]).collect()
}

/// WORD without the quotes around it, and without a backslash at the end of a line.
fn bare_word(word: &str) -> Option<(String, Option<String>)> {
    let bare = |w: &str| w.trim_matches(['"', '\'', '\\']).to_owned();
    let (key, value) = match word.split_once('=') {
        Some((key, value)) => (bare(key), Some(bare(value))),
        None => (bare(word), None),
    };
    (!key.is_empty()).then_some((key, value))
}

/// The words of TEXT, a `legible` command line.
pub(super) fn bare_words(text: &str) -> Cmdline {
    text.split_whitespace().filter_map(bare_word).collect()
}

/// The words of the kernel's command line in TEXT, a `legible` file of GRUB's
/// settings, in whatever line and form they are there.
pub(super) fn grub_words(text: &str) -> Cmdline {
    // autorewritten
    const KEY: &str = "GRUB_CMDLINE_LINUX";
    let mut all = Cmdline::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(at) = line.find(KEY) else { continue };
        let words = whole_setting(&line[at..], &mut lines);
        all.extend(words.split_whitespace().filter_map(|word| {
            // `GRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX`, `...LINUX+=`.
            match word.split_once('=') {
                Some((_, value)) if word.contains(KEY) => bare_word(value),
                _ => bare_word(word),
            }
        }));
    }
    all
}

/// FIRST and those of the next LINES that go on with it: after a backslash,
/// and until its quote ends.
fn whole_setting<'a>(first: &'a str, lines: &mut impl Iterator<Item = &'a str>) -> String {
    // autorewritten
    let mut whole = first.to_owned();
    // Each line is counted once: a hostile file can be one quote without an end.
    let odd = |line: &str, quote: u8| line.bytes().filter(|&b| b == quote).count() % 2 == 1;
    let (mut double, mut single) = (odd(first, b'"'), odd(first, b'\''));
    while double || single || whole.trim_end().ends_with('\\') {
        let Some(next) = lines.next() else { break };
        whole.truncate(whole.trim_end().trim_end_matches('\\').len());
        whole.extend([" ", next]);
        double ^= odd(next, b'"');
        single ^= odd(next, b'\'');
    }
    whole
}

/// `BOOTX64.CSV`: file and label of each line.
///
/// # Errors
///
/// As `mondo`, and bytes that aren't UTF-16.
pub fn boot_csv(bytes: &[u8]) -> Result<Vec<(String, String)>, NotUnderstood> {
    // autorewritten
    const WHAT: &str = "BOOTX64.CSV";
    let units = bytes
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
    let text: Result<String, _> = char::decode_utf16(units).collect();
    let text = match text {
        Ok(text) if bytes.len() % 2 == 0 => text,
        _ => return Err(bad(WHAT, 0, "it isn't UTF-16")),
    };
    // Some end with a NUL, as a C string.
    let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0');
    let mut out = Vec::new();
    for (n, line) in (1..).zip(text.lines()) {
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = line.split(',');
        match (fields.next(), fields.next()) {
            (Some(file), Some(label)) if plain(line) && !file.is_empty() => {
                out.push((file.to_owned(), label.to_owned()));
            }
            _ => return Err(bad(WHAT, n, line)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Small;
    use crate::layout::gather::fixture;

    const GRUB: &str = "/etc/default/grub";

    fn file(name: &str, path: &str) -> Vec<u8> {
        match &fixture::load(name).files[path] {
            Small::Bytes(b) => b.clone(),
            other => panic!("{path}: {other:?}"),
        }
    }

    /// A command line's words, as `cmdline` gives them.
    fn words(of: &[(&str, Option<&str>)]) -> Cmdline {
        let owned = |(k, v): &(&str, Option<&str>)| ((*k).to_owned(), v.map(str::to_owned));
        of.iter().map(owned).collect()
    }

    /// PARSED is an error on LINE, with TEXT.
    #[track_caller]
    fn refused<T: std::fmt::Debug>(parsed: Result<T, NotUnderstood>, line: u32, text: &str) {
        let e = parsed.unwrap_err();
        assert_eq!((e.line, &e.text[..]), (line, text));
    }

    #[test]
    fn mondos_own_configuration() {
        // autorewritten
        let c = mondo(b"boot-type UEFI\nbootloader.ver \nbootloader.name GRUB\nxattr TRUE\nx\n");
        let expected = Config {
            boot_type: Some("UEFI".into()),
            loader_name: Some("GRUB".into()),
            xattrs: true,
            ..Config::default()
        };
        assert_eq!(c, Ok(expected));

        let c = mondo(b"use-star yes\nacl TRUE\nxattr FALSE\n");
        let expected = Config {
            acls: true,
            star: true,
            ..Config::default()
        };
        assert_eq!(c, Ok(expected));

        // Only a space ends the key; the value can have some.
        let c = mondo(b"bootloader.device  /dev/sda b \nbootloader.ver 2.12\nboot-type\tUEFI\n");
        let expected = Config {
            loader_device: Some("/dev/sda b".into()),
            loader_version: Some("2.12".into()),
            ..Config::default()
        };
        assert_eq!(c, Ok(expected));

        for (value, yes) in [("1", true), ("Yes", true), ("on", false), ("", false)] {
            let c = mondo(format!("acl {value}").as_bytes()).unwrap();
            assert_eq!(c.acls, yes, "{value}");
        }
    }

    #[test]
    fn mondo_says_one_thing_of_a_key() {
        // autorewritten
        assert!(mondo(b"boot-type BIOS\nboot-type BIOS \n").is_ok());
        assert!(mondo(b"acl\nacl \n").is_ok());
        for (first, second) in [
            ("boot-type BIOS", "boot-type UEFI"),
            ("acl TRUE", "acl true"),
            ("acl", "acl yes"),
            ("unknown 1", "unknown"),
        ] {
            let text = format!("{first}\n\n# c\n{second}\n");
            refused(mondo(text.as_bytes()), 4, second);
        }
        let e = mondo(b"boot-type \xff\n").unwrap_err();
        assert_eq!((&e.what[..], e.line), ("mondorestore.cfg", 1));
        // The first bad line counts, whatever is wrong with it.
        refused(mondo(b"a 1\na 2\n\xff\n"), 2, "a 2");
        refused(mondo(b"a 1\n\x1b\na 2\n"), 2, "\u{1b}");
    }

    #[test]
    fn mke2fs_conf_as_mke2fs_reads_it() {
        // autorewritten
        let m = mke2fs(&file("deb", "etc/mke2fs.conf")).unwrap();
        let base = "sparse_super,large_file,filetype,resize_inode,dir_index,ext_attr";
        assert_eq!(m.defaults["base_features"], base);
        assert_eq!(m.defaults["blocksize"], "4096");
        assert_eq!(m.defaults["inode_size"], "256");
        assert!(m.types["ext4"]["features"].starts_with("has_journal,extent,"));
        assert_eq!(m.types["small"]["blocksize"], "1024");

        let odd = [
            "; x",
            "# y",
            "[options]",
            "proceed_delay = 1",
            "group = {",
            "a = 3",
            "}",
            "[ defaults ]",
            "a = 4",
            "[defaults]",
            "\ta = 1",
            " a = 2",
            "group = {",
            "b = 5",
            "}",
            "[fs_types]",
            "outside = 6",
            "t = {",
            "f = \"x, y\"",
            "}",
            "empty = {",
            "}",
            "t = {",
            "f = z",
            "g = 1",
            "}",
        ];
        let m = mke2fs(odd.join("\n").as_bytes()).unwrap();
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            let owned = |&(k, v): &(&str, &str)| (k.to_owned(), v.to_owned());
            pairs.iter().map(owned).collect()
        };
        assert_eq!(m.defaults, map(&[("a", "1")]));
        let t = map(&[("f", "x, y"), ("g", "1")]);
        assert_eq!(m.types, BTreeMap::from([("t".to_owned(), t)]));
    }

    #[test]
    fn a_value_of_mke2fs_conf() {
        // autorewritten
        for (raw, value) in [
            ("a=1", "1"),
            ("a =", ""),
            ("a = b = c", "b = c"),
            ("a = 1 # d", "1 # d"),
            ("a = \"\"", ""),
            ("a = \" b \"", " b "),
            ("a = \"x\"y\"", "x\"y"),
            ("a = f\"", "f\""),
            ("a = \"{\"", "{"),
        ] {
            let m = mke2fs(format!("[defaults]\n{raw}").as_bytes()).unwrap();
            assert_eq!(m.defaults["a"], value, "{raw}");
        }
        let m = mke2fs(b"[defaults]\n}=2").unwrap();
        assert_eq!(m.defaults["}"], "2");
    }

    #[test]
    fn what_mke2fs_conf_cannot_have() {
        // autorewritten
        // The last line is the bad one, in a section of no use too.
        for text in [
            "a = 1",
            "a = {",
            "[]\na = 1",
            "[",
            "[defaults",
            "[defaults] # x",
            "[x]\na",
            "[x]\n= 1",
            "[x]\n}",
            "[x]\na = {\n}\n}",
            "[x]\na = {\nb = {",
            "[x]\na = {\n[y]",
            "[x]\na = \"b",
            "[x]\na = \"",
        ] {
            let n = u32::try_from(text.lines().count()).unwrap();
            let last = text.lines().last().unwrap();
            refused(mke2fs(format!("{text}\n\u{1b}\n").as_bytes()), n, last);
        }
        assert_eq!(mke2fs(b"a").unwrap_err().what, "/etc/mke2fs.conf");
        // Only a `#` makes a comment of any bytes.
        assert!(mke2fs(b"# \xff").is_ok());
        assert!(mke2fs(b"; \xff").is_err());

        refused(mke2fs(b"[x]\na = {"), 0, "a has no end");
        refused(mke2fs(b"[x]\na = {\nb"), 3, "b");
    }

    #[test]
    fn shell_files_are_unquoted_and_not_expanded() {
        // autorewritten
        for (raw, value) in [
            ("", ""),
            ("a", "a"),
            ("\"a b\"", "a b"),
            ("'a \"b\" \\'", "a \"b\" \\"),
            ("\"a\\\"b\\$c\\\\d\\e\"", "a\"b$c\\d\\e"),
            ("\"\\`\\\\\"", "`\\"),
            ("\"a\\\\\" # \"", "a\\"),
            ("$x", "$x"),
            ("{a}*~!", "{a}*~!"),
            ("a\u{a0}b", "a\u{a0}b"),
            // Comments.
            ("a # b", "a"),
            ("a\t#", "a"),
            ("a # 'b;", "a"),
            ("\"a\" # b", "a"),
            ("'a' # b'", "a"),
            (" # c", ""),
            ("#c", "#c"),
            ("a#b", "a#b"),
        ] {
            let text = format!("A={raw}\n");
            let s = shell("x", text.as_bytes()).unwrap();
            assert_eq!((&s["A"][..], s.len()), (value, 1), "{raw}");
        }
        for bad in [
            "a b", " b", "\"a", "\"a\\\"", "'a", "\"a\"b", "\"a\"#b", "'a'#b", "'a''b'", "a;b",
            "a\"b\"", "a'b'", "a\\ b", "a|b", "a&b", "a<b", "a>b", "a(b", "a)b",
        ] {
            let line = format!("A={bad}");
            refused(shell("x", line.as_bytes()), 1, &line);
        }

        let os = shell("x", &file("ubuefi", "usr/lib/os-release")).unwrap();
        assert_eq!((&os["ID"][..], &os["VERSION_ID"][..]), ("ubuntu", "24.04"));
        let grub = shell("x", &file("ubuefi", "etc/default/grub")).unwrap();
        assert!(grub["GRUB_DISTRIBUTOR"].starts_with("`( . /etc/os-release;"));
    }

    #[test]
    fn a_command_stays_as_it_is() {
        // autorewritten
        for command in [
            "`lsb_release -i -s 2> /dev/null || echo Debian`",
            "$(sed 's, .*$,,g' /etc/x)",
            "`x -y || echo z`",
            "`x` # c",
            "a;b $(c)",
            "a\\`b c",
            "`x\\\\`",
        ] {
            let s = shell("x", format!("A={command}").as_bytes()).unwrap();
            assert_eq!(s["A"], command);
        }
        for (raw, value) in [
            ("\"$(x)\"", "$(x)"),
            ("\"$(sed \"s, x,\" /etc/x)\"", "$(sed \"s, x,\" /etc/x)"),
            ("\"`x`\" # c", "`x`"),
            ("\"$(x)\" # say \"hi\"", "$(x)\" # say \"hi"),
            ("\"$(x)\\\"", "$(x)\\"),
            ("'`'", "`"),
            ("'$('", "$("),
        ] {
            let s = shell("x", format!("A={raw}").as_bytes()).unwrap();
            assert_eq!(s["A"], value, "{raw}");
        }
        // What is cut off in a command would else be a text like any other.
        for cut in [
            "`x -y",
            "\"`x\"",
            "`x\\`",
            "$(x",
            "\"$(x\"",
            "$(x $(y)",
            "a # $(",
            "\"$(x)",
            "\"$(x)\" b",
        ] {
            let text = format!("A={cut}");
            assert!(shell("x", text.as_bytes()).is_err(), "{cut}");
        }
    }

    #[test]
    fn the_name_of_an_assignment() {
        // autorewritten
        assert_eq!(shell("x", b"_a1=b").unwrap()["_a1"], "b");
        for bad in [
            "A",
            "export A=b",
            "1A=b",
            "=b",
            "A =b",
            "A+=b",
            "A-B=c",
            "\u{e9}=b",
        ] {
            refused(shell("x", bad.as_bytes()), 1, bad);
        }
        // The shell itself reads this one, for grub-mkconfig.
        let all = b"export  A=\"b c\"\nexport GRUB_COLOR_NORMAL=x/y\nD=e\n";
        let all = shell(GRUB, all).unwrap();
        assert_eq!((&all["A"][..], &all["D"][..], all.len()), ("b c", "e", 3));
        assert!(shell("/etc/default/grub.d/x", b"export A=b").is_ok());
        for bad in [
            "export",
            "export A",
            "export A=b c",
            "exportA B=c",
            "export\tA=b",
            "export export A=b",
        ] {
            refused(shell(GRUB, bad.as_bytes()), 1, bad);
        }
    }

    #[test]
    fn a_drop_in_has_business_of_its_own() {
        // autorewritten
        // As Linux Mint's and kdump-tools' own.
        let mint = b"#! /bin/sh\nset -e\n\n# the GRUB_NAME\nif true; then\n  \
                     GRUB_DISTRIBUTOR=\"Ubuntu\"\nfi\n\
                     GRUB_CMDLINE_LINUX=\"$GRUB_CMDLINE_LINUX a=b\"\n";
        let own = drop_in(GRUB, mint).unwrap();
        assert_eq!((&own["GRUB_DISTRIBUTOR"][..], own.len()), ("Ubuntu", 2));
        assert_eq!(own["GRUB_CMDLINE_LINUX"], "$GRUB_CMDLINE_LINUX a=b");
        refused(shell(GRUB, mint), 2, "set -e");

        let own = drop_in(GRUB, b"A=b c\nB=c\n").unwrap();
        assert_eq!((&own["B"][..], own.len()), ("c", 1));
        for bad in [
            "test x && GRUB_A=b",
            "GRUB_A=b c",
            "GRUB_A=\"b",
            "GRUB_A =b",
            "A=b c # GRUB_",
        ] {
            refused(drop_in(GRUB, bad.as_bytes()), 1, bad);
        }
        assert!(drop_in(GRUB, b"echo \xff").is_err());
    }

    #[test]
    fn the_values_a_later_line_is_over() {
        // autorewritten
        let mut s = shell("x", b"# c\n\nA=1\nB=x\nA=2\nB=x\nA=3\n").unwrap();
        assert_eq!((&s["A"][..], &s["B"][..], s.len()), ("3", "x", 2));
        let over = [("A", "1"), ("B", "x"), ("A", "2")];
        assert_eq!(s.over, over.map(|(k, v)| (k.to_owned(), v.to_owned())));
        assert_eq!(s.every("A").collect::<Vec<_>>(), ["3", "1", "2"]);
        assert_eq!(s.every("C").count(), 0);

        s.set("A", "4".into());
        assert_eq!(s.every("A").collect::<Vec<_>>(), ["4", "1", "2", "3"]);
        s.remove("A");
        assert_eq!(s.every("A").collect::<Vec<_>>(), ["1", "2", "3"]);
    }

    #[test]
    fn the_kernels_command_line() {
        // autorewritten
        let one = |l: &str| cmdline("x", l.as_bytes());
        let expected = [
            ("root", Some("UUID=a")),
            ("ro", None),
            ("x", Some("b c")),
            ("y", Some("d e")),
            ("z", Some("")),
            ("q r", None),
        ];
        let text = "root=UUID=a ro  x=\"b c\" \"y=d e\" z= \"q r\"\n";
        assert_eq!(one(text), Ok(words(&expected)));
        let expected = [("ro", None), ("a\u{a0}b", None), ("quiet", None)];
        let text = "# a comment\n\nro\ta\u{a0}b\nquiet\n";
        assert_eq!(one(text), Ok(words(&expected)));
        assert_eq!(one(""), Ok(words(&[])));
        for bad in ["x=\"b c", "a\"", "=b", "\"\"", "\"=b\"", "a\u{1b}"] {
            refused(one(&format!("a\n{bad}\n\"\n")), 2, bad);
        }
        // A quote ends on its own line.
        refused(one("a=\"b\nc\""), 1, "a=\"b");
    }

    #[test]
    fn a_command_line_has_an_end() {
        let full = vec!["a"; WORDS_MAX].join(" ");
        let after = |more: &str| cmdline("x", format!("{full}{more}").as_bytes());
        assert_eq!(after("\n# c\n").unwrap().len(), WORDS_MAX);
        refused(after(" b"), 1, "it has too many words");
        refused(after("\nb\n\u{1b}"), 2, "it has too many words");
        // A line that can't be read says so first.
        refused(after("\nb \""), 2, "b \"");
        refused(after(" b \"\n"), 1, &full[..200]);
    }

    /// A menu has words that no `cmdline` would cut like this.
    #[test]
    fn a_word_with_odd_quotes() {
        // autorewritten
        for (word, key, value) in [
            ("a", "a", None),
            ("a=", "a", Some("")),
            ("a=b=c", "a", Some("b=c")),
            ("a=\"b\"", "a", Some("b")),
            ("a=\"b", "a", Some("b")),
            ("a=b\"", "a", Some("b\"")),
            ("a=\"b\"c", "a", Some("b\"c")),
            ("a=\"\"b\"\"", "a", Some("\"b\"")),
            ("a=\"", "a", Some("")),
            ("a\"b\"=c", "a\"b\"", Some("c")),
            ("a='b'", "a", Some("'b'")),
            ("\"a", "a", None),
            ("\"a=b\"", "a", Some("b")),
            ("\"a=b\"c", "a", Some("b\"c")),
            ("\"a\"=\"b\"", "a\"", Some("\"b")),
            ("\"a=\"b\"\"", "a", Some("\"b\"")),
        ] {
            let expected = Some((key.to_owned(), value.map(str::to_owned)));
            assert_eq!(kernel_word(word), expected, "{word}");
        }
        for nothing in ["", "=", "=a", "\"", "\"\"", "\"=a\""] {
            assert_eq!(kernel_word(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn a_file_no_parser_can_use() {
        // autorewritten
        let raw = b"a\xffb\tc\r\nd\0\x1b[e\x7f\xc2\x85f\n";
        assert_eq!(legible(raw), "a\u{fffd}b c \nd  [e  f\n");
        for (text, left) in [
            ("", ""),
            ("a", "a\n"),
            ("a # b\n\n# c\n \u{a0}#d\r\ne\r\n", "a # b\n\ne\n"),
        ] {
            assert_eq!(uncommented(text), left, "{text:?}");
        }
        let expected = [
            ("a", Some("b=c")),
            ("d", Some("e\"f")),
            ("g", None),
            ("#", None),
            ("h", Some("")),
        ];
        let text = "a=b=c\u{a0}\"'d\\'=\"e\"f\" 'g'\\\n# \"\" =x \\ h=";
        assert_eq!(bare_words(text), words(&expected));
    }

    #[test]
    fn the_command_line_in_settings_no_parser_can_use() {
        // autorewritten
        const KEY: &str = "GRUB_CMDLINE_LINUX";
        let (a, b, c) = (("a", None), ("b", None), ("c", None));
        for (text, expected) in [
            ("GRUB_DEFAULT=a\nb\n", &[][..]),
            ("GRUB_CMDLINE_LINUX=a\nb", &[a]),
            (
                "x; export GRUB_CMDLINE_LINUX=\"a b\"; c",
                &[a, ("b\";", None), c],
            ),
            (
                "GRUB_CMDLINE_LINUX_DEFAULT='a'\nGRUB_CMDLINE_LINUX=b",
                &[a, b],
            ),
            (
                "GRUB_CMDLINE_LINUX=\"root=x y=\"",
                &[("root", Some("x")), ("y", Some(""))],
            ),
            (
                "GRUB_CMDLINE_LINUX+=\"$GRUB_CMDLINE_LINUX a\"",
                &[("$GRUB_CMDLINE_LINUX", None), a],
            ),
            (
                "GRUB_CMDLINE_LINUX a=b # c",
                &[(KEY, None), ("a", Some("b")), ("#", None), c],
            ),
            (
                "GRUB_CMDLINE_LINUX=\"a x=$GRUB_CMDLINE_LINUX\"",
                &[a, ("$GRUB_CMDLINE_LINUX", None)],
            ),
            // On the next lines too, or until the text ends.
            ("GRUB_CMDLINE_LINUX=a\\\\ \nb\\\nc\nd", &[a, b, c]),
            ("GRUB_CMDLINE_LINUX=\"a\n\nb\nc\"\nd", &[a, b, c]),
            ("GRUB_CMDLINE_LINUX='a\nb'\nc", &[a, b]),
            ("GRUB_CMDLINE_LINUX='a\nb", &[a, b]),
            ("GRUB_CMDLINE_LINUX=a\\", &[a]),
            // One quote inside another counts too.
            (
                "GRUB_CMDLINE_LINUX=\"a'\"\nGRUB_CMDLINE_LINUX=b\nc",
                &[a, b, c],
            ),
        ] {
            assert_eq!(grub_words(text), words(expected), "{text}");
        }
    }

    #[test]
    fn the_label_of_a_boot_entry() {
        // autorewritten
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let csv = |s: &str| boot_csv(&utf16(s));
        let entry = |file: &str, label: &str| (file.to_owned(), label.to_owned());

        let real = file("ubuefi", "boot/efi/EFI/ubuntu/BOOTX64.CSV");
        let ubuntu = entry("shimx64.efi", "Ubuntu");
        assert_eq!(boot_csv(&real).unwrap(), std::slice::from_ref(&ubuntu));
        let marked = [&[0xff, 0xfe], &real[..]].concat();
        assert_eq!(boot_csv(&marked).unwrap(), [ubuntu]);

        assert_eq!(boot_csv(&[]), Ok(vec![]));
        assert_eq!(csv("\u{feff}\u{feff}\0\0"), Ok(vec![]));
        let entries = vec![entry("a", "b"), entry("c", "d"), entry(" ", "")];
        assert_eq!(csv("a,b\r\n\u{a0}\r\nc,d,e,\n ,\0\0"), Ok(entries));

        // In the bytes of another encoding it makes no sense.
        for bytes in [&real[..real.len() - 1], &[0, 0xd8], b"\n\0a"] {
            refused(boot_csv(bytes), 0, "it isn't UTF-16");
        }
        let e = boot_csv(b"shimx64.efi,Ubuntu").unwrap_err();
        assert_eq!((&e.what[..], e.line), ("BOOTX64.CSV", 1));
        for bad in [" a ", ",b", "a,b\u{1b}[2J", "a,b,\u{1b}", "a\0,b"] {
            refused(csv(&format!("a,b\n\r\n{bad}\n\nc")), 3, bad);
        }
        // Only a line's end takes the `\r` with it.
        refused(csv("a,b\r"), 1, "a,b\r");
        refused(csv("a,b\r\0"), 1, "a,b\r");
    }
}
