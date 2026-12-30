//! Users and groups of the restored system, from its own `/etc/passwd` and
//! `/etc/group`.  The rescue system's are never asked: the same name can have
//! another number there.

use crate::entry::RelPath;
use crate::target::Target;
use std::collections::HashMap;

/// The largest passwd or group file taken: hundreds of thousands of users.
/// With the shortest lines its table takes some twenty times as much memory.
pub const FILE_MAX: u64 = 16 << 20;

/// The numbers of the restored system's users and groups, by their names.
#[derive(Debug, Default)]
pub struct Ids {
    users: HashMap<Vec<u8>, u32>,
    groups: HashMap<Vec<u8>, u32>,
    /// Which file is there and can't be read, and why; it is a link, for
    /// one.  Its names are then unknown.  A file that isn't there just has
    /// none.
    pub unread: Option<String>,
}

impl Ids {
    /// What the two files in TARGET have.
    pub fn read(target: &mut Target) -> Self {
        // autorewritten
        let mut unread: Vec<String> = Vec::new();
        let mut table = |path: &str| match text(target, path) {
            Ok(text) => parse(&text),
            Err(e) => {
                unread.push(e);
                HashMap::new()
            }
        };
        Self {
            users: table("etc/passwd"),
            groups: table("etc/group"),
            unread: (!unread.is_empty()).then(|| unread.join("; ")),
        }
    }

    /// The number in the first line with NAME, as `getpwnam` finds it.  Where
    /// no line has it, a name of digits only is that number.
    pub fn user(&self, name: &[u8]) -> Option<u32> {
        self.users.get(name).copied().or_else(|| number(name))
    }

    /// As `user`, for groups.
    pub fn group(&self, name: &[u8]) -> Option<u32> {
        self.groups.get(name).copied().or_else(|| number(name))
    }
}

/// What is in the file at PATH, nothing if there is none; or why it can't be
/// read.
fn text(target: &mut Target, path: &str) -> Result<Vec<u8>, String> {
    let path = RelPath::clean(path.as_bytes())?;
    let text = target.read(&path, FILE_MAX);
    let text = text.map_err(|e| format!("{}: {e}", path.show()))?;
    Ok(text.unwrap_or_default())
}

/// Name and number, the first and third field in both files.  Of two lines
/// with one name the first counts.  A line without a name or a number gives
/// nobody, nor does one of NIS's (`+` and `-`) or a comment.
fn parse(text: &[u8]) -> HashMap<Vec<u8>, u32> {
    // autorewritten
    let mut out = HashMap::new();
    for line in text.split(|&b| b == b'\n') {
        let mut fields = line.split(|&b| b == b':');
        let name = fields.next().unwrap_or_default();
        if matches!(name.first(), None | Some(b'+' | b'-' | b'#')) {
            continue;
        }
        if let Some(id) = fields.nth(1).and_then(number) {
            out.entry(name.to_vec()).or_insert(id);
        }
    }
    out
}

/// The number that TEXT is, if it is digits only and fits.
fn number(text: &[u8]) -> Option<u32> {
    // `str::parse` takes a `+` in front too.
    if !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::testing::{Tmp, unchecked};
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    fn ids(users: &[u8], groups: &[u8]) -> Ids {
        Ids {
            users: parse(users),
            groups: parse(groups),
            unread: None,
        }
    }

    #[test]
    fn a_name_wins_over_the_number_it_looks_like() {
        // autorewritten
        let ids = ids(b"web:x:7\n12:x:9", b"web:x:8\n13:x:10");
        for (name, user, group) in [
            ("web", Some(7), Some(8)),
            ("12", Some(9), Some(12)),
            ("13", Some(13), Some(10)),
            ("ann", None, None),
            ("", None, None),
        ] {
            let name = name.as_bytes();
            assert_eq!((ids.user(name), ids.group(name)), (user, group));
        }
    }

    #[test]
    fn a_number_is_digits_only_and_fits() {
        // autorewritten
        for (text, want) in [
            (&b"0"[..], Some(0)),
            (b"007", Some(7)),
            (b"4294967295", Some(u32::MAX)),
            (b"4294967296", None),
            (b"", None),
            (b"+5", None),
            (b"-5", None),
            (b" 5", None),
            (b"5x", None),
            (b"5\xff", None),
            ("\u{665}".as_bytes(), None), // a five in Arabic
        ] {
            assert_eq!(number(text), want, "{}", text.escape_ascii());
        }
    }

    /// The names that TEXT gives, in their order, as `NAME=NUMBER`.
    fn all(text: &[u8]) -> String {
        let mut all: Vec<_> = parse(text).into_iter().collect();
        all.sort();
        let one = |(name, id): &(Vec<u8>, u32)| format!("{}={id}", name.escape_ascii());
        all.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_line_gives_its_first_and_third_field() {
        // autorewritten
        for (text, want) in [
            (&b"root:x:0:1:root:/root:/bin/sh"[..], "root=0"),
            (b"root:x:0", "root=0"),
            (b"a:x:1\nb::2:\nc:!:3:a,b\n", "a=1 b=2 c=3"),
            // The first line of a name counts, but only one with a number.
            (b"a:x:1\na:x:2", "a=1"),
            (b"a:x:\na:x:-1\na:x:2\na:x:3", "a=2"),
            // Bytes that aren't text, and signs further in.
            (b"l\xffst:x:9\na+-#:x:8", r"a+-#=8 l\xffst=9"),
            // Capitals and spaces are a part of the name.
            (b"Web:x:1\n a b :x:2", " a b =2 Web=1"),
            // Nobody: an empty line or name, a comment, NIS, and no number.
            (b"", ""),
            (b"\n\n:x:7", ""),
            (b"#a:x:1\n+a:x:2\n-a:x:3\n+", ""),
            (b"a\nb:x\nc:4\nd:x:4294967296\ne:x: 5\nf:6:x", ""),
            // A `\r` at the end of a line belongs to its last field.
            (b"a:x:1:\r\nb:x:2\r\n", "a=1"),
        ] {
            assert_eq!(all(text), want, "{}", text.escape_ascii());
        }
    }

    /// A target with only `etc`, in which MAKE puts files: the numbers of the user and of the
    /// group `a`, and why something couldn't be read.
    fn read(name: &str, make: fn(&Path)) -> (Option<u32>, Option<u32>, Option<String>) {
        let tmp = Tmp::new(&format!("ids-{name}"));
        let etc = tmp.0.join("etc");
        fs::create_dir(&etc).unwrap();
        make(&etc);
        let ids = Ids::read(&mut unchecked(&tmp.0));
        (ids.user(b"a"), ids.group(b"a"), ids.unread)
    }

    #[test]
    fn users_and_groups_are_read_from_their_own_files() {
        // autorewritten
        let both = |etc: &Path| {
            fs::write(etc.join("passwd"), "a:x:1:3").unwrap();
            fs::write(etc.join("group"), "a:x:2:").unwrap();
        };
        assert_eq!(read("both", both), (Some(1), Some(2), None));
        // One that isn't there has no names, and that is nothing to tell of.
        let users = |etc: &Path| fs::write(etc.join("passwd"), "a:x:1:3").unwrap();
        assert_eq!(read("users", users), (Some(1), None, None));
        assert_eq!(read("none", |_| ()), (None, None, None));
        let no_etc = |etc: &Path| fs::remove_dir(etc).unwrap();
        assert_eq!(read("no-etc", no_etc), (None, None, None));
    }

    #[test]
    fn a_file_of_just_the_largest_size_is_read() {
        let full = |etc: &Path| {
            // The rest is one line without a name, which is passed over quickly.
            fs::write(etc.join("group"), "a:x:2:\n:").unwrap();
            let group = fs::File::options().write(true).open(etc.join("group"));
            group.unwrap().set_len(16 << 20).unwrap();
        };
        assert_eq!(read("full", full), (None, Some(2), None));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_told_of() {
        // autorewritten
        // As a link it could lead out of the target.
        let link = |etc: &Path| {
            fs::write(etc.join("other"), "a:x:1:3").unwrap();
            symlink("other", etc.join("passwd")).unwrap();
            fs::write(etc.join("group"), "a:x:2:").unwrap();
        };
        let why = "/etc/passwd: not a regular file";
        assert_eq!(read("link", link), (None, Some(2), Some(why.into())));

        let neither = |etc: &Path| {
            fs::create_dir(etc.join("passwd")).unwrap();
            let long = fs::File::create(etc.join("group")).unwrap();
            long.set_len((16 << 20) + 1).unwrap();
        };
        let why = "/etc/passwd: not a regular file; /etc/group: over 16777216 bytes long";
        assert_eq!(read("neither", neither), (None, None, Some(why.into())));
    }
}
