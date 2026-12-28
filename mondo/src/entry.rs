//! One member of a file set, in the form both formats share: the readers
//! make these, the writer takes them.

use std::fmt::Write as _;

/// Linux's own limits; a longer name can't be made on the target.
pub const PATH_MAX: usize = 4096;
pub const NAME_MAX: usize = 255;

/// A path below the target, checked: relative, no empty, `.` or `..`
/// component, no NUL, within Linux's limits.  Empty is the root itself.
///
/// Only `clean` makes one from a name, so no code past the readers sees a
/// path that could leave the tree by its spelling.  (Symbolic links on the
/// way are the opener's part: `sys::open_dir_beneath`.)
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct RelPath(Vec<u8>);

impl RelPath {
    /// NAME as an archive or a list has it: leading slashes, doubled ones
    /// and `.` components go, since they name the same file.
    ///
    /// # Errors
    ///
    /// A `..` component, a NUL, or a name Linux can't hold.  `..` is never
    /// resolved: no backup of Mondo's own has one.
    pub fn clean(name: &[u8]) -> Result<Self, String> {
        // autorewritten
        if name.is_empty() {
            return Err("an empty name".into());
        }
        if name.contains(&0) {
            return Err("a name with a NUL byte".into());
        }
        // The limit is checked at each component, so a hostile name of any
        // length takes little more memory than the longest good one.
        let mut path = Vec::with_capacity(name.len().min(PATH_MAX));
        for part in name.split(|&b| b == b'/') {
            if part.is_empty() || part == b"." {
                continue;
            }
            if part == b".." {
                return Err("a name with a \"..\" component".into());
            }
            if part.len() > NAME_MAX {
                return Err(format!("a name with a component over {NAME_MAX} bytes"));
            }
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(part);
            // Linux counts the NUL at the end too.
            if path.len() >= PATH_MAX {
                return Err(format!("a name of {PATH_MAX} bytes or more"));
            }
        }
        Ok(Self(path))
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The directory and the last component; `None` for the root.
    pub fn split(&self) -> Option<(&[u8], &[u8])> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.iter().rposition(|&b| b == b'/') {
            Some(slash) => (&self.0[..slash], &self.0[slash + 1..]),
            None => (b"", &self.0),
        })
    }

    /// For people: absolute, as on the source, odd bytes escaped.
    pub fn show(&self) -> String {
        format!("/{}", show(&self.0))
    }
}

/// Whether nobody sees C, or it changes the order of what is around it: such
/// a character makes one name look like another.
///
/// These are the ones Unicode lets a font ignore
/// (`Default_Ignorable_Code_Point`), but for a few of shorthand and musical
/// notation, and with the line separators and the annotation marks.
/// testvm/mondo/judge.py has the same list.
pub(crate) fn unseen(c: char) -> bool {
    // autorewritten
    matches!(c,
        '\u{ad}'                    // soft hyphen
        | '\u{34f}'                 // combining grapheme joiner
        | '\u{61c}'                 // Arabic letter mark, a mark of direction
        | '\u{115f}' | '\u{1160}'   // Hangul fillers
        | '\u{17b4}' | '\u{17b5}'   // Khmer inherent vowels
        | '\u{180b}'..='\u{180f}'   // Mongolian variation selectors, vowel separator
        | '\u{200b}'..='\u{200f}'   // no width, joiners, marks of direction
        | '\u{2028}'..='\u{202e}'   // line and paragraph separators, direction
        | '\u{2060}'..='\u{206f}'   // word joiner, unseen operators, direction
        | '\u{3164}'                // Hangul filler
        | '\u{fe00}'..='\u{fe0f}'   // variation selectors
        | '\u{feff}'                // byte order mark
        | '\u{ffa0}'                // Hangul filler, half as wide
        | '\u{fff0}'..='\u{fffb}'   // unassigned, then annotation marks
        | '\u{e0000}'..='\u{e0fff}' // tags, variation selectors, unassigned
    )
}

/// NAME for a terminal: what isn't UTF-8, is a control character or can't be
/// seen as `\ooo`, a backslash doubled, so a name can't forge a line or an
/// escape sequence and no two names are shown alike.
pub fn show(name: &[u8]) -> String {
    // autorewritten
    let mut out = String::new();
    for chunk in name.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\\' {
                out.push_str(r"\\");
            } else if c.is_control() || unseen(c) {
                push_octal(&mut out, c.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                out.push(c);
            }
        }
        push_octal(&mut out, chunk.invalid());
    }
    out
}

/// Three digits each, so that a digit after one isn't taken for a part of it.
fn push_octal(out: &mut String, bytes: &[u8]) {
    for b in bytes {
        let _ = write!(out, "\\{b:03o}"); // a String takes everything
    }
}

/// PATH without the slashes it starts with, as the report has paths.
pub fn no_slash(mut path: &[u8]) -> &[u8] {
    while let Some(rest) = path.strip_prefix(b"/") {
        path = rest;
    }
    path
}

/// A time as the kernel holds it: before 1970 SEC is negative and NSEC
/// still counts forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Time {
    pub sec: i64,
    pub nsec: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Its data come from the reader that gave the entry.
    File,
    /// Another name of a file seen earlier in the same set: `Entry::file`
    /// says which.  TO is the name the data came with, for the report; it
    /// may be another file's by now.
    HardLink {
        to: RelPath,
    },
    Dir,
    /// The target's own bytes, never looked at or changed.
    Symlink {
        target: Vec<u8>,
    },
    Char {
        major: u32,
        minor: u32,
    },
    Block {
        major: u32,
        minor: u32,
    },
    Fifo,
    Socket,
}

/// An ACL entry by name, as `getfacl` prints it and star stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclEntry {
    pub tag: AclTag,
    /// The name (or number) of a `User` or `Group` entry.
    pub who: Option<Vec<u8>>,
    /// star's own idea of WHO's number.  star gets it wrong for names that
    /// end in digits, so it only counts where the name isn't known.
    pub hint: Option<u32>,
    /// r 4, w 2, x 1.
    pub perm: u8,
}

/// In the kernel's own order, which an ACL is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AclTag {
    UserObj,
    User,
    GroupObj,
    Group,
    Mask,
    Other,
}

/// An extended attribute: its full name (`user.x`) and its value.
pub type Xattr = (Vec<u8>, Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: RelPath,
    pub kind: Kind,
    /// The same number for each name of one file, and for no other file of
    /// its set (or of the big files).  `None`: it can't have other names.
    pub file: Option<u64>,
    /// Of a `HardLink`: the backup can give the file's data here too, should
    /// there be nothing to link to.
    pub has_data: bool,
    pub uid: u32,
    pub gid: u32,
    /// The 07777 bits; the type is `kind`.
    pub mode: u32,
    pub mtime: Time,
    /// afio keeps none: `None`, and the writer uses `mtime`, as afio does.
    pub atime: Option<Time>,
    /// star's, as the ACLs are; an afio set's are in Mondo's lists.
    pub xattrs: Vec<Xattr>,
    pub acl_access: Vec<AclEntry>,
    pub acl_default: Vec<AclEntry>,
    /// The file's own length where the format records it (not for a
    /// compressed afio member).
    pub size: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(s: &[u8]) -> Vec<u8> {
        RelPath::clean(s).unwrap().bytes().to_vec()
    }

    #[test]
    fn a_name_loses_what_does_not_change_the_file_it_names() {
        assert_eq!(clean(b"/etc/fstab"), b"etc/fstab");
        assert_eq!(clean(b"./a//b/./c/"), b"a/b/c");
        assert_eq!(clean(b"a\n\xff b"), b"a\n\xff b");
        for root in [&b"."[..], b"/", b"./", b"///"] {
            assert!(RelPath::clean(root).unwrap().is_root());
        }
        assert_eq!(clean(b"..a/b.."), b"..a/b..");
    }

    #[test]
    fn a_name_that_could_leave_the_tree_or_cannot_be_made_is_refused() {
        for bad in [&b""[..], b"..", b"/../etc", b"a/../b", b"a/..", b"a\0b"] {
            assert!(RelPath::clean(bad).is_err(), "{bad:?}");
        }
        assert!(RelPath::clean(&[b'a'; NAME_MAX]).is_ok());
        assert!(RelPath::clean(&[b'a'; NAME_MAX + 1]).is_err());
        assert!(RelPath::clean(&b"ab/".repeat(PATH_MAX / 3)).is_ok());
        assert!(RelPath::clean(&b"ab/".repeat(PATH_MAX / 3 + 1)).is_err());
    }

    #[test]
    fn split_gives_the_directory_and_the_last_component() {
        let p = |s: &[u8]| RelPath::clean(s).unwrap();
        assert_eq!(p(b"a/b/c").split(), Some((&b"a/b"[..], &b"c"[..])));
        assert_eq!(p(b"a").split(), Some((&b""[..], &b"a"[..])));
        assert_eq!(p(b"/").split(), None);
    }

    #[test]
    fn a_shown_name_cannot_forge_a_line_or_another_name() {
        assert_eq!(show(b"a\nb\x1b\\\xff"), "a\\012b\\033\\\\\\377");
        assert_eq!(show("caf\u{e9}\u{85}".as_bytes()), "caf\u{e9}\\302\\205");
        assert_eq!(RelPath::clean(b"/").unwrap().show(), "/");
        // Written from right to left, and one without a width.
        let name = "a\u{202e}b\u{200b}".as_bytes();
        assert_eq!(show(name), "a\\342\\200\\256b\\342\\200\\213");
    }
}
