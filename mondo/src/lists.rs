//! Mondo's lists: the names of each set, and `getfattr`'s and `getfacl`'s
//! output for them, one block a file.  Read as streams, since the ACL list
//! has a block for nearly every file.

use crate::entry::{AclEntry, AclTag, Xattr, no_slash, show};
use crate::report::{Code, Item};
use std::io::{self, BufRead, Read};

/// The longest line: a 64 KiB value in hex, its name, and room.
pub const LINE_MAX: usize = 1 << 20;
/// The most one file's block may take.
pub const BLOCK_MAX: usize = 16 << 20;
/// The largest `filelist.N` taken; its names are held for the comparison
/// with the set.  The largest seen in a real backup is 1.3 MB.
pub const FILELIST_MAX: u64 = 256 << 20;
/// The most names in one file list: a list of empty lines would take many
/// times its own size.
pub const NAMES_MAX: usize = 4 << 20;

/// Linux's own limits: one attribute's name, and all of a file's together
/// with a NUL each (`XATTR_NAME_MAX`, `XATTR_LIST_MAX`).
const ATTR_NAME_MAX: usize = 255;
const ATTR_NAMES_MAX: usize = 64 << 10;

/// The names of a file list, as they are: one a line, nothing escaped.
///
/// # Errors
///
/// It can't be read, is over `FILELIST_MAX`, or has over `NAMES_MAX` names.
pub fn names(r: &mut dyn BufRead) -> Result<Vec<Vec<u8>>, String> {
    // autorewritten
    let mut names = Vec::new();
    let mut lines = Lines::new(r);
    let mut left = usize::try_from(FILELIST_MAX).unwrap_or(usize::MAX);
    loop {
        let name = match lines.next(left)? {
            Line::Is(name) => name,
            Line::TooLong => return Err(format!("it is over {FILELIST_MAX} bytes")),
            Line::End => return Ok(names),
        };
        if names.len() == NAMES_MAX {
            return Err(format!("it has over {NAMES_MAX} names"));
        }
        left = left.saturating_sub(name.len() + 1);
        names.push(name);
    }
}

/// One file's extended attributes, from `getfattr --en=hex -m - -h -d`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XattrBlock {
    /// Unescaped, as the list has it: no leading slash, but `/` itself.
    pub path: Vec<u8>,
    pub attrs: Vec<Xattr>,
}

/// One file's ACL, from `getfacl --all-effective -P`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclBlock {
    /// As `XattrBlock::path`.
    pub path: Vec<u8>,
    /// Names, or numbers where the source had no name.
    pub owner: Vec<u8>,
    pub group: Vec<u8>,
    pub access: Vec<AclEntry>,
    pub default: Vec<AclEntry>,
}

pub struct XattrList<R: BufRead> {
    blocks: Blocks<R>,
}

impl<R: BufRead> XattrList<R> {
    pub fn new(r: R) -> Self {
        Self {
            blocks: Blocks::new(r),
        }
    }

    /// The next block, `None` at the end.
    ///
    /// # Errors
    ///
    /// `Block` for a block that can't be used, `End` where the list can't be
    /// read any further.
    pub fn block(&mut self) -> Result<Option<XattrBlock>, ListError> {
        // autorewritten
        let Some((path, lines)) = self.blocks.next()? else {
            return Ok(None);
        };
        match xattrs_of_one_file(&lines) {
            Ok(attrs) => Ok(Some(XattrBlock { path, attrs })),
            Err(text) => Err(ListError::Block {
                path: Some(path),
                text,
            }),
        }
    }
}

fn xattrs_of_one_file(lines: &[Vec<u8>]) -> Result<Vec<Xattr>, String> {
    // autorewritten
    let attrs = lines
        .iter()
        .map(|l| xattr(l))
        .collect::<Result<Vec<_>, _>>()?;
    let names: usize = attrs.iter().map(|(name, _)| name.len() + 1).sum();
    if names > ATTR_NAMES_MAX {
        return Err("more attributes than a file can have".into());
    }
    Ok(attrs)
}

pub struct AclList<R: BufRead> {
    blocks: Blocks<R>,
}

impl<R: BufRead> AclList<R> {
    pub fn new(r: R) -> Self {
        Self {
            blocks: Blocks::new(r),
        }
    }

    /// The next block, `None` at the end.
    ///
    /// # Errors
    ///
    /// As `XattrList::block`.
    pub fn block(&mut self) -> Result<Option<AclBlock>, ListError> {
        // autorewritten
        let Some((path, lines)) = self.blocks.next()? else {
            return Ok(None);
        };
        let mut block = AclBlock {
            path,
            owner: Vec::new(),
            group: Vec::new(),
            access: Vec::new(),
            default: Vec::new(),
        };
        match lines.iter().try_for_each(|l| block.add(l)) {
            Ok(()) => Ok(Some(block)),
            Err(text) => Err(ListError::Block {
                path: Some(block.path),
                text,
            }),
        }
    }
}

impl AclBlock {
    /// Takes in one line of the block, as `getfacl` wrote it.
    fn add(&mut self, line: &[u8]) -> Result<(), String> {
        // autorewritten
        if let Some(name) = line.strip_prefix(b"# owner: ") {
            self.owner = unescape(name);
        } else if let Some(name) = line.strip_prefix(b"# group: ") {
            self.group = unescape(name);
        } else if line.starts_with(b"#") {
            // `# flags:`, which the archive's own mode has.
        } else {
            // What the mask leaves of the entry comes after a tab.
            let entry = line.split(|&b| b == b'\t').next().unwrap_or_default();
            match entry.strip_prefix(b"default:") {
                Some(entry) => self.default.push(acl_entry(entry)?),
                None => self.access.push(acl_entry(entry)?),
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListError {
    /// This block can't be used; the next one can be asked for.  The path,
    /// where it was readable.
    Block { path: Option<Vec<u8>>, text: String },
    /// The list can't be read any further.
    End(String),
}

impl ListError {
    /// For the report; LIST is `xattr` or `ACL`, which don't cost the same:
    /// the xattr list has capabilities, labels and the ACLs too.
    pub fn item(self, list: &str) -> Item {
        let (path, text) = match self {
            Self::Block { path, text } => (path, format!("in the {list} list: {text}")),
            Self::End(e) => (None, format!("the rest of the {list} list is lost: {e}")),
        };
        match path {
            Some(p) => Item::about(Code::ListDamaged, no_slash(&p), text),
            None => Item::general(Code::ListDamaged, text),
        }
    }
}

/// LIST, `xattr` or `ACL`, can't be opened.
pub fn unread(list: &str, e: &io::Error) -> Item {
    Item::general(
        Code::ListDamaged,
        format!("the {list} list can't be read: {e}"),
    )
}

/// One entry of an ACL text: a line of `getfacl`'s (without `default:` and
/// the `#effective` part) or what star has between commas.  A fourth field is
/// star's number.
///
/// # Errors
///
/// An entry that isn't one.
pub fn acl_entry(text: &[u8]) -> Result<AclEntry, String> {
    parse_acl_entry(text).ok_or_else(|| format!("\"{}\" isn't an ACL entry", show_start(text)))
}

/// TAG:WHO:PERM or TAG:WHO:PERM:NUMBER, and nothing looser.
fn parse_acl_entry(text: &[u8]) -> Option<AclEntry> {
    // autorewritten
    let mut fields = text.split(|&b| b == b':');
    let (tag, who, perm) = (fields.next()?, fields.next()?, fields.next()?);
    let hint = match fields.next() {
        Some(number) => Some(parse_number(number)?),
        None => None,
    };
    if fields.next().is_some() {
        return None;
    }
    let tag = match (tag, who) {
        (b"user", b"") => AclTag::UserObj,
        (b"user", _) => AclTag::User,
        (b"group", b"") => AclTag::GroupObj,
        (b"group", _) => AclTag::Group,
        (b"mask", b"") => AclTag::Mask,
        (b"other", b"") => AclTag::Other,
        _ => return None,
    };
    // `rwx`, with a `-` for each one that is missing.
    let &[r, w, x] = perm else {
        return None;
    };
    let bit = |got: u8, letter: u8, value: u8| match got {
        b'-' => Some(0),
        _ if got == letter => Some(value),
        _ => None,
    };
    Some(AclEntry {
        tag,
        who: (!who.is_empty()).then(|| unescape(who)),
        hint,
        perm: bit(r, b'r', 4)? | bit(w, b'w', 2)? | bit(x, b'x', 1)?,
    })
}

/// Digits only: `parse` alone would take a `+` too.
fn parse_number(text: &[u8]) -> Option<u32> {
    if !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// A line of `getfattr`'s: NAME=VALUE, an `=` in the name escaped.
fn xattr(line: &[u8]) -> Result<Xattr, String> {
    // autorewritten
    let mut halves = line.splitn(2, |&b| b == b'=');
    let name = unescape(halves.next().unwrap_or_default());
    let value = halves.next().unwrap_or_default();
    // Every name has its class before a dot.
    if !name.contains(&b'.') || name.starts_with(b".") {
        return Err(format!("\"{}\" isn't an attribute", show_start(&name)));
    }
    if name.len() > ATTR_NAME_MAX {
        return Err(format!(
            "an attribute with a name over {ATTR_NAME_MAX} bytes"
        ));
    }
    let value = match value {
        [] => Some(Vec::new()),
        [b'0', b'x' | b'X', hex @ ..] => unhex(hex),
        [b'0', b's' | b'S', base64 @ ..] => unbase64(base64),
        [b'"', text @ .., b'"'] => Some(unquote(text)),
        _ => None,
    };
    match value {
        Some(value) => Ok((name, value)),
        None => Err(format!("the value of {} makes no sense", show(&name))),
    }
}

/// The start of TEXT, as much as a message has room for.
fn show_start(text: &[u8]) -> String {
    show(&text[..text.len().min(100)])
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    // autorewritten
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    if text.len() % 2 == 1 {
        return None;
    }
    text.chunks_exact(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

/// The `=` at the end may be missing.
fn unbase64(text: &[u8]) -> Option<Vec<u8>> {
    // autorewritten
    let digit = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let text = text
        .strip_suffix(b"==")
        .or(text.strip_suffix(b"="))
        .unwrap_or(text);
    // The six bits of a digit on its own don't make a byte.
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    for digits in text.chunks(4) {
        let mut bits = 0;
        for &b in digits {
            bits = bits << 6 | u32::from(digit(b)?);
        }
        bits <<= 6 * (4 - digits.len());
        // Three bytes, below an empty one; N digits fill N - 1 of them.
        out.extend_from_slice(&bits.to_be_bytes()[1..digits.len()]);
    }
    Some(out)
}

/// The text between a value's quotes: `\"` too, and what `unescape` takes.
fn unquote(text: &[u8]) -> Vec<u8> {
    undo_escapes(text, b"\\\"")
}

/// A name with its escapes undone: `getfattr` writes `\ooo` for a
/// backslash, `getfacl` `\\`.  Any other backslash stays.
fn unescape(text: &[u8]) -> Vec<u8> {
    undo_escapes(text, b"\\")
}

/// Undoes `\ooo`, and a backslash before any byte of LITERAL.  Any other
/// backslash stays.
fn undo_escapes(mut text: &[u8], literal: &[u8]) -> Vec<u8> {
    // autorewritten
    let mut out = Vec::with_capacity(text.len());
    loop {
        let (byte, rest) = match text {
            [] => return out,
            [
                b'\\',
                a @ b'0'..=b'3',
                b @ b'0'..=b'7',
                c @ b'0'..=b'7',
                rest @ ..,
            ] => ((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'), rest),
            [b'\\', c, rest @ ..] if literal.contains(c) => (*c, rest),
            [c, rest @ ..] => (*c, rest),
        };
        out.push(byte);
        text = rest;
    }
}

enum Line {
    /// Without its newline.
    Is(Vec<u8>),
    /// It has been passed over.
    TooLong,
    End,
}

/// The lines of R, none longer than asked for.
struct Lines<R: BufRead> {
    r: R,
}

impl<R: BufRead> Lines<R> {
    fn new(r: R) -> Self {
        Self { r }
    }

    fn next(&mut self, max: usize) -> Result<Line, String> {
        // autorewritten
        let mut line = Vec::new();
        // Room for the longest line and its newline.
        let room = (max as u64).saturating_add(1);
        self.r
            .by_ref()
            .take(room)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Ok(Line::End);
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > max {
            self.r.skip_until(b'\n').map_err(|e| e.to_string())?;
            return Ok(Line::TooLong);
        }
        Ok(Line::Is(line))
    }
}

/// What both lists have in common: `# file: PATH`, lines, an empty line.
struct Blocks<R: BufRead> {
    lines: Lines<R>,
    /// The next block's first line, met where this one's end was missing.
    early: Option<Vec<u8>>,
    /// The read error that ended the list for good.
    ended: Option<String>,
}

/// A path, and the lines about it.
type Block = (Vec<u8>, Vec<Vec<u8>>);

const FILE: &[u8] = b"# file: ";

impl<R: BufRead> Blocks<R> {
    fn new(r: R) -> Self {
        Self {
            lines: Lines::new(r),
            early: None,
            ended: None,
        }
    }

    /// The next block, `None` at the end of the list.
    fn next(&mut self) -> Result<Option<Block>, ListError> {
        // autorewritten
        if let Some(e) = &self.ended {
            return Err(ListError::End(e.clone()));
        }
        let Some(path) = self.path()? else {
            return Ok(None);
        };
        let mut lines = Vec::new();
        // What the block takes in memory: each line has its `Vec` too.
        let mut cost = path.len();
        loop {
            match self.line_of_block(Some(&path))? {
                Line::Is(line) => {
                    cost += line.len() + size_of::<Vec<u8>>();
                    if cost > BLOCK_MAX {
                        return Err(self.give_up(Some(path), "more than a file can have".into()));
                    }
                    lines.push(line);
                }
                Line::TooLong => {
                    return Err(self.give_up(Some(path), "a line that is too long".into()));
                }
                Line::End => return Ok(Some((path, lines))),
            }
        }
    }

    /// The path a block starts with, `None` at the end of the list.
    fn path(&mut self) -> Result<Option<Vec<u8>>, ListError> {
        // autorewritten
        let line = loop {
            match self.line(None)? {
                Line::Is(line) if line.is_empty() => {}
                Line::Is(line) => break line,
                Line::TooLong => {
                    return Err(self.give_up(None, "a line that is too long".into()));
                }
                Line::End => return Ok(None),
            }
        };
        match line.strip_prefix(FILE) {
            // The leading slash is taken off, and some versions then leave
            // nothing of `/` (Rocky Linux 10's), others a dot.
            Some(b"") => Ok(Some(b"/".to_vec())),
            Some(path) => Ok(Some(unescape(path))),
            None => {
                let start = show_start(&line);
                let text = format!("\"{start}\" where a file's name should be");
                Err(self.give_up(None, text))
            }
        }
    }

    /// A block's next line.  `End` is an empty line, the next block's first
    /// line (kept for it), or the list's end.
    fn line_of_block(&mut self, path: Option<&[u8]>) -> Result<Line, ListError> {
        Ok(match self.line(path)? {
            Line::Is(line) if line.is_empty() => Line::End,
            Line::Is(line) if line.starts_with(FILE) => {
                self.early = Some(line);
                Line::End
            }
            line => line,
        })
    }

    /// The list's next line.  A read error names PATH, the file whose block
    /// it cuts.
    fn line(&mut self, path: Option<&[u8]>) -> Result<Line, ListError> {
        // autorewritten
        if let Some(line) = self.early.take() {
            return Ok(Line::Is(line));
        }
        self.lines.next(LINE_MAX).map_err(|e| {
            let e = match path {
                Some(path) => format!("{e}, within what it says of {}", show(path)),
                None => e,
            };
            self.ended = Some(e.clone());
            ListError::End(e)
        })
    }

    /// Passes over the rest of a block that can't be used, and says why.
    fn give_up(&mut self, path: Option<Vec<u8>>, why: String) -> ListError {
        // A read error here is what the next block gets.
        while let Ok(Line::Is(_) | Line::TooLong) = self.line_of_block(None) {}
        ListError::Block { path, text: why }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Debug;
    use std::io::{BufReader, ErrorKind};

    macro_rules! fixture {
        ($name:literal) => {
            &include_bytes!(concat!("../tests/fixtures/lists/", $name))[..]
        };
    }

    const MIB: usize = 1 << 20;

    // ---- Reading, and what to expect ----

    type Answers<T> = Vec<Result<T, ListError>>;

    /// Every answer up to the end of the list, or of what can be read of it.
    fn all<T>(mut next: impl FnMut() -> Result<Option<T>, ListError>) -> Answers<T> {
        // autorewritten
        let mut answers = Vec::new();
        while let Some(answer) = next().transpose() {
            let last = matches!(answer, Err(ListError::End(_)));
            answers.push(answer);
            if last {
                break;
            }
        }
        answers
    }

    fn blocks(list: &[u8]) -> Answers<Block> {
        let mut l = Blocks::new(list);
        all(|| l.next())
    }

    fn xattrs(list: &[u8]) -> Answers<XattrBlock> {
        let mut l = XattrList::new(list);
        all(|| l.block())
    }

    fn acls(list: &[u8]) -> Answers<AclBlock> {
        let mut l = AclList::new(list);
        all(|| l.block())
    }

    /// The blocks of a list that has nothing wrong.
    fn good<T: Debug>(answers: Answers<T>) -> Vec<T> {
        answers.into_iter().map(Result::unwrap).collect()
    }

    fn block(path: &str, lines: &[&str]) -> Block {
        let lines = lines.iter().map(|l| l.as_bytes().to_vec()).collect();
        (path.into(), lines)
    }

    fn refused<T>(path: &str, text: &str) -> Result<T, ListError> {
        Err(ListError::Block {
            path: Some(path.into()),
            text: text.into(),
        })
    }

    fn refused_nameless<T>(text: &str) -> Result<T, ListError> {
        Err(ListError::Block {
            path: None,
            text: text.into(),
        })
    }

    fn lost<T>(text: &str) -> Result<T, ListError> {
        Err(ListError::End(text.into()))
    }

    /// Gives its pieces and errors one by one, then nothing.
    struct Steps<const N: usize>(std::array::IntoIter<io::Result<&'static str>, N>);

    impl<const N: usize> Read for Steps<N> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let piece = self.0.next().unwrap_or(Ok(""))?.as_bytes();
            buf[..piece.len()].copy_from_slice(piece);
            Ok(piece.len())
        }
    }

    fn steps<const N: usize>(steps: [io::Result<&'static str>; N]) -> impl BufRead {
        BufReader::new(Steps(steps.into_iter()))
    }

    fn broken() -> io::Result<&'static str> {
        Err(io::Error::other("broken"))
    }

    fn interrupted() -> io::Result<&'static str> {
        Err(ErrorKind::Interrupted.into())
    }

    // ---- File lists ----

    #[test]
    fn names_are_kept_as_they_are() {
        let list = b"/a\n/b \\134\xff\n\nhalf\r\n/last";
        let want: [&[u8]; 5] = [b"/a", b"/b \\134\xff", b"", b"half\r", b"/last"];
        assert_eq!(names(&mut &list[..]).unwrap(), want);
    }

    #[test]
    fn a_newline_at_the_end_is_not_another_name() {
        assert_eq!(names(&mut &b"/a\n"[..]).unwrap(), [b"/a"]);
        assert!(names(&mut &b""[..]).unwrap().is_empty());
    }

    #[test]
    fn a_file_list_that_breaks_off_is_refused() {
        let mut list = steps([Ok("/a\n"), broken()]);
        assert_eq!(names(&mut list).unwrap_err(), "broken");
    }

    #[test]
    fn a_file_list_may_have_4_mi_names_and_no_more() {
        let most = vec![b'\n'; 4 * MIB];
        assert_eq!(names(&mut &most[..]).unwrap().len(), 4 * MIB);
        let mut over = most.chain(&b"x"[..]);
        assert_eq!(names(&mut over).unwrap_err(), "it has over 4194304 names");
    }

    #[test]
    fn a_file_list_has_256_mib_at_most_newlines_included() {
        let list = |size: usize| {
            let rest = io::repeat(b'x').take(size as u64 - 2);
            names(&mut b"x\n".chain(BufReader::with_capacity(MIB, rest)))
        };
        assert_eq!(list(256 * MIB).unwrap().len(), 2);
        let over = list(256 * MIB + 1);
        assert_eq!(over.unwrap_err(), "it is over 268435456 bytes");
    }

    // ---- The two lists ----

    /// The odd path in the fixtures, unescaped.
    const ODD: &[u8] = b"mnt/t/l/back\\slash nl\n cr\r tab\t \xff";

    #[test]
    fn getfattrs_own_output_comes_back() {
        // autorewritten
        let b = good(xattrs(fixture!("xattr")));
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].path, ODD);
        assert_eq!(b[0].attrs[0].0, b"system.posix_acl_access");
        assert_eq!(b[0].attrs[0].1.len(), 4 + 6 * 8);
        assert_eq!(b[0].attrs[1], (b"user.x".to_vec(), vec![0, 0xff]));
        let want = [
            (b"user.a=b\\c\nd".to_vec(), vec![1]),
            (b"user.empty".to_vec(), Vec::new()),
        ];
        assert_eq!(b[1].attrs, want);
        assert_eq!(b[2].path, b"mnt/t/l/d");
    }

    #[test]
    fn getfattrs_three_encodings_say_the_same() {
        let hex = xattrs(fixture!("xattr"));
        assert_eq!(xattrs(fixture!("xattr-text")), hex);
        assert_eq!(xattrs(fixture!("xattr-base64")), hex);
    }

    #[test]
    fn getfacls_own_output_comes_back() {
        // autorewritten
        let b = good(acls(fixture!("acl")));
        assert_eq!(b.len(), 5);
        assert_eq!(b[1].path, ODD);
        let want = [
            "user::rw-",
            "user:daemon:rwx",
            "group::r--",
            "group:4002:r--",
            "mask::r--",
            "other::r--",
        ];
        assert_eq!(b[1].access, want.map(entry));
        assert!(b[1].default.is_empty());
        assert_eq!((b[4].access.len(), b[4].default.len()), (3, 5));
    }

    fn entry(text: &str) -> AclEntry {
        acl_entry(text.as_bytes()).unwrap()
    }

    /// Of a real backup of Rocky Linux 10, where they leave nothing of `/`.
    #[test]
    fn rocky_linuxs_file_of_no_name_is_the_root() {
        // autorewritten
        let x = good(xattrs(fixture!("xattr-root")));
        assert_eq!((&x[0].path[..], &x[1].path[..]), (&b"/"[..], &b"boot"[..]));
        let label = b"system_u:object_r:root_t:s0\0".to_vec();
        assert_eq!(x[0].attrs, [(b"security.selinux".to_vec(), label)]);
        let a = good(acls(fixture!("acl-root")));
        assert_eq!((&a[0].path[..], &a[1].path[..]), (&b"/"[..], &b"boot"[..]));
        assert_eq!(
            a[0].access,
            ["user::r-x", "group::r-x", "other::r-x"].map(entry)
        );
    }

    #[test]
    fn an_acl_block_has_owner_group_access_and_default() {
        // autorewritten
        let list = b"# file: a\n# owner: x\\040y\n# group: z\\\\\n# flags: sst\n\
                     user::rwx\t#effective:r--\ndefault:user:bob:r-x\t#effective:r--\n";
        let want = AclBlock {
            path: b"a".to_vec(),
            owner: b"x y".to_vec(),
            group: b"z\\".to_vec(),
            access: vec![entry("user::rwx")],
            default: vec![entry("user:bob:r-x")],
        };
        assert_eq!(good(acls(list)), [want]);
    }

    #[test]
    fn a_bad_line_costs_only_its_own_block() {
        // autorewritten
        let x = xattrs(b"# file: a\nuser.x=0x1\nuser.y=0x\n\n# file: b\nuser.x=0x01\n");
        let b = XattrBlock {
            path: b"b".to_vec(),
            attrs: vec![(b"user.x".to_vec(), vec![1])],
        };
        let no_sense = refused("a", "the value of user.x makes no sense");
        assert_eq!(x, [no_sense, Ok(b)]);

        let a = acls(b"# file: a\nuser::rwz\nother::---\n\n# file: b\nother::---\n");
        assert_eq!(a[0], refused("a", "\"user::rwz\" isn't an ACL entry"));
        assert_eq!(a[1].as_ref().unwrap().access, [entry("other::---")]);
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn a_file_has_64_kib_of_attribute_names_and_no_more() {
        // autorewritten
        // COST is the name's length and its NUL: "user." and the NUL are 6.
        let line = |cost: usize| format!("user.{}=0x\n", "n".repeat(cost - 6));
        let most = format!("# file: a\n{}", line(256).repeat(255));
        let full = format!("{most}{}{}", line(128), line(128));
        assert_eq!(good(xattrs(full.as_bytes()))[0].attrs.len(), 257);
        let over = format!("{most}{}{}", line(128), line(129));
        assert_eq!(
            xattrs(over.as_bytes()),
            [refused("a", "more attributes than a file can have")]
        );
    }

    #[test]
    fn an_error_becomes_an_item_of_the_report() {
        // autorewritten
        let about_a = ListError::Block {
            path: Some(b"//a/b".to_vec()),
            text: "odd".into(),
        };
        let nameless = ListError::Block {
            path: None,
            text: "odd".into(),
        };
        let end = ListError::End("cut".into());
        let text = "in the ACL list: odd";
        assert_eq!(
            about_a.item("ACL"),
            Item::about(Code::ListDamaged, b"a/b", text)
        );
        assert_eq!(nameless.item("ACL"), Item::general(Code::ListDamaged, text));
        assert_eq!(
            end.item("xattr"),
            Item::general(Code::ListDamaged, "the rest of the xattr list is lost: cut")
        );
        assert_eq!(
            unread("ACL", &io::Error::other("gone")),
            Item::general(Code::ListDamaged, "the ACL list can't be read: gone")
        );
    }

    // ---- One line ----

    #[test]
    fn each_kind_of_acl_entry_is_known() {
        // autorewritten
        for (text, tag, who, perm) in [
            ("user::rwx", AclTag::UserObj, None, 7),
            ("user:bob:r--", AclTag::User, Some("bob"), 4),
            ("group::-w-", AclTag::GroupObj, None, 2),
            ("group:team\\0402:--x", AclTag::Group, Some("team 2"), 1),
            ("mask::r-x", AclTag::Mask, None, 5),
            ("other::---", AclTag::Other, None, 0),
        ] {
            let want = AclEntry {
                tag,
                who: who.map(Into::into),
                hint: None,
                perm,
            };
            assert_eq!(entry(text), want, "{text}");
        }
    }

    #[test]
    fn stars_fourth_field_is_a_number() {
        assert_eq!(entry("user:a:rwx:0").hint, Some(0));
        assert_eq!(entry("group:a:rwx:4294967295").hint, Some(u32::MAX));
    }

    #[test]
    fn what_is_not_quite_an_acl_entry_is_refused() {
        // autorewritten
        for bad in [
            "",
            "user",
            "user::",
            "user::rw",
            "user::rwxx",
            "user::xwr",
            "user::RWX",
            "User::rwx",
            "what::rwx",
            "mask:x:rwx",
            "other:x:rwx",
            "user:a:rwx:",
            "user:a:rwx:+1",
            "user:a:rwx:1a",
            "user:a:rwx:4294967296",
            "user:a:rwx:1:2",
        ] {
            let want = format!("\"{bad}\" isn't an ACL entry");
            assert_eq!(acl_entry(bad.as_bytes()), Err(want));
        }
    }

    #[test]
    fn an_attributes_value_comes_in_three_encodings_or_not_at_all() {
        // autorewritten
        for (line, value) in [
            ("user.x=0x6162", "ab"),
            ("user.x=0X6162", "ab"),
            ("user.x=0sYWI=", "ab"),
            ("user.x=0SYWI=", "ab"),
            ("user.x=\"a\\\"b\\134\"", "a\"b\\"),
            ("user.x=\"\"", ""),
            ("user.x=", ""),
            ("user.x", ""),
        ] {
            let want = (b"user.x".to_vec(), value.into());
            assert_eq!(xattr(line.as_bytes()), Ok(want), "{line}");
        }
        for value in ["\"", "\"a", "a\"", "ab", "0", "0xa", "0sY", "=0x"] {
            let line = format!("user.x={value}");
            let want = "the value of user.x makes no sense".to_string();
            assert_eq!(xattr(line.as_bytes()), Err(want), "{line}");
        }
    }

    #[test]
    fn a_message_shows_an_attributes_name_escaped() {
        let want = "the value of user.\\012 makes no sense".to_string();
        assert_eq!(xattr(b"user.\\012=x"), Err(want));
    }

    #[test]
    fn an_attributes_name_may_hold_escapes() {
        let want = (b"user.a=b".to_vec(), vec![1]);
        assert_eq!(xattr(b"user.a\\075b=0x01"), Ok(want));
    }

    #[test]
    fn an_attributes_name_has_a_class_before_a_dot() {
        for name in ["", "user", ".x", ".x.y"] {
            let want = format!("\"{name}\" isn't an attribute");
            assert_eq!(xattr(format!("{name}=0x").as_bytes()), Err(want));
        }
    }

    #[test]
    fn an_attributes_name_has_255_bytes_at_most() {
        // Escaped, each byte takes four.
        let line = |n: usize| format!("user.{}=0x", "\\075".repeat(n - 5));
        assert_eq!(xattr(line(255).as_bytes()).unwrap().0.len(), 255);
        let want = "an attribute with a name over 255 bytes".to_string();
        assert_eq!(xattr(line(256).as_bytes()), Err(want));
    }

    #[test]
    fn a_message_quotes_100_bytes_at_most() {
        let (start, line) = ("x".repeat(100), "x".repeat(101));
        let line = line.as_bytes();
        let no_entry = format!("\"{start}\" isn't an ACL entry");
        assert_eq!(acl_entry(line), Err(no_entry));
        let no_attribute = format!("\"{start}\" isn't an attribute");
        assert_eq!(xattr(line), Err(no_attribute));
        let no_name = format!("\"{start}\" where a file's name should be");
        assert_eq!(blocks(line), [refused_nameless(&no_name)]);
    }

    // ---- Decoding ----

    #[test]
    fn hex_is_read_in_pairs() {
        assert_eq!(unhex(b""), Some(vec![]));
        assert_eq!(unhex(b"0019afAF"), Some(vec![0x00, 0x19, 0xaf, 0xaf]));
        for bad in [
            "0", "001", "0/", "0:", "0@", "0G", "0`", "0g", "g0", "+1", "0 ",
        ] {
            assert_eq!(unhex(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn base64_has_64_digits() {
        // autorewritten
        let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        // The numbers 0 to 63, six bits each.
        let want = b"00108310518720928b30d38f41149351559761969b71d79f\
                     8218a39259a7a29aabb2dbafc31cb3d35db7e39ebbf3dfbf";
        assert_eq!(unbase64(digits), unhex(want));
        for bad in [
            "YW*j", "YW-j", "YW_j", "YW j", "Y=Jj", "YW:j", "YW@j", "YW[j", "YW`j", "YW{j",
        ] {
            assert_eq!(unbase64(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn base64_may_end_early_with_or_without_padding() {
        // autorewritten
        for (text, want) in [
            ("", ""),
            ("YQ==", "a"),
            ("YQ=", "a"),
            ("YQ", "a"),
            ("YWI=", "ab"),
            ("YWI", "ab"),
            ("YWJj", "abc"),
            ("YWJjYQ==", "abca"),
        ] {
            assert_eq!(unbase64(text.as_bytes()), Some(want.into()), "{text}");
        }
        for bad in ["Y", "Y===", "YQ===", "YWJjY", "YWJjY==="] {
            assert_eq!(unbase64(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn a_backslash_and_three_octal_digits_are_one_byte() {
        for byte in 0..=u8::MAX {
            let text = format!("<\\{byte:03o}7>");
            let want = [b'<', byte, b'7', b'>'];
            assert_eq!(unescape(text.as_bytes()), want, "{text}");
            assert_eq!(unquote(text.as_bytes()), want, "{text}");
        }
    }

    #[test]
    fn a_doubled_backslash_is_one_and_starts_no_escape() {
        assert_eq!(unescape(br"a\\b"), br"a\b");
        assert_eq!(unescape(br"\\134"), br"\134");
        assert_eq!(unescape(br"\134134"), br"\134");
        assert_eq!(unquote(br"\\134"), br"\134");
    }

    #[test]
    fn only_a_quoted_text_escapes_quotes() {
        assert_eq!(unquote(br#"\"a\""#), br#""a""#);
        assert_eq!(unescape(br#"\"a\""#), br#"\"a\""#);
    }

    #[test]
    fn any_other_backslash_stays() {
        for text in [
            r"\", r"\n", r"\12", r"\400", r"\128", r"\182", r"\812", r"a\",
        ] {
            assert_eq!(unescape(text.as_bytes()), text.as_bytes());
            assert_eq!(unquote(text.as_bytes()), text.as_bytes());
        }
    }

    // ---- Lines and blocks ----

    /// The next line for people, and what isn't one in brackets.
    fn line(lines: &mut Lines<impl BufRead>, max: usize) -> String {
        match lines.next(max) {
            Ok(Line::Is(l)) => show(&l),
            Ok(Line::TooLong) => "(too long)".into(),
            Ok(Line::End) => "(end)".into(),
            Err(e) => format!("({e})"),
        }
    }

    #[test]
    fn a_line_over_the_limit_is_passed_over() {
        // autorewritten
        let list = b"abc\n\nabcd\nabcdefghijk\nab\nabcd";
        // However small the pieces it comes in.
        for piece in 1..=list.len() {
            let mut lines = Lines::new(BufReader::with_capacity(piece, &list[..]));
            for want in [
                "abc",
                "",
                "(too long)",
                "(too long)",
                "ab",
                "(too long)",
                "(end)",
            ] {
                assert_eq!(line(&mut lines, 3), want, "{piece}");
            }
        }
    }

    #[test]
    fn each_line_has_its_own_limit() {
        let mut lines = Lines::new(&b"\na\nab\nabc"[..]);
        assert_eq!(line(&mut lines, 0), "");
        assert_eq!(line(&mut lines, 0), "(too long)");
        assert_eq!(line(&mut lines, usize::MAX), "ab");
        assert_eq!(line(&mut lines, 3), "abc");
        assert_eq!(line(&mut lines, 3), "(end)");
    }

    #[test]
    fn nothing_is_read_beyond_the_line() {
        let mut list = &b"a\nabcd\nb\n"[..];
        assert_eq!(line(&mut Lines::new(&mut list), 1), "a");
        assert_eq!(list, b"abcd\nb\n");
        assert_eq!(line(&mut Lines::new(&mut list), 1), "(too long)");
        assert_eq!(list, b"b\n");
    }

    #[test]
    fn an_interrupted_read_goes_on() {
        // autorewritten
        let list = [
            interrupted(),
            Ok("a"),
            interrupted(),
            Ok("b\nab"),
            interrupted(),
            Ok("c\nd"),
        ];
        let mut lines = Lines::new(steps(list));
        for want in ["ab", "(too long)", "d", "(end)"] {
            assert_eq!(line(&mut lines, 2), want);
        }
    }

    #[test]
    fn a_read_error_costs_the_line_it_is_in() {
        let mut lines = Lines::new(steps([Ok("a\nb"), broken(), Ok("c\nabcd"), broken()]));
        for want in ["a", "(broken)", "c", "(broken)", "(end)"] {
            assert_eq!(line(&mut lines, 2), want);
        }
    }

    #[test]
    fn a_block_ends_at_an_empty_line_the_next_name_or_the_end() {
        // autorewritten
        assert_eq!(
            good(blocks(
                b"# file: a\n1\n2\n\n# file: b\n3\n# file: c\n# file: d\n4"
            )),
            [
                block("a", &["1", "2"]),
                block("b", &["3"]),
                block("c", &[]),
                block("d", &["4"]),
            ]
        );
    }

    #[test]
    fn empty_lines_between_blocks_do_not_count() {
        assert_eq!(
            good(blocks(b"\n\n# file: a\n\n\n\n# file: b\n\n\n")),
            [block("a", &[]), block("b", &[])]
        );
        assert_eq!(blocks(b"\n\n"), []);
        assert_eq!(blocks(b""), []);
    }

    #[test]
    fn a_blocks_name_is_unescaped_and_its_lines_are_not() {
        assert_eq!(
            good(blocks(b"# file: a\\040\\\\b\na\\040b\n")),
            [block("a \\b", &["a\\040b"])]
        );
        assert_eq!(good(blocks(b"# file: \n")), [block("/", &[])]);
        assert_eq!(good(blocks(b"# file: .\n")), [block(".", &[])]);
    }

    #[test]
    fn lines_without_a_name_are_refused_as_one_block() {
        // autorewritten
        let list = b"junk\nmore\n\n# file:\nx\n# file: a\n1\n";
        assert_eq!(
            blocks(list),
            [
                refused_nameless("\"junk\" where a file's name should be"),
                refused_nameless("\"# file:\" where a file's name should be"),
                Ok(block("a", &["1"])),
            ]
        );
    }

    #[test]
    fn a_line_has_1_mib_at_most() {
        // autorewritten
        let x = |n: usize| "x".repeat(n);
        let list = |name: &str, line: &str| {
            let list = format!("# file: {name}\n{line}\n2\n\n# file: b\n");
            blocks(list.as_bytes())
        };
        let (name, line) = (x(MIB - 8), x(MIB));
        assert!(list(&name, &line) == [Ok(block(&name, &[&line, "2"])), Ok(block("b", &[]))]);

        let too_long = "a line that is too long";
        assert_eq!(
            list("a", &x(MIB + 1)),
            [refused("a", too_long), Ok(block("b", &[]))]
        );
        assert_eq!(
            list(&x(MIB - 7), "1"),
            [refused_nameless(too_long), Ok(block("b", &[]))]
        );
    }

    #[test]
    fn a_block_has_16_mib_at_most() {
        // autorewritten
        // Its name counts, and so does what each line takes in memory.
        let line = "x".repeat(MIB / 2 - size_of::<Vec<u8>>());
        let list = |name: &str| {
            let lines = format!("{line}\n").repeat(31);
            let last = &line[4..];
            let list = format!("# file: {name}\n{lines}{last}\n\n# file: b\n");
            blocks(list.as_bytes())
        };
        assert_eq!(list("four")[0].as_ref().unwrap().1.len(), 32);
        assert_eq!(
            list("fives"),
            [
                refused("fives", "more than a file can have"),
                Ok(block("b", &[])),
            ]
        );
    }

    #[test]
    fn a_read_error_ends_the_list_for_good() {
        // autorewritten
        let list = [
            Ok("# file: a\n1\n\n# file: b\n2\n"),
            broken(),
            Ok("\n# file: c\n"),
        ];
        let mut l = Blocks::new(steps(list));
        assert_eq!(l.next().transpose(), Some(Ok(block("a", &["1"]))));
        for _ in 0..3 {
            let text = "broken, within what it says of b";
            assert_eq!(l.next().transpose(), Some(lost(text)));
        }
    }

    #[test]
    fn a_read_error_between_blocks_is_about_no_file() {
        let mut l = Blocks::new(steps([Ok("# file: a\n\n"), broken()]));
        assert_eq!(all(|| l.next()), [Ok(block("a", &[])), lost("broken")]);
    }

    #[test]
    fn a_read_error_after_a_bad_line_comes_after_its_block() {
        let mut l = Blocks::new(steps([Ok("junk\nmore\n"), broken(), Ok("# file: a\n")]));
        let junk = refused_nameless("\"junk\" where a file's name should be");
        assert_eq!(all(|| l.next()), [junk, lost("broken")]);
    }

    // ---- All of it ----

    #[test]
    fn no_cut_or_flipped_bit_makes_a_list_panic() {
        // autorewritten
        for list in [fixture!("xattr"), fixture!("xattr-text"), fixture!("acl")] {
            for i in 0..list.len() {
                let mut flipped = list.to_vec();
                flipped[i] ^= 1 << (i % 8);
                for damaged in [&flipped, &list[..i]] {
                    // Five blocks at most, and one more where damage splits one.
                    assert!(xattrs(damaged).len() <= 6);
                    assert!(acls(damaged).len() <= 6);
                }
            }
        }
    }
}
