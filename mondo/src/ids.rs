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

    #[test]
    fn a_name_wins_over_the_number_it_looks_like() {
        let ids = Ids {
            users: HashMap::from([(b"web".to_vec(), 7), (b"12".to_vec(), 9)]),
            groups: HashMap::new(),
            unread: None,
        };
        let user = |n: &[u8]| ids.user(n);
        assert_eq!(
            [user(b"web"), user(b"12"), user(b"13")],
            [Some(7), Some(9), Some(13)]
        );
        assert_eq!([user(b"+13"), user(b""), user(b"4294967296")], [None; 3]);
        assert_eq!(ids.group(b"web"), None);
    }
    #[test]
    fn the_first_line_of_a_name_counts_and_odd_lines_do_not() {
        let t = parse(
            b"root:x:0:0:root:/root:/bin/sh\nweb:x:33:33\nweb:x:34:1\n+nis:x:5:5\n\n\
              :x:7:7\nbad:x:-1:0\nbig:x:4294967296:0\nshort:x\n#no:x:8:8\nl\xffst:x:9:",
        );
        let mut all: Vec<_> = t.into_iter().collect();
        all.sort();
        let want = [(&b"l\xffst"[..], 9), (b"root", 0), (b"web", 33)];
        assert_eq!(all, want.map(|(n, i)| (n.to_vec(), i)));
    }
}
