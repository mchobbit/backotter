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
    const WHAT: &str = "BOOTX64.CSV";
    let no = |n, text: &str| Err(bad(WHAT, n, text));
    let units = bytes
        .chunks(2)
        .map(|b| u16::from(b[0]) | u16::from(*b.get(1).unwrap_or(&0)) << 8);
    let text: Result<String, _> = char::decode_utf16(units).collect();
    let text = match text {
        Ok(t) if bytes.len() % 2 == 0 => t,
        _ => return no(0, "it isn't UTF-16"),
    };
    let mut out = Vec::new();
    // Some end with a NUL, as a C string.
    let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0');
    for (n, line) in (1..).zip(text.lines()) {
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = line.split(',');
        match (fields.next(), fields.next()) {
            (Some(file), Some(label)) if plain(line) && !file.is_empty() => {
                out.push((file.into(), label.into()));
            }
            _ => return no(n, line),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Small;
    use crate::layout::gather::fixture;

    fn file(name: &str, path: &str) -> Vec<u8> {
        match &fixture::load(name).files[path] {
            Small::Bytes(b) => b.clone(),
            other => panic!("{path}: {other:?}"),
        }
    }

    /// What is cut off in a command would else be a text like any other.
    #[test]
    fn a_command_has_its_end() {
        for (text, ok) in [
            ("A=`x -y || echo z`", true),
            ("A=\"$(x)\"", true),
            ("A='`'", true),
            ("A=`x -y", false),
            ("A=\"`x\"", false),
            ("A=$(x", false),
        ] {
            assert_eq!(shell("x", text.as_bytes()).is_ok(), ok, "{text}");
        }
    }

    #[test]
    fn mondos_own_configuration() {
        let c = mondo(b"boot-type UEFI\nbootloader.ver \nbootloader.name GRUB\nxattr TRUE\nx\n")
            .unwrap();
        assert_eq!(c.boot_type.as_deref(), Some("UEFI"));
        assert_eq!((c.loader_version, c.loader_device), (None, None));
        assert_eq!((c.loader_name.as_deref(), c.xattrs), (Some("GRUB"), true));
        assert!(mondo(b"boot-type BIOS\nboot-type BIOS\n").is_ok());
        let e = mondo(b"boot-type BIOS\nboot-type UEFI\n").unwrap_err();
        assert_eq!((&e.what[..], e.line), ("mondorestore.cfg", 2));
        assert!(mondo(b"boot-type \xff\n").is_err());
        assert_eq!((c.acls, c.star), (false, false));
        let c = mondo(b"use-star yes\nacl TRUE\nxattr FALSE\n").unwrap();
        assert_eq!((c.acls, c.xattrs, c.star), (true, false, true));
    }

    #[test]
    fn mke2fs_conf_as_mke2fs_reads_it() {
        let m = mke2fs(&file("deb", "etc/mke2fs.conf")).unwrap();
        let base = "sparse_super,large_file,filetype,resize_inode,dir_index,ext_attr";
        assert_eq!(m.defaults["base_features"], base);
        assert_eq!(
            (&m.defaults["blocksize"][..], &m.defaults["inode_size"][..]),
            ("4096", "256")
        );
        assert!(m.types["ext4"]["features"].starts_with("has_journal,extent,"));
        assert_eq!(m.types["small"]["blocksize"], "1024");

        let odd =
            b"; x\n# y\n[options]\nproceed_delay = 1\n[defaults]\n\ta = 1\n a = 2\n[fs_types]\n\
                    t = {\nf = \"x, y\"\n}\nt = {\ng = 1\n}\n";
        let m = mke2fs(odd).unwrap();
        assert_eq!((&m.defaults["a"][..], m.defaults.len()), ("1", 1));
        assert_eq!(
            (&m.types["t"]["f"][..], &m.types["t"]["g"][..]),
            ("x, y", "1")
        );
        for bad in [
            "a = 1",
            "[defaults",
            "[x]\na",
            "[x]\n}",
            "[x]\na = {\nb = {\n}\n}",
            "[x]\na = {",
            "[x]\na = {\n[y]",
            "[x]\na = \"b",
        ] {
            assert!(mke2fs(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn shell_files_are_unquoted_and_not_expanded() {
        let of = |v: &str| {
            let text = format!("A={v}\n");
            shell("x", text.as_bytes()).map(|mut s| s.remove("A").unwrap())
        };
        for (raw, value) in [
            ("", ""),
            ("a", "a"),
            ("\"a b\"", "a b"),
            ("'a \"b\" \\'", "a \"b\" \\"),
            ("\"a\\\"b\\$c\\\\d\\e\"", "a\"b$c\\d\\e"),
            ("a # b", "a"),
            ("\"a\" # b", "a"),
            ("a#b", "a#b"),
            ("$x", "$x"),
            (
                "`lsb_release -i -s 2> /dev/null || echo Debian`",
                "`lsb_release -i -s 2> /dev/null || echo Debian`",
            ),
            ("$(sed 's, .*$,,g' /etc/x)", "$(sed 's, .*$,,g' /etc/x)"),
            ("\"$(sed \"s, x,\" /etc/x)\"", "$(sed \"s, x,\" /etc/x)"),
        ] {
            assert_eq!(of(raw).as_deref(), Ok(value), "{raw}");
        }
        for bad in [
            "a b", "\"a", "'a", "\"a\"b", "a;b", "a\"b\"", "a\\ b", "a|b",
        ] {
            assert_eq!(of(bad).unwrap_err().line, 1, "{bad}");
        }
        for bad in ["A", "export A=b", "1A=b", "=b", "A =b", "A-B=c"] {
            assert!(shell("x", bad.as_bytes()).is_err(), "{bad}");
        }
        // The shell itself reads this one, for grub-mkconfig.
        let grub = "/etc/default/grub";
        let all = shell(
            grub,
            b"export  A=\"b c\"\nexport GRUB_COLOR_NORMAL=x/y\nD=e\n",
        )
        .unwrap();
        assert_eq!((&all["A"][..], &all["D"][..], all.len()), ("b c", "e", 3));
        for bad in ["export", "export A", "export A=b c", "exportA B=c"] {
            assert!(shell(grub, bad.as_bytes()).is_err(), "{bad}");
        }
        // As Linux Mint's and kdump-tools' own.
        let mint = b"#! /bin/sh\nset -e\n\n# the GRUB_NAME\nif true; then\n  \
                     GRUB_DISTRIBUTOR=\"Ubuntu\"\nfi\n\
                     GRUB_CMDLINE_LINUX=\"$GRUB_CMDLINE_LINUX a=b\"\n";
        let own = drop_in(grub, mint).unwrap();
        assert_eq!((&own["GRUB_DISTRIBUTOR"][..], own.len()), ("Ubuntu", 2));
        assert_eq!(own["GRUB_CMDLINE_LINUX"], "$GRUB_CMDLINE_LINUX a=b");
        assert!(shell(grub, mint).is_err());
        for bad in [
            "test x && GRUB_A=b",
            "GRUB_A=b c",
            "GRUB_A=\"b",
            "GRUB_A =b",
        ] {
            assert!(drop_in(grub, bad.as_bytes()).is_err(), "{bad}");
        }
        let twice = shell("x", b"# c\n\nA=1\nA=2\n").unwrap();
        assert_eq!((&twice["A"][..], twice.len()), ("2", 1));

        let os = shell("x", &file("ubuefi", "usr/lib/os-release")).unwrap();
        assert_eq!((&os["ID"][..], &os["VERSION_ID"][..]), ("ubuntu", "24.04"));
        let grub = shell("x", &file("ubuefi", "etc/default/grub")).unwrap();
        assert!(grub["GRUB_DISTRIBUTOR"].starts_with("`( . /etc/os-release;"));
    }

    #[test]
    fn the_kernels_command_line() {
        let one = |l: &str| cmdline("x", l.as_bytes());
        let pair = |k: &str, v: Option<&str>| (k.to_owned(), v.map(str::to_owned));
        assert_eq!(
            one("root=UUID=a ro  x=\"b c\" \"y=d e\" z= \"q r\"\n").unwrap(),
            [
                pair("root", Some("UUID=a")),
                pair("ro", None),
                pair("x", Some("b c")),
                pair("y", Some("d e")),
                pair("z", Some("")),
                pair("q r", None),
            ]
        );
        assert_eq!(one("# a comment\n\nro\nquiet\n").unwrap().len(), 2);
        for bad in ["x=\"b c", "=b", "\"\"", "a\u{1b}"] {
            assert!(one(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_label_of_a_boot_entry() {
        let real = file("ubuefi", "boot/efi/EFI/ubuntu/BOOTX64.CSV");
        let ubuntu = ("shimx64.efi".to_owned(), "Ubuntu".to_owned());
        assert_eq!(boot_csv(&real).unwrap(), std::slice::from_ref(&ubuntu));
        let marked = [&[0xff, 0xfe], &real[..]].concat();
        assert_eq!(boot_csv(&marked).unwrap(), [ubuntu]);
        let utf16 = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        assert_eq!(boot_csv(&utf16("a,b\r\n\r\nc,d,e\0")).unwrap().len(), 2);
        assert!(boot_csv(&[]).unwrap().is_empty());
        assert!(boot_csv(&real[..real.len() - 1]).is_err());
        assert!(boot_csv(&[0, 0xd8]).is_err());
        for bad in ["a", ",b", "a,b\u{1b}[2J"] {
            assert!(boot_csv(&utf16(bad)).is_err(), "{bad}");
        }
        // In the bytes of another encoding it makes no sense.
        assert!(boot_csv(b"shimx64.efi,Ubuntu").is_err());
    }
}
