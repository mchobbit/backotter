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

    fn clean(name: &[u8]) -> RelPath {
        RelPath::clean(name).unwrap()
    }

    /// Why NAME is refused.
    fn refused(name: &[u8]) -> String {
        RelPath::clean(name).unwrap_err()
    }

    const EMPTY: &str = "an empty name";
    const NUL: &str = "a name with a NUL byte";
    const DOT_DOT: &str = "a name with a \"..\" component";
    const LONG_PART: &str = "a name with a component over 255 bytes";
    const LONG: &str = "a name of 4096 bytes or more";

    #[test]
    fn a_name_loses_what_does_not_change_the_file_it_names() {
        // autorewritten
        for (name, want) in [
            (&b"/etc/fstab"[..], &b"etc/fstab"[..]),
            (b"./a//b/./c/", b"a/b/c"),
            (b"///a/.", b"a"),
        ] {
            assert_eq!(clean(name).bytes(), want);
        }
        // Names like any other, though they have dots, blanks or odd bytes.
        for same in [&b"..a/b.."[..], b".../.a", b" /. / .", b"a\n\xff b"] {
            assert_eq!(clean(same).bytes(), same);
        }
    }

    #[test]
    fn the_root_is_what_has_no_component_left() {
        for root in [&b"."[..], b"/", b"./", b"///", b"/./."] {
            assert_eq!(clean(root), RelPath::default());
        }
        assert!(RelPath::default().is_root());
        assert_eq!(RelPath::default().bytes(), b"");
        assert!(!clean(b"a").is_root());
    }

    #[test]
    fn a_name_that_could_leave_the_tree_or_cannot_be_made_is_refused() {
        assert_eq!(refused(b""), EMPTY);
        for name in [&b"\0"[..], b"a\0b", b"a/\0"] {
            assert_eq!(refused(name), NUL);
        }
        for name in [&b".."[..], b"/../etc", b"a/../b", b"a/..", b"./.."] {
            assert_eq!(refused(name), DOT_DOT);
        }
    }

    /// A name of LEN bytes in short components, with nothing to clean.
    fn long(len: usize) -> Vec<u8> {
        let mut name = b"a/".repeat(len / 2);
        name.truncate(len - 1);
        name.push(b'b');
        name
    }

    #[test]
    fn the_limits_are_linux_s_and_of_the_cleaned_name() {
        // autorewritten
        assert_eq!(clean(&[b'a'; 255]).bytes(), [b'a'; 255]);
        assert_eq!(refused(&[b'a'; 256]), LONG_PART);

        let most = long(4095);
        assert_eq!(clean(&most).bytes(), most);
        assert_eq!(refused(&long(4096)), LONG);
        // What goes doesn't count, wherever it is.
        let slashes = b"/".repeat(5000);
        for name in [[&slashes, &most[..]], [&most, &slashes], [&most, b"//./"]] {
            assert_eq!(clean(&name.concat()).bytes(), most);
        }
    }

    #[test]
    fn of_two_faults_a_nul_is_told_or_else_the_first() {
        // autorewritten
        let part = &[b'a'; 256][..];
        for (name, want) in [
            ([b"../", part, b"/\0"], NUL),
            ([&long(4096), b"", b"\0"], NUL),
            ([b"../", part, b""], DOT_DOT),
            ([part, b"/", b".."], LONG_PART),
            // The length is looked at after each component, not at the end.
            ([&long(4095), b"/", b".."], DOT_DOT),
            ([&long(4096), b"/", b".."], LONG),
            ([&long(4000), b"/", part], LONG_PART),
            ([&long(4000), b"/", &part[1..]], LONG),
            ([&long(4096), b"/", part], LONG),
        ] {
            assert_eq!(refused(&name.concat()), want);
        }
    }

    #[test]
    fn split_gives_the_directory_and_the_last_component() {
        assert_eq!(clean(b"a/b/cd").split(), Some((&b"a/b"[..], &b"cd"[..])));
        assert_eq!(clean(b"a").split(), Some((&b""[..], &b"a"[..])));
        assert_eq!(clean(b"/").split(), None);
    }

    /// So a directory comes before what is in it.
    #[test]
    fn paths_are_in_the_order_of_their_bytes() {
        let sorted = [&b"/"[..], b"a", b"a.b", b"a/b", b"a0", b"b"].map(clean);
        assert!(sorted.is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn a_shown_name_cannot_forge_a_line_or_another_name() {
        // autorewritten
        for (name, want) in [
            (&b""[..], ""),
            (b"a\nb\x1b\\\xff", r"a\012b\033\\\377"),
            // Always three digits: the last 1 is the name's own.
            (b"\x011\x7f", r"\0011\177"),
            // Of what isn't UTF-8 only the bad bytes: one at the start, one
            // cut off, a surrogate, a slash spelled too long.
            (b"\xc3(", r"\303("),
            (b"a\xe2\x80", r"a\342\200"),
            (b"\xed\xa0\x80", r"\355\240\200"),
            (b"\xc0\xaf", r"\300\257"),
        ] {
            assert_eq!(show(name), want);
        }
        // A control character past ASCII, one written from right to left, one
        // without a width, and one of four bytes.
        let name = "\u{e9}\u{85}\u{202e}b\u{200b}\u{e0001}";
        let want = "\u{e9}\\302\\205\\342\\200\\256b\\342\\200\\213\\363\\240\\200\\201";
        assert_eq!(show(name.as_bytes()), want);
        // What can be seen stays, U+FFFD too: it isn't a bad byte.
        let seen = "a \"b\"'\u{a0}e\u{300}\u{fffc}\u{fffd}\u{e000}\u{1f600}";
        assert_eq!(show(seen.as_bytes()), seen);
    }

    #[test]
    fn a_path_is_shown_absolute_and_escaped() {
        assert_eq!(clean(b"/").show(), "/");
        assert_eq!(clean(b"./a\n/b\\").show(), r"/a\012/b\\");
    }

    #[test]
    fn unseen_has_these_characters_and_no_others() {
        // autorewritten
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for c in ('\0'..=char::MAX).filter(|&c| unseen(c)).map(u32::from) {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == c => *last = c,
                _ => runs.push((c, c)),
            }
        }
        let want = [
            (0xad, 0xad),
            (0x34f, 0x34f),
            (0x61c, 0x61c),
            (0x115f, 0x1160),
            (0x17b4, 0x17b5),
            (0x180b, 0x180f),
            (0x200b, 0x200f),
            (0x2028, 0x202e),
            (0x2060, 0x206f),
            (0x3164, 0x3164),
            (0xfe00, 0xfe0f),
            (0xfeff, 0xfeff),
            (0xffa0, 0xffa0),
            (0xfff0, 0xfffb),
            (0xe0000, 0xe0fff),
        ];
        assert_eq!(runs, want);
    }

    #[test]
    fn no_slash_takes_the_leading_slashes_only() {
        // autorewritten
        for (path, want) in [
            (&b"///a//b/"[..], &b"a//b/"[..]),
            (b"/a", b"a"),
            (b"./a", b"./a"),
            (b"//", b""),
            (b"", b""),
        ] {
            assert_eq!(no_slash(path), want);
        }
    }

    #[test]
    fn acl_tags_are_in_the_kernel_s_order() {
        use AclTag::{Group, GroupObj, Mask, Other, User, UserObj};
        let sorted = [UserObj, User, GroupObj, Group, Mask, Other];
        assert!(sorted.is_sorted_by(|a, b| a < b));
    }
}
