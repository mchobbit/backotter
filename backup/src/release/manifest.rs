//! A release's list of files, `latest.json`: its form
//! (docs/design/distribution.md).  Read only once its signature is good.
//!
//! What isn't known here (a key, a kind of file, a platform) is no error:
//! this program must be able to read the list that offers its successor.  A
//! key given twice is one: two readers could each take another.

use bko_holt::json::{self, Value};
use std::collections::BTreeSet;

/// What the list says it is: a file signed for another purpose is refused.
const FORMAT: &str = "backotter-release";
const SCHEMA: u64 = 1;
const FILES_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// One more at each signing.
    pub number: u64,
    pub version: String,
    pub date: String,
    pub files: Vec<Entry>,
    /// The architectures that have no Linux image.
    pub no_image: Vec<String>,
}

/// One released file.  No field is empty or holds a space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: String,
    pub platform: String,
    pub arch: String,
    pub version: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

/// Why a list isn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    /// It is of this schema, one this program doesn't read.
    Newer(u64),
    Bad(String),
}

fn bad<T>(text: impl Into<String>) -> Result<T, Wrong> {
    Err(Wrong::Bad(text.into()))
}

/// The list in BYTES.
///
/// # Errors
///
/// It has another form, or breaks a rule.
pub fn parse(bytes: &[u8]) -> Result<Manifest, Wrong> {
    // autorewritten
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bad("not text");
    };
    let v = json::parse(text).map_err(|e| Wrong::Bad(format!("not JSON: {e}")))?;
    no_key_twice(&v)?;
    if v.get_str("format") != Some(FORMAT) {
        return bad(format!("its \"format\" isn't {FORMAT:?}"));
    }
    // (Before all that follows, which another schema may well have changed.)
    match v.get_u64("schema") {
        Some(SCHEMA) => {}
        Some(n) => return Err(Wrong::Newer(n)),
        None => return bad("no \"schema\" number"),
    }
    // (Read in the order written here: of several faults, the first is the one told.)
    Ok(Manifest {
        files: files(list(&v, "files")?)?,
        no_image: no_image(list(&v, "no_image")?)?,
        number: number(&v, "number")?,
        version: field(&v, "version", |t| version(t).is_some())?,
        date: field(&v, "date", crate::state::is_time)?,
    })
}

/// V's list KEY.
fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], Wrong> {
    match v.get_arr(key) {
        Some(items) => Ok(items),
        None => bad(format!("no {key:?} list")),
    }
}

/// The files in ITEMS: no two have the same name, or the same kind, platform and architecture.
fn files(items: &[Value]) -> Result<Vec<Entry>, Wrong> {
    // autorewritten
    if !(1..=FILES_MAX).contains(&items.len()) {
        return bad(format!("{} files, not 1 to {FILES_MAX}", items.len()));
    }
    let mut files: Vec<Entry> = Vec::with_capacity(items.len());
    for item in items {
        let new = entry(item)?;
        if files.iter().any(|f| f.name == new.name) {
            return bad(format!("{} is there twice", new.name));
        }
        if files.iter().any(|f| f.what() == new.what()) {
            return bad(format!("two files are {}", new.what().join(" ")));
        }
        files.push(new);
    }
    Ok(files)
}

fn entry(v: &Value) -> Result<Entry, Wrong> {
    // autoreviewed: original kept
    Ok(Entry {
        kind: field(v, "kind", is_word)?,
        platform: field(v, "platform", is_word)?,
        arch: field(v, "arch", is_word)?,
        version: field(v, "version", |t| version(t).is_some())?,
        name: field(v, "name", is_name)?,
        size: number(v, "size")?,
        sha256: field(v, "sha256", crate::rustic::parse::is_id)?,
        url: field(v, "url", is_url)?,
    })
}

impl Entry {
    /// What the file is, and for which machines: one release has one such file.
    fn what(&self) -> [&str; 3] {
        [&self.kind, &self.platform, &self.arch]
    }
}

/// The architectures in ITEMS.
fn no_image(items: &[Value]) -> Result<Vec<String>, Wrong> {
    let arch = |item: &Value| match item.as_str() {
        Some(t) if is_word(t) => Ok(t.to_string()),
        _ => bad("\"no_image\" holds what isn't an architecture"),
    };
    items.iter().map(arch).collect()
}

/// V's text KEY, when it is GOOD.
fn field(v: &Value, key: &str, good: impl Fn(&str) -> bool) -> Result<String, Wrong> {
    match v.get_str(key) {
        Some(t) if good(t) => Ok(t.to_string()),
        Some(t) => bad(format!("{key:?} can't be {t:?}")),
        None => bad(format!("no {key:?} text")),
    }
}

/// V's number KEY, which is never 0.
fn number(v: &Value, key: &str) -> Result<u64, Wrong> {
    match v.get_u64(key) {
        Some(n) if n > 0 => Ok(n),
        _ => bad(format!("{key:?} isn't a whole number from 1 up")),
    }
}

/// `X.Y.Z`, to compare; None when T isn't one.
pub(crate) fn version(t: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = t
        .split('.')
        // (No sign and no leading zero: its number gives the part back.)
        .map(|p| p.parse::<u32>().ok().filter(|n| n.to_string() == p))
        .collect();
    parts?.try_into().ok()
}

/// A short word, as a kind, a platform or an architecture is: `amd64`.
fn is_word(t: &str) -> bool {
    matches!(t.len(), 1..=20) && t.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9'))
}

/// A plain file name: no folder, no `-` or `.` at its start.
fn is_name(t: &str) -> bool {
    t.len() <= 200 && t.starts_with(|c: char| c.is_ascii_alphanumeric()) && is_plain(t, "._+-")
}

/// An address on the web, `https` only, with no query and nothing to quote.
fn is_url(t: &str) -> bool {
    t.len() <= 500 && t.starts_with("https://") && is_plain(t, "._~:/+%-")
}

/// Whether T is of ASCII letters, digits and MARKS alone.
fn is_plain(t: &str, marks: &str) -> bool {
    t.chars()
        .all(|c| c.is_ascii_alphanumeric() || marks.contains(c))
}

/// No object of V, at any depth, has a key twice.
fn no_key_twice(v: &Value) -> Result<(), Wrong> {
    // autoreviewed: original kept
    match v {
        Value::Obj(members) => {
            let mut seen = BTreeSet::new();
            for (key, v) in members {
                if !seen.insert(key) {
                    return bad(format!("the key {key:?} is there twice"));
                }
                no_key_twice(v)?;
            }
            Ok(())
        }
        Value::Arr(items) => items.iter().try_for_each(no_key_twice),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R8: &str = include_str!("../../tests/data/release/r8.json");
    /// Before the list's own keys.
    const LIST: &str = "{";
    /// Before the first file's keys.
    const FILE: &str = "\"files\"";

    fn read(text: &str) -> Result<Manifest, Wrong> {
        parse(text.as_bytes())
    }

    /// TEXT is refused, and all that is said is WHY.
    #[track_caller]
    fn refused(text: &str, why: &str) {
        assert_eq!(read(text), bad(why), "{text}");
    }

    /// TEXT with its first OLD as NEW.
    #[track_caller]
    fn changed(text: &str, old: &str, new: &str) -> String {
        assert!(text.contains(old), "{old}");
        text.replacen(old, new, 1)
    }

    /// TEXT with the value of the first KEY after PLACE as NEW, which is JSON.
    #[track_caller]
    fn set(text: &str, place: &str, key: &str, new: &str) -> String {
        let (before, rest) = text.split_once(place).unwrap();
        let (between, rest) = rest.split_once(&format!("\"{key}\": ")).unwrap();
        let (line, after) = rest.split_once('\n').unwrap();
        let comma = if line.ends_with(',') { "," } else { "" };
        format!("{before}{place}{between}\"{key}\": {new}{comma}\n{after}")
    }

    /// R8 with one value set.
    #[track_caller]
    fn with(place: &str, key: &str, new: &str) -> String {
        set(R8, place, key, new)
    }

    /// R8 with the first KEY after PLACE named "other".
    #[track_caller]
    fn without(place: &str, key: &str) -> String {
        let (before, rest) = R8.split_once(place).unwrap();
        let rest = changed(rest, &format!("\"{key}\""), "\"other\"");
        format!("{before}{place}{rest}")
    }

    /// T as JSON, each character escaped.
    fn json(t: &str) -> String {
        let units: Vec<String> = t.encode_utf16().map(|u| format!("\\u{u:04x}")).collect();
        format!("\"{}\"", units.concat())
    }

    /// The text T as KEY's value is taken when it is GOOD, else refused.
    #[track_caller]
    fn text(place: &str, key: &str, t: &str, good: bool) {
        let why = (!good).then(|| Wrong::Bad(format!("{key:?} can't be {t:?}")));
        assert_eq!(read(&with(place, key, &json(t))).err(), why, "{key} {t:?}");
    }

    /// All of ASCII, and some others: two letters, a digit and an otter.
    fn characters() -> impl Iterator<Item = char> {
        ('\0'..='\x7f').chain(['\u{e9}', '\u{c9}', '\u{663}', '\u{1f9a6}'])
    }

    /// One good file, as JSON.
    fn file(kind: &str, platform: &str, arch: &str, name: &str) -> String {
        let sha256 = "0".repeat(64);
        format!(
            r#"{{"kind": "{kind}", "platform": "{platform}", "arch": "{arch}", "version": "0.3.0",
                "name": "{name}", "size": 1, "sha256": "{sha256}", "url": "https://x/"}}"#
        )
    }

    /// R8 with FILES for its own.
    fn with_files(files: &[String]) -> String {
        let new = format!("\"files\": [{}], \"old\": [", files.join(","));
        changed(R8, "\"files\": [", &new)
    }

    #[test]
    fn a_whole_list() {
        // autorewritten
        // (The list's own version isn't its files'.)
        let m = read(&with(LIST, "version", "\"0.4.10\"")).unwrap();
        let first = Entry {
            kind: "tar".into(),
            platform: "linux".into(),
            arch: "amd64".into(),
            version: "0.3.0".into(),
            name: "backotter-backup-0.3.0-linux-amd64.tar".into(),
            size: 39,
            sha256: "c43f70c285c3ce844f73e536667a8b7ac9c480306c55089b982cdc17f3ff4287".into(),
            url: "https://kotter.dev/release/0.3.0/backotter-backup-0.3.0-linux-amd64.tar".into(),
        };
        assert_eq!(m.files[0], first);
        let kinds: Vec<&str> = m.files.iter().map(|f| f.kind.as_str()).collect();
        assert_eq!(kinds, ["tar", "tar", "deb", "deb", "rpm", "rpm", "image"]);
        assert_eq!((m.number, m.version.as_str()), (8, "0.4.10"));
        assert_eq!(m.date, "2027-01-15T10:00:00Z");
        assert_eq!(m.no_image, ["arm64"]);
    }

    /// A later release's list may hold more.
    #[test]
    fn what_is_not_known_is_taken() {
        // autorewritten
        let m = read(R8).unwrap();
        for (old, more) in [
            ("\"schema\": 1,", "\"new\": {\"a\": [1.5, null, true]},"),
            ("\"kind\": \"tar\",", "\"new\": 1,"),
        ] {
            let t = changed(R8, old, &format!("{old} {more}"));
            assert_eq!(read(&t).unwrap(), m);
        }
        for key in ["kind", "platform", "arch"] {
            text(FILE, key, "new9", true);
        }
    }

    #[test]
    fn another_schema() {
        // autorewritten
        // (Nothing else of such a list is looked at.)
        for n in [0, 2, 99, u64::MAX] {
            let t = format!("{{\"format\": \"backotter-release\", \"schema\": {n}}}");
            assert_eq!(read(&t), Err(Wrong::Newer(n)));
        }
        let why = "no \"schema\" number";
        refused(&without(LIST, "schema"), why);
        for new in ["\"1\"", "1.0", "-1", "null"] {
            refused(&with(LIST, "schema", new), why);
        }
    }

    #[test]
    fn another_form() {
        // autorewritten
        // (It isn't JSON either.)
        assert_eq!(parse(b"{\xff"), bad("not text"));
        refused("", "not JSON: unexpected end at byte 0");
        let marked = format!("\u{feff}{R8}");
        refused(&marked, "not JSON: unexpected character at byte 0");
        let why = format!("not JSON: trailing characters at byte {}", R8.len());
        for junk in [R8, "\0", "x", "\u{feff}"] {
            refused(&format!("{R8}{junk}"), &why);
        }
        let format = "its \"format\" isn't \"backotter-release\"";
        for t in ["[]", "null", "{}", "{\"format\": 1}", "{\"schema\": 2}"] {
            refused(t, format);
        }
        let others = "backotter-other|backotter-release2|backotter-release |Backotter-release";
        for new in others.split('|') {
            refused(&with(LIST, "format", &json(new)), format);
        }
        for key in ["files", "no_image"] {
            let why = format!("no {key:?} list");
            refused(&without(LIST, key), &why);
            refused(&with(LIST, key, "{}, \"old\": ["), &why);
        }
        refused(&changed(R8, "[", "[3, "), "no \"kind\" text");
    }

    /// A list with all these faults: each is told before those below it.
    #[test]
    fn the_first_fault_is_told() {
        // autorewritten
        // The end of the url line of the file before: the next file's keys come next.
        const THIRD: &str = "arm64.tar\"\n";
        const FOURTH: &str = "amd64.deb\"\n";
        // (The third has the second's name, and is what the first is.)
        let name = "backotter-backup-0.3.0-linux-arm64.tar";
        let (named, name) = (format!("{name} is there twice"), json(name));
        let faults = [
            (
                LIST,
                "keys",
                r#"1, "keys": ["#,
                r#"the key "keys" is there twice"#,
            ),
            (
                LIST,
                "format",
                "1",
                r#"its "format" isn't "backotter-release""#,
            ),
            (LIST, "schema", "null", r#"no "schema" number"#),
            (LIST, "files", r#"1, "x1": ["#, r#"no "files" list"#),
            (FILE, "kind", "1", r#"no "kind" text"#),
            (FILE, "platform", "1", r#"no "platform" text"#),
            (FILE, "arch", "1", r#"no "arch" text"#),
            (FILE, "version", "1", r#"no "version" text"#),
            (FILE, "name", "1", r#"no "name" text"#),
            (
                FILE,
                "size",
                "0",
                r#""size" isn't a whole number from 1 up"#,
            ),
            (FILE, "sha256", "1", r#"no "sha256" text"#),
            (FILE, "url", "1", r#"no "url" text"#),
            (THIRD, "url", r#""x""#, r#""url" can't be "x""#),
            (THIRD, "name", &name, &named),
            (THIRD, "kind", r#""tar""#, "two files are tar linux amd64"),
            (FOURTH, "kind", r#""X""#, r#""kind" can't be "X""#),
            (LIST, "no_image", r#"1, "x2": ["#, r#"no "no_image" list"#),
            (
                LIST,
                "number",
                "0",
                r#""number" isn't a whole number from 1 up"#,
            ),
            (LIST, "version", r#""4""#, r#""version" can't be "4""#),
            (LIST, "date", r#""x""#, r#""date" can't be "x""#),
        ];
        let mut t = R8.to_string();
        for (place, key, new, why) in faults.into_iter().rev() {
            t = set(&t, place, key, new);
            refused(&t, why);
        }
    }

    #[test]
    fn numbers() {
        // autorewritten
        for n in [1, 2, u64::MAX] {
            let number = read(&with(LIST, "number", &n.to_string())).unwrap().number;
            let size = read(&with(FILE, "size", &n.to_string())).unwrap().files[0].size;
            assert_eq!((number, size), (n, n));
        }
        for (place, key) in [(LIST, "number"), (FILE, "size")] {
            let why = format!("{key:?} isn't a whole number from 1 up");
            refused(&without(place, key), &why);
            for new in "0 -1 8.0 8e0 \"8\" null 18446744073709551616".split(' ') {
                refused(&with(place, key, new), &why);
            }
        }
    }

    #[test]
    fn what_is_no_text() {
        // autorewritten
        let file = "kind platform arch version name sha256 url";
        for (place, keys) in [(LIST, "version date"), (FILE, file)] {
            for key in keys.split(' ') {
                let why = format!("no {key:?} text");
                refused(&without(place, key), &why);
                for new in ["1", "null", "[\"a\"]"] {
                    refused(&with(place, key, new), &why);
                }
            }
        }
    }

    /// Lower-case letters and digits, 1 to 20.
    #[test]
    fn words() {
        // autorewritten
        let not_one = "\"no_image\" holds what isn't an architecture";
        let no_image = |items: &str| read(&changed(R8, "[\n  \"arm64\"\n ]", items));
        let word = |t: &str, good: bool| {
            for key in ["kind", "platform", "arch"] {
                text(FILE, key, t, good);
            }
            let got = no_image(&format!("[\"a\", {}]", json(t))).map(|m| m.no_image);
            if good {
                assert_eq!(got.unwrap(), ["a", t]);
            } else {
                assert_eq!(got, bad(not_one));
            }
        };
        for c in characters() {
            let good = matches!(c, 'a'..='z' | '0'..='9');
            word(&c.to_string(), good);
            word(&format!("a{c}"), good);
        }
        word("", false);
        word(&"a".repeat(20), true);
        word(&"a".repeat(21), false);

        assert!(no_image("[]").unwrap().no_image.is_empty());
        for items in ["[7]", "[null, \"a\"]", "[[\"a\"]]"] {
            assert_eq!(no_image(items), bad(not_one));
        }
    }

    #[test]
    fn names() {
        // autorewritten
        for c in characters() {
            let good = matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9');
            text(FILE, "name", &c.to_string(), good);
            text(FILE, "name", &format!("a{c}"), good || "._+-".contains(c));
        }
        for t in ["", "../x", "/etc/x", ".x", "-x", "_x", "+x"] {
            text(FILE, "name", t, false);
        }
        text(FILE, "name", &"a".repeat(200), true);
        text(FILE, "name", &"a".repeat(201), false);
    }

    #[test]
    fn urls() {
        // autorewritten
        for c in characters() {
            let good = matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9') || "._~:/+%-".contains(c);
            text(FILE, "url", &format!("https://a{c}"), good);
        }
        for t in "|a|http://a|file:///a|https:/a|HTTPS://a|xhttps://a".split('|') {
            text(FILE, "url", t, false);
        }
        let long = |n: usize| format!("https://{}", "a".repeat(n - 8));
        text(FILE, "url", &long(500), true);
        text(FILE, "url", &long(501), false);
    }

    #[test]
    fn dates_and_hashes() {
        for t in "|2027-01-15|2027-01-15 10:00:00Z|2027-01-15T10:00:00".split('|') {
            text(LIST, "date", t, false);
        }
        text(LIST, "date", "2031-12-31T23:59:59Z", true);
        text(FILE, "sha256", &"0a".repeat(32), true);
        for t in ["", "0", "0A", "0g", "0a0"] {
            text(FILE, "sha256", &t.repeat(32), false);
        }
    }

    #[test]
    fn versions() {
        // autorewritten
        for (t, parts) in [
            ("0.0.0", [0, 0, 0]),
            ("1.20.300", [1, 20, 300]),
            ("4294967295.4294967295.4294967295", [u32::MAX; 3]),
        ] {
            assert_eq!(version(t), Some(parts));
            text(LIST, "version", t, true);
            text(FILE, "version", t, true);
        }
        let parts = "|3|0.3|0.3.0.1|0.3.0.|.0.3.0|0..3|0.3.|4294967296.0.0|0.3.4294967296";
        let forms =
            "0.03.0|00.3.0|0.3.00|+0.3.0|0.3.-1|0.3.0-rc1|v0.3.0| 0.3.0|0.3.0 |0,3,0|0.3.\u{663}";
        for t in parts.split('|').chain(forms.split('|')) {
            assert_eq!(version(t), None, "{t:?}");
            text(LIST, "version", t, false);
            text(FILE, "version", t, false);
        }
        // As numbers, and the first part first.
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version(crate::api::VERSION).is_some());
    }

    #[test]
    fn a_file_twice() {
        // autorewritten
        let first = file("a", "b", "c", "n");
        let list = |last: &String| {
            let files = [first.clone(), file("z", "z", "z", "z"), last.clone()];
            read(&with_files(&files))
        };
        // One difference in what they are is enough, but not in their names.
        for (kind, platform, arch) in [("x", "b", "c"), ("a", "x", "c"), ("a", "b", "x")] {
            let named = |name| list(&file(kind, platform, arch, name));
            assert_eq!(named("N").unwrap().files.len(), 3);
            assert_eq!(named("n"), bad("n is there twice"));
        }
        assert_eq!(list(&file("a", "b", "c", "N")), bad("two files are a b c"));
        assert_eq!(list(&file("z", "z", "z", "N")), bad("two files are z z z"));
        assert_eq!(list(&first), bad("n is there twice"));
    }

    #[test]
    fn how_many_files() {
        // autorewritten
        for n in [1, 200] {
            let one = |i| file(&format!("k{i}"), "p", "a", &format!("n{i}"));
            let files: Vec<String> = (0..n).map(one).collect();
            assert_eq!(read(&with_files(&files)).unwrap().files.len(), n);
        }
        // (Counted before any is read.)
        for n in [0, 201] {
            let files = vec!["3".to_string(); n];
            refused(&with_files(&files), &format!("{n} files, not 1 to 200"));
        }
    }

    #[test]
    fn a_key_twice() {
        // autorewritten
        for (t, key) in [
            (r#"{"a": 1, "b": 2, "a": 3}"#, "a"),
            (r#"{"a": 1, "a": 1}"#, "a"),
            (r#"{"number": 8, "n\u0075mber": 9}"#, "number"),
            (r#"{"\"": 1, "\"": 1}"#, "\""),
            (r#"{"": 1, "": 1}"#, ""),
            (r#"{"new": [1, {"a": {"b": 1, "b": 1}}]}"#, "b"),
            (r#"[[], [{"a": 1, "a": 1}]]"#, "a"),
            // The first is told, and an object's before what the second value holds.
            (r#"{"a": {"b": 1, "b": 1}, "c": 1, "c": 1}"#, "b"),
            (r#"{"a": 1, "a": {"b": 1, "b": 1}}"#, "a"),
            (r#"[{"a": 1, "a": 1}, {"b": 1, "b": 1}]"#, "a"),
        ] {
            refused(t, &format!("the key {key:?} is there twice"));
        }
        // Two objects may share a key, one in the other too, and neither "A" nor " a" is "a".
        let new = r#""new": [{"new": {"a": 1, "A": 1, " a": 1, "a ": 1}}, {"new": 1}], "schema""#;
        assert_eq!(read(&changed(R8, "\"schema\"", new)), read(R8));
    }
}
