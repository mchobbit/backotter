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

    /// R8 with its first OLD as NEW.
    fn changed(old: &str, new: &str) -> String {
        assert!(R8.contains(old), "{old}");
        R8.replacen(old, new, 1)
    }

    #[test]
    fn a_list_read() {
        let m = parse(R8.as_bytes()).unwrap();
        assert_eq!((m.number, m.version.as_str()), (8, "0.3.0"));
        assert_eq!(m.date, "2027-01-15T10:00:00Z");
        assert_eq!(m.files.len(), 7);
        assert_eq!(m.no_image, ["arm64"]);
        let f = &m.files[6];
        assert_eq!(f.name, "backotter-live-linux-0.3.0-amd64.img");
        assert_eq!([&f.kind, &f.platform, &f.arch], ["image", "linux", "amd64"]);
        assert_eq!((f.size, f.version.as_str()), (37, "0.3.0"));
        assert!(f.url.ends_with(&f.name), "{}", f.url);
    }

    /// A later release's list may hold more.
    #[test]
    fn what_is_not_known_is_taken() {
        let m = parse(R8.as_bytes()).unwrap();
        let more = changed(
            "\"schema\": 1,",
            "\"schema\": 1, \"new\": {\"a\": [1.5, null]},",
        );
        assert_eq!(parse(more.as_bytes()).unwrap(), m);
        let more = changed("\"kind\": \"tar\",", "\"kind\": \"tar\", \"new\": 1,");
        assert_eq!(parse(more.as_bytes()).unwrap(), m);
        for (key, old) in [("kind", "tar"), ("platform", "linux"), ("arch", "amd64")] {
            let (old, new) = (
                format!("\"{key}\": \"{old}\""),
                format!("\"{key}\": \"new9\""),
            );
            assert!(parse(changed(&old, &new).as_bytes()).is_ok(), "{key}");
        }
    }

    #[test]
    fn another_schema() {
        for n in [0, 2, 99] {
            let t = changed("\"schema\": 1,", &format!("\"schema\": {n},"));
            assert_eq!(parse(t.as_bytes()), Err(Wrong::Newer(n)));
        }
    }

    /// TEXT is refused, and WHY is said.
    #[track_caller]
    fn refused(text: &str, why: &str) {
        match parse(text.as_bytes()) {
            Err(Wrong::Bad(e)) => assert!(e.contains(why), "{why}: {e}"),
            other => panic!("{why}: {other:?}\n{text}"),
        }
    }

    #[test]
    fn another_form() {
        refused("[]", "\"format\"");
        refused(&R8[..R8.len() - 3], "not JSON");
        refused(&format!("{R8}{R8}"), "not JSON");
        assert_eq!(parse(b"\xff"), bad("not text"));
        for (old, new, why) in [
            ("\"files\": [", "\"files\": [], \"f\": [", "0 files"),
            ("\"files\": [", "\"files\": [3, ", "\"kind\""),
            ("\"files\"", "\"file\"", "\"files\""),
            ("\"no_image\"", "\"no_images\"", "\"no_image\""),
            ("\"arm64\"\n ]", "\"arm 64\"\n ]", "\"no_image\""),
            ("\"arm64\"\n ]", "7\n ]", "\"no_image\""),
            ("\"backotter-release\"", "\"backotter-other\"", "\"format\""),
            ("\"backotter-release\"", "1", "\"format\""),
            ("\"schema\": 1,", "\"schema\": \"1\",", "\"schema\""),
            ("\"schema\": 1,", "\"schema\": 1.0,", "\"schema\""),
        ] {
            refused(&changed(old, new), why);
        }
    }

    /// Each value as it can't be, and at its limits.
    #[test]
    fn values() {
        let long = |start: &str, n: usize| format!("{start}{}", "a".repeat(n - start.len()));
        let m = parse(R8.as_bytes()).unwrap();
        let f = &m.files[0];
        let set = |key: &str, old: &str, new: &str| {
            let (old, new) = (format!("\"{key}\": {old}"), format!("\"{key}\": {new}"));
            changed(&old, &new)
        };
        let past = "18446744073709551616";
        for new in ["0", "-1", "8.0", "8e0", "\"8\"", "null", past] {
            refused(&set("number", "8", new), "\"number\"");
            refused(&set("size", "39", new), "\"size\"");
        }
        let text = |key: &str, old: &str, bad: &str| {
            for new in bad.split('|') {
                refused(
                    &set(key, &format!("{old:?}"), &format!("\"{new}\"")),
                    &format!("{key:?}"),
                );
            }
            refused(&set(key, &format!("{old:?}"), "1"), &format!("{key:?}"));
        };
        let versions = "|0.3|0.3.0.1|0.03.0|+0.3.0|0.3.0-rc1|0.3.|0.3.4294967296";
        text("version", "0.3.0", versions);
        for new in versions.split('|') {
            // (The first file's: the list's own comes before it.)
            let old = "\"arch\": \"amd64\",\n   \"version\": \"0.3.0\"";
            refused(
                &changed(old, &old.replace("0.3.0", new)),
                &format!("\"version\" can't be {new:?}"),
            );
        }
        text("date", &m.date, "|2027-01-15|2027-01-15 10:00:00Z");
        let words = format!("|Tar|t r|t-r|{}", long("", 21));
        text("kind", &f.kind, &words);
        text("platform", &f.platform, &words);
        text("arch", &f.arch, &words);
        let names = "|.x|-x|a/b|../x|a b|a\\n|\u{e9}|";
        text("name", &f.name, &format!("{names}{}", long("", 201)));
        let upper = f.sha256.to_uppercase();
        text("sha256", &f.sha256, &format!("|{upper}|{}", &f.sha256[1..]));
        let urls = "|http://kotter.dev/x|https://a b|https://a?b|https://a\\\"|file:///x|";
        text("url", &f.url, &format!("{urls}{}", long("https://", 501)));
        for (key, old, new) in [
            ("name", &f.name, long("", 200)),
            ("url", &f.url, long("https://", 500)),
            ("kind", &f.kind, long("", 20)),
        ] {
            let text = set(key, &format!("{old:?}"), &format!("{new:?}"));
            parse(text.as_bytes()).unwrap();
        }
    }

    #[test]
    fn a_file_twice() {
        let again = |name: &str, kind: &str| {
            let m = parse(R8.as_bytes()).unwrap();
            let (f, url) = (&m.files[0], "https://x/");
            let entry = format!(
                "{{\"kind\": \"{kind}\", \"platform\": \"linux\", \"arch\": \"amd64\", \"version\": \"0.3.0\", \
                 \"name\": \"{name}\", \"size\": 1, \"sha256\": \"{}\", \"url\": \"{url}\"}}",
                f.sha256
            );
            parse(changed("\"files\": [", &format!("\"files\": [{entry},")).as_bytes())
        };
        assert!(again("other", "other").is_ok());
        let e = again("backotter_0.3.0_amd64.deb", "other");
        assert_eq!(e, bad("backotter_0.3.0_amd64.deb is there twice"));
        assert_eq!(again("other", "deb"), bad("two files are deb linux amd64"));
        // 200 files are taken, 201 aren't.
        let many = |n: usize| {
            let one = |i| {
                format!(
                    "{{\"kind\": \"k{i}\", \"platform\": \"p\", \"arch\": \"a\", \"version\": \"0.3.0\", \
                     \"name\": \"n{i}\", \"size\": 1, \"sha256\": \"{}\", \"url\": \"https://x/\"}}",
                    "0".repeat(64)
                )
            };
            let list = (0..n).map(one).collect::<Vec<_>>().join(",");
            let new = format!("\"files\": [{list}], \"old\": [");
            parse(changed("\"files\": [", &new).as_bytes())
        };
        assert_eq!(many(200).unwrap().files.len(), 200);
        assert_eq!(many(201), bad("201 files, not 1 to 200"));
    }

    #[test]
    fn a_key_twice() {
        for (old, new) in [
            ("\"number\": 8,", "\"number\": 8, \"number\": 9,"),
            ("\"number\": 8,", "\"number\": 8, \"number\": 8,"),
            ("\"number\": 8,", "\"number\": 8, \"n\\u0075mber\": 9,"),
            ("\"size\": 39,", "\"size\": 39, \"size\": 40,"),
            (
                "\"schema\": 1,",
                "\"schema\": 1, \"new\": [{\"a\": {\"b\": 1, \"b\": 1}}],",
            ),
        ] {
            match parse(changed(old, new).as_bytes()) {
                Err(Wrong::Bad(e)) => assert!(e.contains("is there twice"), "{e}"),
                other => panic!("{new}: {other:?}"),
            }
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version(crate::api::VERSION).is_some());
    }
}
