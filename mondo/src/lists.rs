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
    use std::io::{BufReader, Read};

    macro_rules! fixture {
        ($name:literal) => {
            &include_bytes!(concat!("../tests/fixtures/lists/", $name))[..]
        };
    }

    type Blocks<T> = (Vec<T>, Vec<ListError>);

    fn xattrs(b: &[u8]) -> Blocks<XattrBlock> {
        let mut l = XattrList::new(b);
        all(|| l.block())
    }

    fn acls(b: &[u8]) -> Blocks<AclBlock> {
        let mut l = AclList::new(b);
        all(|| l.block())
    }

    fn all<T>(mut next: impl FnMut() -> Result<Option<T>, ListError>) -> Blocks<T> {
        let (mut got, mut bad) = (Vec::new(), Vec::new());
        loop {
            match next() {
                Ok(None) => return (got, bad),
                Ok(Some(b)) => got.push(b),
                Err(e) => {
                    let end = matches!(e, ListError::End(_));
                    bad.push(e);
                    if end {
                        return (got, bad);
                    }
                }
            }
        }
    }

    /// Of a real backup of Rocky Linux 10, where they leave nothing of `/`.
    #[test]
    fn a_name_of_nothing_is_the_root() {
        let (x, bad) = xattrs(fixture!("xattr-root"));
        assert!(bad.is_empty());
        let label = |of: &str| {
            let value = format!("system_u:object_r:{of}:s0\0").into_bytes();
            vec![(b"security.selinux".to_vec(), value)]
        };
        assert_eq!((&x[0].path[..], &x[0].attrs), (&b"/"[..], &label("root_t")));
        assert_eq!(
            (&x[1].path[..], &x[1].attrs),
            (&b"boot"[..], &label("boot_t"))
        );
        let (a, bad) = acls(fixture!("acl-root"));
        assert!(bad.is_empty());
        assert_eq!((&a[0].path[..], &a[1].path[..]), (&b"/"[..], &b"boot"[..]));
        // The bits of 0555.
        assert!(a[0].access.iter().all(|e| e.perm == 5) && a[0].access.len() == 3);
        assert_eq!(xattrs(b"# file:\nuser.x=0x00\n\n").1.len(), 1);
    }

    const ODD: &[u8] = b"mnt/t/l/back\\slash nl\n cr\r tab\t \xff";

    #[test]
    fn getfattrs_own_output_comes_back_whatever_the_encoding() {
        let hex = xattrs(fixture!("xattr"));
        assert!(hex.1.is_empty());
        for other in [fixture!("xattr-text"), fixture!("xattr-base64")] {
            assert_eq!(xattrs(other), hex);
        }
        let b = &hex.0;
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
    fn getfacls_own_output_comes_back() {
        let (b, bad) = acls(fixture!("acl"));
        assert!(bad.is_empty());
        assert_eq!(b.len(), 5);
        assert_eq!(b[1].path, ODD);
        assert_eq!(
            (&b[1].owner[..], &b[1].group[..]),
            (&b"root"[..], &b"root"[..])
        );
        let e = |tag, who: &[u8], perm| AclEntry {
            tag,
            who: (!who.is_empty()).then(|| who.to_vec()),
            hint: None,
            perm,
        };
        assert_eq!(
            b[1].access,
            [
                e(AclTag::UserObj, b"", 6),
                e(AclTag::User, b"daemon", 7),
                e(AclTag::GroupObj, b"", 4),
                e(AclTag::Group, b"4002", 4),
                e(AclTag::Mask, b"", 4),
                e(AclTag::Other, b"", 4),
            ]
        );
        assert!(b[1].default.is_empty());
        assert_eq!((b[4].access.len(), b[4].default.len()), (3, 5));
    }

    #[test]
    fn a_block_that_makes_no_sense_costs_only_itself() {
        let list = b"junk\nmore\n\n# file: a\nuser.x=0x1\n\n# file: b\nuser.x=0x01\n\
                     # file: c\nx=0x01\nuser.y=0x02\n\n\n# file: d\nuser.x=what\n\n# file: e\nuser.z\n";
        let (got, bad) = xattrs(list);
        let paths: Vec<_> = got.iter().map(|b| &b.path[..]).collect();
        // `b` ends at the next name, `e` at the end of the list.
        assert_eq!(paths, [b"b", b"e"]);
        assert_eq!(got[1].attrs, [(b"user.z".to_vec(), Vec::new())]);
        let of = |e: &ListError| match e {
            ListError::Block { path, .. } => path.clone(),
            ListError::End(e) => panic!("{e}"),
        };
        let bad: Vec<_> = bad.iter().map(of).collect();
        let p = |s: &[u8]| Some(s.to_vec());
        assert_eq!(bad, [None, p(b"a"), p(b"c"), p(b"d")]);
        let (got, bad) = acls(b"# file: a\nuser::rwx\nuser:x:rwz\n\n# file: b\nother::---\n");
        assert_eq!((got.len(), bad.len()), (1, 1));
    }

    #[test]
    fn a_list_that_is_cut_or_unreadable_says_so_once_and_ends() {
        let packed = crate::gzip::tests::pack(fixture!("acl"));
        let cut = crate::gzip::Gunzip::new(&packed[..336], 1 << 20);
        let mut l = AclList::new(BufReader::new(cut));
        let (got, bad) = all(|| l.block());
        assert_eq!((got.len(), bad.len()), (2, 1));
        let ListError::End(e) = &bad[0] else { panic!() };
        assert!(e.contains("too soon") && e.contains("mnt/t/l/plain"), "{e}");
        assert!(matches!(l.block(), Err(ListError::End(_))));
    }

    #[test]
    fn lines_and_blocks_too_long_are_passed_over() {
        let long = vec![b'x'; LINE_MAX + 1];
        let mut list = b"# file: a\nuser.x=".to_vec();
        list.extend(&long);
        list.extend(b"\nuser.y=0x\n\n");
        list.extend(b"# file: ");
        list.extend(&long);
        list.extend(b"\n\n# file: b\n");
        for _ in 0..=BLOCK_MAX / LINE_MAX {
            list.extend(b"user.x=0x");
            list.extend(&long[..LINE_MAX - 20]);
            list.push(b'\n');
        }
        list.extend(b"\n# file: c\nuser.x=0x\n\n");
        let (got, bad) = xattrs(&list);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, b"c");
        assert_eq!(bad.len(), 3);
    }

    #[test]
    fn attributes_no_file_can_have_are_refused() {
        // Escaped, so that they are part of the name.
        let name = |n: usize| format!("user.{}", "\\075".repeat(n - 5));
        let list = format!(
            "# file: a\n{}=0x\n\n# file: b\n{}=0x\n",
            name(255),
            name(256)
        );
        let (got, bad) = xattrs(list.as_bytes());
        assert_eq!((got.len(), got[0].attrs[0].0.len()), (1, 255));
        assert!(matches!(&bad[..], [ListError::Block { path: Some(p), .. }] if p == b"b"));
        for (n, whole) in [(256, 1), (257, 0)] {
            let list = [
                b"# file: a\n".to_vec(),
                format!("{}=0x\n", name(255)).repeat(n).into(),
            ];
            let (got, bad) = xattrs(&list.concat());
            assert_eq!((got.len(), bad.len()), (whole, 1 - whole), "{n}");
        }
    }

    #[test]
    fn no_cut_or_flipped_bit_makes_a_list_panic() {
        for list in [fixture!("xattr"), fixture!("xattr-text"), fixture!("acl")] {
            for i in 0..list.len() {
                let mut l = list.to_vec();
                l[i] ^= 1 << (i % 8);
                let (x, a) = (xattrs(&l), acls(&l));
                assert!(x.0.len() + a.0.len() <= 12);
                let (x, a) = (xattrs(&list[..i]), acls(&list[..i]));
                assert!(x.0.len() + a.0.len() <= 6);
            }
        }
    }

    #[test]
    fn an_acl_entry_is_read_strictly() {
        let e = acl_entry(b"group:team\\0402:r-x:3000").unwrap();
        assert_eq!((e.tag, e.perm, e.hint), (AclTag::Group, 5, Some(3000)));
        assert_eq!(e.who.as_deref(), Some(&b"team 2"[..]));
        for bad in [
            &b""[..],
            b"user",
            b"user::",
            b"user::rw",
            b"user::rwxx",
            b"user::xwr",
            b"mask:x:rwx",
            b"other:x:rwx",
            b"what::rwx",
            b"user:a:rwx:",
            b"user:a:rwx:+1",
            b"user:a:rwx:4294967296",
            b"user:a:rwx:1:2",
        ] {
            assert!(acl_entry(bad).is_err(), "{}", show(bad));
        }
    }

    #[test]
    fn names_are_kept_as_they_are() {
        let list = b"/a\n/b \\134\xff\n\nhalf\r\n/last";
        let want: [&[u8]; 5] = [b"/a", b"/b \\134\xff", b"", b"half\r", b"/last"];
        assert_eq!(names(&mut &list[..]).unwrap(), want);
        assert!(names(&mut &b""[..]).unwrap().is_empty());
    }

    #[test]
    fn a_file_list_too_long_to_be_one_is_refused() {
        let mut lines = BufReader::new(io::repeat(b'\n').take(NAMES_MAX as u64 + 1));
        assert!(names(&mut lines).unwrap_err().contains("names"));
        let mut one = BufReader::new(io::repeat(b'x').take(FILELIST_MAX + 1));
        assert!(names(&mut one).unwrap_err().contains("bytes"));
    }
}
