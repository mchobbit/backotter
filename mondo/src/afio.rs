//! afio's archives: a cpio of the old ASCII kind (070707, 070717) with a
//! form of its own for big numbers (070727), each file compressed by
//! itself.  docs/design/mondo-unpack.md, "afio sets".

use crate::codec::{self, Codec, STREAM_MAX, Tools};
use crate::entry::{Entry, Kind, RelPath, Time};
use crate::report::Code;
use crate::set::{
    DataEnd, DataError, DataSink, SetDamage, SetEnd, SetReader, SplitLink, Step, push,
};
use crate::source::{Range, Source};
use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind, Read};
use std::sync::Arc;

/// Names and symlink targets longer than Linux's own limit are damage.
pub const NAME_MAX: u64 = 4096;
/// afio cuts a symlink's target here without a word, so one of just this
/// length is on the report as damaged: hardly any real one is this long.
pub const LINK_SUSPECT: usize = 1023;

const TRAILER: &[u8] = b"TRAILER!!!";

pub struct Reader {
    src: Arc<dyn Source>,
    codec: Option<Codec>,
    tools: Tools,
    /// Where the next header is.
    pos: u64,
    /// The data of the entry `step` gave last, until they're asked for.
    data: Option<Data>,
    links: Links,
    /// The entry to give next: the doubt about its target has just been told.
    ready: Option<Step>,
}

impl Reader {
    /// CODEC is what the set's name says; `None` (level 0) means that no
    /// member is compressed, whatever its flags and name look like.
    pub fn new(src: Arc<dyn Source>, codec: Option<Codec>, tools: Tools) -> Self {
        // autorewritten
        Self {
            src,
            codec,
            tools,
            pos: 0,
            data: None,
            links: Links::default(),
            ready: None,
        }
    }

    /// The header at `pos` and its name, without the NUL.
    fn next_header(&self) -> Result<(Header, Vec<u8>), SetDamage> {
        // autorewritten
        let magic = self.get(self.pos, 6)?;
        let len = header_len(&magic).map_err(|e| self.damage(e))?;
        let h = header(&self.get(self.pos, len)?).map_err(|e| self.damage(e))?;
        if h.name == 0 || h.name > NAME_MAX {
            return Err(self.damage(format!("a header with a name of {} bytes", h.name)));
        }
        let mut name = self.get(self.pos + h.len, h.name)?;
        if name.pop() != Some(0) {
            return Err(self.damage("a header whose name has no end"));
        }
        Ok((h, name))
    }

    /// The trailer is in: what follows it, and what the set says as a whole.
    /// From START there should be PADDING zeros, which fill afio's last block.
    fn end(&mut self, start: u64, padding: u64) -> Result<Step, SetDamage> {
        // autorewritten
        let mut notes = Vec::new();
        if start.saturating_add(padding) > self.src.size() {
            notes.push("the set file is shorter than afio made it, after its last member".into());
        }
        let only_zeros = self
            .only_zeros(start)
            .map_err(|e| self.damage(format!("can't be read after its trailer: {e}")))?;
        if !only_zeros {
            notes.push("other data follow the set's trailer; they weren't read".into());
        }
        self.pos = self.src.size();
        Ok(Step::End(SetEnd {
            split_links: std::mem::take(&mut self.links).split(),
            notes,
        }))
    }

    /// Whether the set has nothing but zeros from POS on.
    fn only_zeros(&self, pos: u64) -> io::Result<bool> {
        // autorewritten
        let mut rest = Range::new(self.src.clone(), pos, u64::MAX);
        let mut buf = vec![0; 64 << 10];
        loop {
            match rest.read(&mut buf) {
                Ok(0) => return Ok(true),
                Ok(n) if buf[..n].iter().all(|&b| b == 0) => {}
                Ok(_) => return Ok(false),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// The LEN bytes at POS, all of them, or damage.  The caller has made
    /// sure that LEN is small.
    fn get(&self, pos: u64, len: u64) -> Result<Vec<u8>, SetDamage> {
        // autorewritten
        let mut buf = vec![0; usize::try_from(len).unwrap_or(0)];
        let mut n = 0;
        while n < buf.len() {
            match self.src.read_at(&mut buf[n..], pos + n as u64) {
                Ok(0) if pos == self.pos && pos >= self.src.size() => {
                    return Err(self.damage("the set ends without afio's trailer"));
                }
                Ok(0) => return Err(self.damage("the set ends within a header")),
                Ok(k) => n += k,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(self.damage(format!("can't be read: {e}"))),
            }
        }
        Ok(buf)
    }

    /// The set can't be followed past the header at `pos`.
    fn damage(&self, text: impl Into<String>) -> SetDamage {
        SetDamage {
            offset: self.pos,
            text: text.into(),
        }
    }
}

impl SetReader for Reader {
    fn step(&mut self) -> Result<Step, SetDamage> {
        // autorewritten
        self.data = None;
        if let Some(entry) = self.ready.take() {
            return Ok(entry);
        }
        let (h, name) = self.next_header()?;
        // Can't overflow: `pos` is within the set, and the rest are small.
        let start = self.pos + h.len + h.name + h.extra;
        // A real file can have the trailer's name, but not mode 0.
        if name == TRAILER && h.mode == 0 {
            return self.end(start, h.size);
        }
        let Some(next) = start.checked_add(h.size) else {
            return Err(self.damage("a header with an impossible size"));
        };
        let step = self.member(&h, name, start);
        // At the end if the data are cut: the next step says so.
        self.pos = next.min(self.src.size());
        Ok(step)
    }

    fn data(&mut self, out: &mut dyn DataSink) -> Result<DataEnd, DataError> {
        // autorewritten
        let Some(mut data) = self.data.take() else {
            return Err(DataError::Bad("no data left to read".into()));
        };
        if let Some(by_name) = data.packed {
            return unpack(data.range, by_name, &self.tools, out);
        }
        let bytes = push(&mut data.range, out)?;
        if bytes < data.size {
            let text = format!("the set ends after {bytes} of its {} bytes", data.size);
            return Err(DataError::Bad(text));
        }
        Ok(DataEnd {
            bytes,
            zero_tail: false,
            unsummed: bytes > 0,
        })
    }

    fn offset(&self) -> u64 {
        self.pos.min(self.src.size())
    }
}

const S_IFMT: u32 = 0o170_000;
const S_IFSOCK: u32 = 0o140_000;
const S_IFLNK: u32 = 0o120_000;
const S_IFREG: u32 = 0o100_000;
const S_IFBLK: u32 = 0o060_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFCHR: u32 = 0o020_000;
const S_IFIFO: u32 = 0o010_000;

// afio's own bits, in the device field of a regular file.
/// The data are stored as they are.
const STORED: u32 = 1;
/// It is a control file of afio's.
const CONTROL: u32 = 2;

/// Where a regular file's data are.
#[derive(Clone)]
struct Data {
    range: Range,
    /// What the header says there is.
    size: u64,
    /// What the set's name says they are compressed with; `None`: they aren't.
    packed: Option<Codec>,
}

/// What a member is, besides what its header says outright.
struct Content {
    kind: Kind,
    /// The file's number, if it can have other names.
    file: Option<usize>,
    /// A regular file's, for each of its names.
    data: Option<Data>,
    /// A symbolic link whose target afio may have cut.
    suspect: bool,
}

/// Why a member gives no file.
type Refusal = (Code, String);

impl Reader {
    /// The member with header H, whose data are at START.
    fn member(&mut self, h: &Header, mut name: Vec<u8>, start: u64) -> Step {
        match self.entry(h, &mut name, start) {
            Ok(entry) => entry,
            Err((code, text)) => Step::Skipped { name, code, text },
        }
    }

    /// The member's entry, or why there is none.  A doubt about its target is
    /// told that way too, and then the entry is `ready` for the next step.
    fn entry(&mut self, h: &Header, name: &mut Vec<u8>, start: u64) -> Result<Step, Refusal> {
        // autorewritten
        if file_type(h) == S_IFREG && h.rdev & CONTROL != 0 {
            let why = "a control file of afio's, which Mondo doesn't make; it isn't used";
            return Err((Code::Unsupported, why.into()));
        }
        let packed = self.strip_z(h, name)?;
        let path = RelPath::clean(name).map_err(|e| {
            self.links.lost(h);
            (Code::BadName, e)
        })?;
        let content = match self.links.find(h)? {
            Some(file) => self.links.another_name(file, &path),
            None => self.first_name(h, &path, start, packed)?,
        };
        let is_file = content.kind == Kind::File;
        let entry = Step::Entry(Box::new(Entry {
            path,
            kind: content.kind,
            file: content.file.map(|i| i as u64),
            has_data: content.data.is_some() && !is_file,
            uid: h.uid,
            gid: h.gid,
            mode: h.mode & 0o7777,
            mtime: Time {
                sec: h.mtime,
                nsec: 0,
            },
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: (is_file && packed.is_none()).then_some(h.size),
        }));
        self.data = content.data;
        if content.suspect {
            // The doubt is told first, and the link is made all the same.
            self.ready = Some(entry);
            let text = format!(
                "its target is {LINK_SUSPECT} bytes long, and afio cuts a longer one there \
                 without a word: it may not be whole"
            );
            return Err((Code::DataDamaged, text));
        }
        Ok(entry)
    }

    /// What the member is compressed with, if it is: then afio has put a `.z`
    /// after its name, which is taken off.  Any other `.z` is the file's own.
    fn strip_z(&self, h: &Header, name: &mut Vec<u8>) -> Result<Option<Codec>, Refusal> {
        // autorewritten
        let may_be = file_type(h) == S_IFREG && h.rdev & STORED == 0 && h.size > 0;
        if self.codec.is_none() || !may_be || !name.ends_with(b".z") {
            return Ok(None);
        }
        name.truncate(name.len() - 2);
        if name.is_empty() || name.ends_with(b"/") {
            return Err((Code::BadName, "a compressed file without a name".into()));
        }
        Ok(self.codec)
    }

    /// A member that is no link to an earlier one.
    fn first_name(
        &mut self,
        h: &Header,
        path: &RelPath,
        start: u64,
        packed: Option<Codec>,
    ) -> Result<Content, Refusal> {
        // autorewritten
        let kind = self.kind(h, start).inspect_err(|_| self.links.lost(h))?;
        let data = (kind == Kind::File).then(|| Data {
            range: Range::new(self.src.clone(), start, h.size),
            size: h.size,
            packed,
        });
        let suspect = matches!(&kind, Kind::Symlink { target } if target.len() == LINK_SUSPECT);
        Ok(Content {
            file: self.links.first_name(h, path, data.as_ref(), suspect),
            kind,
            data,
            suspect,
        })
    }

    fn kind(&self, h: &Header, start: u64) -> Result<Kind, Refusal> {
        // autorewritten
        let (major, minor) = device(h);
        Ok(match file_type(h) {
            S_IFREG => Kind::File,
            S_IFDIR => Kind::Dir,
            S_IFLNK => Kind::Symlink {
                target: self.target(h, start)?,
            },
            S_IFCHR => Kind::Char { major, minor },
            S_IFBLK => Kind::Block { major, minor },
            S_IFIFO => Kind::Fifo,
            S_IFSOCK => Kind::Socket,
            t => {
                let why = format!("a member of an unknown type ({t:o})");
                return Err((Code::Unsupported, why));
            }
        })
    }

    /// A symbolic link's target, which is its data.
    fn target(&self, h: &Header, start: u64) -> Result<Vec<u8>, Refusal> {
        // autorewritten
        let bad = |why: &str| Err((Code::DataDamaged, why.to_owned()));
        if h.size == 0 {
            return bad("a symbolic link without its target");
        }
        if h.size >= NAME_MAX {
            return bad("a symbolic link's target longer than Linux allows");
        }
        match self.get(start, h.size) {
            Err(_) => bad("a symbolic link's target can't be read"),
            Ok(target) if target.contains(&0) => bad("a symbolic link's target with a NUL byte"),
            Ok(target) => Ok(target),
        }
    }
}

fn file_type(h: &Header) -> u32 {
    h.mode & S_IFMT
}

/// A device's major and minor number, out of Linux's own packing.
fn device(h: &Header) -> (u32, u32) {
    let packed = match h.rdev {
        // It was too big for its field, or is 0: afio has it in these two.
        0 => (h.dev << 16) | (h.ino & 0xffff) as u32,
        rdev => rdev,
    };
    let major = (packed >> 8) & 0xfff;
    let minor = (packed & 0xff) | ((packed >> 12) & 0xf_ff00);
    (major, minor)
}

/// The files of a set that can have more than one name.  afio stores a
/// file's data with its first name only; each later one is a header without
/// data, and nothing but the marks in it tells which file it is a name of.
#[derive(Default)]
struct Links {
    /// In the set's order; a file's place is its number.
    files: Vec<LinkedFile>,
    by_marks: HashMap<(Marks, Owner), Known>,
    /// The marks of files that came with data, whoever owns them.
    with_data: HashSet<Marks>,
}

struct LinkedFile {
    /// The one with the data comes first.  None at all: the file can't be
    /// made.
    names: Vec<RelPath>,
    nlink: u32,
    data: Option<Data>,
    /// See `Content`.
    suspect: bool,
}

enum Known {
    File(usize),
    /// Only an afio before 2.4.8 makes them: it cut inode numbers to 16
    /// bits.
    Several,
}

/// What two names of one file have in common in one set.
#[derive(PartialEq, Eq, Hash)]
struct Marks {
    ino: u64,
    /// Only the low 16 bits: a 070707 header holds no more, and one file's
    /// names can have headers of both kinds.
    dev: u32,
    mtime: i64,
    mode: u32,
}

/// User and group.  afio doesn't look at them for its links, so two names
/// with different ones are either two files or one whose owner was changed.
type Owner = (u32, u32);

impl Links {
    /// The earlier file that H is one more name of.  `None`: it stands for
    /// itself.
    fn find(&self, h: &Header) -> Result<Option<usize>, Refusal> {
        // autorewritten
        if !can_have_links(h) || h.size > 0 {
            return Ok(None);
        }
        let why = match self.by_marks.get(&(marks(h), owner(h))) {
            Some(&Known::File(i)) if !self.files[i].names.is_empty() => return Ok(Some(i)),
            Some(Known::File(_)) => "a hard link to a member that can't be made",
            Some(Known::Several) => {
                "a hard link, and the set has several files with its inode number, owner, mode \
                 and time: it can't be told which it is one to"
            }
            None if self.with_data.contains(&marks(h)) => {
                "a hard link, and the file it seems to be one to has another owner"
            }
            // An empty file or a device is all there by itself.
            None => return Ok(None),
        };
        Err((Code::LinkTarget, why.into()))
    }

    /// Remembers a file by its first name, and gives its number.  `None`: it
    /// can't have other names.
    fn first_name(
        &mut self,
        h: &Header,
        path: &RelPath,
        data: Option<&Data>,
        suspect: bool,
    ) -> Option<usize> {
        // autorewritten
        can_have_links(h).then(|| {
            let file = LinkedFile {
                names: vec![path.clone()],
                nlink: h.nlink,
                data: data.cloned(),
                suspect,
            };
            self.add(h, file)
        })
    }

    /// What the file with this number is under PATH too.
    fn another_name(&mut self, number: usize, path: &RelPath) -> Content {
        // autorewritten
        let file = &mut self.files[number];
        file.names.push(path.clone());
        Content {
            kind: Kind::HardLink {
                to: file.names[0].clone(),
            },
            file: Some(number),
            data: file.data.clone(),
            suspect: file.suspect,
        }
    }

    /// H can't be made, and unless it is itself a later name, neither can
    /// the later names of its file.
    fn lost(&mut self, h: &Header) {
        // autorewritten
        if can_have_links(h) && matches!(self.find(h), Ok(None)) {
            let file = LinkedFile {
                names: Vec::new(),
                nlink: h.nlink,
                data: None,
                suspect: false,
            };
            self.add(h, file);
        }
    }

    fn add(&mut self, h: &Header, file: LinkedFile) -> usize {
        // autorewritten
        let number = self.files.len();
        self.files.push(file);
        self.by_marks
            .entry((marks(h), owner(h)))
            .and_modify(|known| *known = Known::Several)
            .or_insert(Known::File(number));
        if h.size > 0 {
            self.with_data.insert(marks(h));
        }
        number
    }

    /// The files with more names than the set holds.
    fn split(self) -> Vec<SplitLink> {
        // autorewritten
        let split = self.files.into_iter().filter_map(|mut file| {
            // The set can have one name twice.
            let mut seen = HashSet::new();
            file.names.retain(|n| seen.insert(n.clone()));
            let lacks = !file.names.is_empty() && file.names.len() < file.nlink as usize;
            lacks.then_some(SplitLink {
                names: file.names,
                nlink: file.nlink,
            })
        });
        split.collect()
    }
}

fn can_have_links(h: &Header) -> bool {
    h.nlink > 1 && file_type(h) != S_IFDIR
}

fn marks(h: &Header) -> Marks {
    Marks {
        ino: h.ino,
        dev: h.dev & 0xffff,
        mtime: h.mtime,
        mode: h.mode,
    }
}

fn owner(h: &Header) -> Owner {
    (h.uid, h.gid)
}

/// Any of the three kinds of header.
#[derive(Debug, PartialEq, Eq)]
struct Header {
    /// Its own length.
    len: u64,
    dev: u32,
    ino: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    nlink: u32,
    rdev: u32,
    mtime: i64,
    /// The length of the name, with the NUL.
    name: u64,
    /// The length of what more there is of the header after the name; no afio
    /// has written any so far.
    extra: u64,
    size: u64,
}

/// How long a header is that starts with MAGIC.
fn header_len(magic: &[u8]) -> Result<u64, String> {
    // autoreviewed: original kept
    Ok(match magic {
        b"070707" => 76,
        b"070717" => 81,
        b"070727" => 116,
        b"070701" | b"070702" => return Err("a cpio header of the \"newc\" kind".into()),
        [0xc7, 0x71, ..] | [0x71, 0xc7, ..] => {
            return Err("a cpio header of the old binary kind".into());
        }
        _ => return Err("not an afio header".into()),
    })
}

/// A whole header, magic number included.
fn header(b: &[u8]) -> Result<Header, String> {
    // autorewritten
    let len = b.len() as u64;
    let (magic, rest) = b.split_at_checked(6).ok_or(TOO_SOON)?;
    let mut f = Fields(rest);
    let h = match magic {
        b"070727" => large_header(len, &mut f)?,
        b"070717" => small_header(len, 11, &mut f)?,
        _ => small_header(len, 6, &mut f)?,
    };
    if h.mode > 0xffff {
        return Err("a header with an impossible mode".into());
    }
    Ok(h)
}

/// 070707, and 070717 with more digits for the inode number.
fn small_header(len: u64, ino_digits: usize, f: &mut Fields<'_>) -> Result<Header, String> {
    // autorewritten
    Ok(Header {
        len,
        dev: f.octal(6)?,
        ino: f.octal(ino_digits)?,
        mode: f.octal(6)?,
        uid: f.octal(6)?,
        gid: f.octal(6)?,
        // Only the low 16 bits are here, so 0 is 65536.  65537 can't be told
        // from 1, where afio's inode numbers aren't one file's own.
        nlink: match f.octal(6)? {
            0 => 1 << 16,
            n => n,
        },
        rdev: f.octal(6)?,
        // Today's afio uses 070727 for anything past 31 bits.  An older one
        // wrote a time before 1970 as 32 bits here.
        mtime: match f.octal(11)? {
            t @ 0x8000_0000..=0xffff_ffff => t - (1 << 32),
            t => t,
        },
        name: f.octal(6)?,
        extra: 0,
        size: f.octal(11)?,
    })
}

/// 070727: afio's own, in hex but for the mode.
fn large_header(len: u64, f: &mut Fields<'_>) -> Result<Header, String> {
    // autorewritten
    let dev = f.hex(8)?;
    let ino = f.hex(16)?;
    f.letter(b'm')?;
    let mode = f.octal(6)?;
    let uid = f.hex(8)?;
    let gid = f.hex(8)?;
    let nlink = f.hex(8)?;
    let rdev = f.hex(8)?;
    // Two's complement: before 1970 it is negative.
    let mtime = i64::from_ne_bytes(f.hex::<u64>(16)?.to_ne_bytes());
    f.letter(b'n')?;
    let name = f.hex(4)?;
    let _flags: u64 = f.hex(4)?;
    let extra = f.hex(4)?;
    f.letter(b's')?;
    let size = f.hex(16)?;
    f.letter(b':')?;
    Ok(Header {
        len,
        dev,
        ino,
        mode,
        uid,
        gid,
        nlink,
        rdev,
        mtime,
        name,
        extra,
        size,
    })
}

const TOO_SOON: &str = "a header that ends too soon";

/// The fields of one header, one after another.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn octal<T: TryFrom<u64>>(&mut self, len: usize) -> Result<T, String> {
        self.number(len, 8)
    }

    fn hex<T: TryFrom<u64>>(&mut self, len: usize) -> Result<T, String> {
        self.number(len, 16)
    }

    /// Digits only: `sscanf`, which afio reads them with, would also take
    /// blanks and signs, but its writer never makes any.
    fn number<T: TryFrom<u64>>(&mut self, len: usize, radix: u32) -> Result<T, String> {
        // autorewritten
        let (field, rest) = self.0.split_at_checked(len).ok_or(TOO_SOON)?;
        self.0 = rest;
        // The longest are 16 hex digits, so it can't overflow.
        let mut n = 0;
        for &b in field {
            let digit = char::from(b)
                .to_digit(radix)
                .ok_or("a header with something else in a number's place")?;
            n = n * u64::from(radix) + u64::from(digit);
        }
        T::try_from(n).map_err(|_| "a header with a number too big for its field".into())
    }

    /// Passes over the letter C, which some fields have before them.
    fn letter(&mut self, c: u8) -> Result<(), String> {
        self.0 = self
            .0
            .strip_prefix(&[c])
            .ok_or("a header without one of its fixed letters")?;
        Ok(())
    }
}

/// FROM unpacked into OUT: a compressed member, or a slice of a big file.
/// Its first bytes say what it is compressed with.  Only .lzma has no magic
/// number, so there `by_name` counts: what the name says.
pub(crate) fn unpack(
    from: Range,
    by_name: Codec,
    tools: &Tools,
    out: &mut dyn DataSink,
) -> Result<DataEnd, DataError> {
    // autorewritten
    let bad = |e: io::Error| DataError::Bad(e.to_string());
    // As long as the longest magic number, lzop's.
    let mut head = [0; 9];
    let n = from.peek(0, &mut head).map_err(bad)?;
    let codec = match Codec::from_magic(&head[..n]) {
        Some(codec) => codec,
        None if by_name == Codec::Lzma => Codec::Lzma,
        None => {
            let text = "it should be compressed, and doesn't start like that";
            return Err(DataError::Bad(text.into()));
        }
    };
    let mut stream = codec::open(codec, from, tools, STREAM_MAX).map_err(bad)?;
    let bytes = push(&mut stream, out)?;
    let tail = stream.finish().map_err(DataError::Bad)?;
    Ok(DataEnd {
        bytes,
        zero_tail: tail.zeros > 0,
        // .lzma has no checksum either.
        unsummed: codec == Codec::Lzma,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::codec::TOOL_DIRS;
    use crate::set::{NullSink, SinkError};
    use std::path::Path;

    /// One member with a 070707 header.  FIELDS: dev, ino, mode, uid, gid,
    /// nlink, rdev, mtime.
    pub(crate) fn old(fields: [u32; 8], name: &[u8], data: &[u8]) -> Vec<u8> {
        let [dev, ino, mode, uid, gid, nlink, rdev, mtime] = fields;
        let mut out = format!(
            "070707{dev:06o}{ino:06o}{mode:06o}{uid:06o}{gid:06o}{nlink:06o}{rdev:06o}{mtime:011o}\
             {:06o}{:011o}",
            name.len() + 1,
            data.len()
        )
        .into_bytes();
        out.extend(name);
        out.push(0);
        out.extend(data);
        out
    }

    /// A plain file, as afio stores one it doesn't compress.
    pub(crate) fn plain(name: &[u8], data: &[u8]) -> Vec<u8> {
        old([1, 2, 0o100_644, 0, 0, 1, 1, 1000], name, data)
    }

    pub(crate) fn trailer(padding: usize) -> Vec<u8> {
        old([0, 0, 0, 0, 0, 1, 0, 0], TRAILER, &vec![0; padding])
    }

    fn large(
        mode: u32,
        ids: [u32; 4],
        mtime: i64,
        name: &[u8],
        extra: &[u8],
        data: &[u8],
    ) -> Vec<u8> {
        let [uid, gid, nlink, rdev] = ids;
        let mut out = format!(
            "070727{:08X}{:016X}m{mode:06o}{uid:08X}{gid:08X}{nlink:08X}{rdev:08X}{mtime:016X}\
             n{:04X}{:04X}{:04X}s{:016X}:",
            0x1_0301,
            0x1_2345_6789u64,
            name.len() + 1,
            0,
            extra.len(),
            data.len()
        )
        .into_bytes();
        out.extend(name);
        out.push(0);
        out.extend(extra);
        out.extend(data);
        out
    }

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    /// Keeps what it is given.
    #[derive(Default)]
    struct Keep(Vec<u8>);
    impl DataSink for Keep {
        fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
            self.0.extend(buf);
            Ok(())
        }
        fn hole(&mut self, _: u64) -> Result<(), SinkError> {
            unreachable!("afio has no holes")
        }
    }

    enum Got {
        Entry(Box<Entry>, Vec<u8>, Option<DataError>, bool),
        Skipped(Vec<u8>, Code, String),
    }

    /// The whole of a set.
    fn walk(set: Vec<u8>, codec: Option<Codec>) -> (Vec<Got>, Result<SetEnd, SetDamage>) {
        let mut r = Reader::new(Arc::new(set), codec, tools());
        let mut all = Vec::new();
        loop {
            match r.step() {
                Err(e) => return (all, Err(e)),
                Ok(Step::End(e)) => {
                    assert_eq!(r.offset(), r.src.size());
                    return (all, Ok(e));
                }
                Ok(Step::Skipped { name, code, text }) => all.push(Got::Skipped(name, code, text)),
                Ok(Step::Entry(e)) => {
                    let (mut keep, mut bad, mut tail) = (Keep::default(), None, false);
                    if e.kind == Kind::File {
                        match r.data(&mut keep) {
                            Ok(end) => {
                                assert_eq!(end.bytes, keep.0.len() as u64);
                                tail = end.zero_tail;
                            }
                            Err(e) => bad = Some(e),
                        }
                    }
                    all.push(Got::Entry(e, keep.0, bad, tail));
                }
            }
        }
    }

    /// The entries of a set with nothing wrong in it.
    fn sound(set: Vec<u8>, codec: Option<Codec>) -> (Vec<(Entry, Vec<u8>)>, SetEnd) {
        let (all, end) = walk(set, codec);
        let all = all.into_iter().map(|g| match g {
            Got::Entry(e, data, None, false) => (*e, data),
            Got::Entry(e, _, bad, tail) => panic!("{e:?}: {bad:?} {tail}"),
            Got::Skipped(name, code, text) => panic!("{name:?}: {code:?} {text}"),
        });
        (all.collect(), end.unwrap())
    }

    fn file(set: &[Vec<u8>], codec: Option<Codec>) -> (Vec<Got>, Result<SetEnd, SetDamage>) {
        walk(set.concat(), codec)
    }

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../tests/fixtures/afio/", $name)).to_vec()
        };
    }

    fn rel(s: &[u8]) -> RelPath {
        RelPath::clean(s).unwrap()
    }

    /// The tree of tests/fixtures/make.sh, whatever it was packed with.
    #[test]
    fn afios_own_archives_give_the_tree_they_were_made_of() {
        let text: String = (1..=4000).fold(String::new(), |s, i| s + &i.to_string() + "\n");
        for (set, codec) in [
            (fixture!("tree.afio.none"), None),
            (fixture!("tree.afio.gz"), Some(Codec::Gzip)),
            (fixture!("tree.afio.bz2"), Some(Codec::Bzip2)),
            (fixture!("tree.afio.lzma"), Some(Codec::Lzma)),
            (fixture!("tree.afio.xz"), Some(Codec::Xz)),
        ] {
            if let Some(p) = codec.and_then(|c| tools().missing(c)) {
                eprintln!("skipped: {p} isn't installed");
                continue;
            }
            let (all, end) = sound(set, codec);
            let get = |name: &[u8]| {
                let mut found = all.iter().filter(|(e, _)| e.path == rel(name));
                let one = found
                    .next()
                    .unwrap_or_else(|| panic!("no {}", rel(name).show()));
                assert!(found.next().is_none());
                one
            };
            let time = |name| get(name).0.mtime;
            assert_eq!(all.len(), 22);
            assert!(all[0].0.path.is_root());
            assert_eq!(get(b"a/small").1, b"hello\n");
            assert!(get(b"a/text").1 == text.as_bytes());
            assert_eq!(get(b"a/x.z").1, b"stored, though it ends in .z\n");
            assert_eq!(get(b"a/y.gz").1, [b'g'; 5000]);
            assert_eq!(get(b"a/tab\there \xff").1, b"odd\n");
            assert_eq!(get(b"a/empty").1, b"");
            let e = &get(b"a/setuid").0;
            assert_eq!((e.uid, e.gid, e.mode, e.size), (1, 4, 0o4755, Some(3)));
            let e = &get(b"a/text").0;
            assert_eq!((e.uid, e.gid, e.mode), (1, 4, 0o644));
            assert_eq!(e.size, codec.is_none().then_some(text.len() as u64));
            let e = &get(b"a/dir").0;
            assert_eq!((&e.kind, e.mode), (&Kind::Dir, 0o1777));
            assert_eq!(get(b"a/fifo").0.kind, Kind::Fifo);
            assert_eq!(get(b"a/sock").0.kind, Kind::Socket);
            let link = |t: &[u8]| Kind::Symlink { target: t.to_vec() };
            let e = &get(b"a/abs").0;
            assert_eq!((&e.kind, e.uid), (&link(b"/nonexistent/x"), 3));
            assert_eq!(get(b"a/up").0.kind, link(b"../../up"));
            assert_eq!(get(b"a/s1").0.kind, link(b"same"));
            for (one, to) in [(b"a/s2", b"a/s1"), (b"a/h2", b"a/h1"), (b"a/e2", b"a/e1")] {
                assert_eq!(get(one).0.kind, Kind::HardLink { to: rel(to) });
            }
            assert_eq!(get(b"a/h1").1, b"linked");
            assert_eq!(get(b"a/e1").0.size, Some(0));
            let at = |sec| Time { sec, nsec: 0 };
            assert_eq!(time(b"a/small"), at(1_580_702_706));
            assert_eq!(time(b"a/1960"), at(-315_521_755));
            assert_eq!(time(b"a/2050"), at(2_524_705_445));
            let names = vec![rel(b"a/h1"), rel(b"a/h2")];
            assert_eq!(end.split_links, [SplitLink { names, nlink: 3 }]);
            assert!(end.notes.is_empty(), "{:?}", end.notes);
        }
    }

    #[test]
    fn a_file_that_shrank_between_afios_two_passes_is_whole_and_said_to_have() {
        let (all, end) = walk(fixture!("zero-tail.afio.gz"), Some(Codec::Gzip));
        let [Got::Entry(e, data, None, true)] = &all[..] else {
            panic!("not one changed file");
        };
        assert_eq!(e.path, rel(b"a/text"));
        assert!(data.starts_with(b"1\n2\n") && data.ends_with(b"\n4000\n"));
        assert!(end.is_ok());
    }

    #[test]
    fn a_file_with_the_trailers_name_does_not_end_the_set() {
        let (all, end) = sound(fixture!("fake-trailer.afio.none"), None);
        let names: Vec<_> = all.iter().map(|(e, _)| e.path.bytes()).collect();
        assert_eq!(names, [b"TRAILER!!!", &b"z"[..]]);
        assert_eq!(end, SetEnd::default());
    }

    #[test]
    fn a_set_cut_anywhere_gives_what_came_before_and_says_where_it_ends() {
        for (set, codec) in [
            (fixture!("tree.afio.gz"), Some(Codec::Gzip)),
            (fixture!("fake-trailer.afio.none"), None),
        ] {
            let mut whole = Vec::new();
            for g in walk(set.clone(), codec).0 {
                if let Got::Entry(e, data, ..) = g {
                    whole.push((e, data));
                }
            }
            // After the trailer only its padding can be cut.
            let end = set.windows(10).rposition(|w| w == TRAILER).unwrap() + 11;
            for n in 0..set.len() {
                // Not every length of the padding and of the largest file.
                if n % 61 != 0 && (n > end || (4000..end - 200).contains(&n)) {
                    continue;
                }
                let (all, got) = walk(set[..n].to_vec(), codec);
                if n >= end {
                    assert_eq!(all.len(), whole.len());
                    let short = |t: &String| t.contains("shorter than afio made it");
                    assert!(got.unwrap().notes.iter().any(short), "{n}");
                    continue;
                }
                assert!(got.unwrap_err().offset <= n as u64, "{n}");
                for (i, (g, w)) in all.iter().zip(&whole).enumerate() {
                    match g {
                        Got::Entry(e, data, None, _) => assert!(*e == w.0 && *data == w.1),
                        // Only the last can have been cut.
                        Got::Entry(e, data, Some(DataError::Bad(_)), _) => {
                            assert!(*e == w.0 && w.1.starts_with(data));
                            assert_eq!(i, all.len() - 1);
                        }
                        Got::Skipped(_, code, _) => {
                            assert_eq!((*code, i), (Code::DataDamaged, all.len() - 1));
                        }
                        Got::Entry(..) => panic!("{n}"),
                    }
                }
            }
        }
    }

    #[test]
    fn no_flipped_bit_makes_it_panic_or_go_astray() {
        let set = fixture!("tree.afio.gz");
        for i in (0..set.len()).step_by(5) {
            let mut s = set.clone();
            s[i] ^= 1 << (i % 8);
            let (all, _) = walk(s, Some(Codec::Gzip));
            assert!(all.len() <= 25);
        }
    }

    #[test]
    fn every_kind_of_header_is_read_and_the_others_are_named() {
        let set = [
            old([1, 2, 0o100_644, 3, 4, 1, 1, 5], b"small", b"s"),
            b"070717000001000000000021006440000030000040000010000010000000000500000600000000001"
                .iter()
                .chain(b"inode\0i")
                .copied()
                .collect(),
            large(
                0o100_600,
                [100_000, u32::MAX, 1, 1],
                -5,
                b"large",
                b"more",
                b"l",
            ),
        ];
        let (all, _) = sound([&set.concat()[..], &trailer(9)].concat(), None);
        let of = |i: usize| {
            let e = &all[i].0;
            (
                e.path.bytes(),
                e.mode,
                e.uid,
                e.gid,
                e.mtime.sec,
                &all[i].1[..],
            )
        };
        assert_eq!(of(0), (&b"small"[..], 0o644, 3, 4, 5, &b"s"[..]));
        assert_eq!(of(1), (&b"inode"[..], 0o644, 3, 4, 5, &b"i"[..]));
        assert_eq!(
            of(2),
            (&b"large"[..], 0o600, 100_000, u32::MAX, -5, &b"l"[..])
        );
        for (start, what) in [
            (&b"070701"[..], "newc"),
            (b"070702", "newc"),
            (b"\xc7\x71\0\0\0\0", "binary"),
            (b"\x71\xc7\0\0\0\0", "binary"),
            (b"\x1f\x8b\x08\0\0\0", "not an afio header"),
        ] {
            let e = file(&[plain(b"a", b""), start.to_vec()], None)
                .1
                .unwrap_err();
            assert!(e.text.contains(what), "{}", e.text);
            assert_eq!(e.offset, 78);
        }
    }

    #[test]
    fn a_header_that_afio_never_writes_is_damage() {
        let good = plain(b"name", b"data");
        for (at, with) in [
            (6, " "),
            (12, "+"),
            (18, "8"),
            (64, "-"),
            (18, "7777"),
            (70, "x"),
        ] {
            let mut s = good.clone();
            s[at..at + with.len()].copy_from_slice(with.as_bytes());
            // A mode of 0777_7xx is over 16 bits.
            assert!(walk(s, None).1.is_err(), "{at} {with}");
        }
        let good = large(0o100_600, [0, 0, 1, 1], 0, b"name", b"", b"data");
        for at in [30, 85, 98, 115] {
            let mut s = good.clone();
            s[at] = b'x';
            let e = walk(s, None).1.unwrap_err();
            assert!(e.text.contains("letters"), "{}", e.text);
        }
    }

    #[test]
    fn hostile_lengths_are_damage_and_take_no_memory() {
        // A name of 0 and of more than Linux has, and one without a NUL.
        for (name, what) in [
            ("0000", "0 bytes"),
            ("FFFF", "65535 bytes"),
            ("0003", "no end"),
        ] {
            let mut s = large(0o100_600, [0, 0, 1, 1], 0, b"name", b"", b"data");
            s[86..90].copy_from_slice(name.as_bytes());
            let e = walk(s, None).1.unwrap_err();
            assert!(e.text.contains(what), "{}", e.text);
        }
        for size in ["FFFFFFFFFFFFFFFF", "7FFFFFFFFFFFFFFF", "0000100000000000"] {
            for mode in ["m100600", "m040700", "m120777"] {
                let mut s = large(0o100_600, [0, 0, 1, 1], 0, b"name", b"", b"data");
                s[99..115].copy_from_slice(size.as_bytes());
                s[30..37].copy_from_slice(mode.as_bytes());
                let (all, end) = walk(s, None);
                assert!(end.is_err());
                if let Some(Got::Entry(e, data, bad, _)) = all.first() {
                    if e.kind == Kind::File {
                        assert!(data == b"data" && bad.is_some());
                    }
                }
            }
        }
    }

    #[test]
    fn only_a_set_named_for_a_compressor_has_compressed_files() {
        let packed = crate::gzip::tests::pack(b"plain");
        let flagged = old([1, 2, 0o100_644, 0, 0, 1, 0, 0], b"f.z", &packed);
        let set = [flagged, plain(b"g.z", &packed), trailer(0)].concat();
        let (all, _) = sound(set.clone(), Some(Codec::Gzip));
        assert_eq!(
            (all[0].0.path.bytes(), &all[0].1[..]),
            (&b"f"[..], &b"plain"[..])
        );
        assert_eq!(
            (all[1].0.path.bytes(), &all[1].1[..]),
            (&b"g.z"[..], &packed[..])
        );
        let (all, _) = sound(set, None);
        assert_eq!(
            (all[0].0.path.bytes(), &all[0].1[..]),
            (&b"f.z"[..], &packed[..])
        );
    }

    #[test]
    fn a_damaged_compressed_file_costs_only_itself() {
        let packed = |name: &[u8], data: &[u8]| old([1, 2, 0o100_644, 0, 0, 1, 0, 0], name, data);
        let mut wrong = crate::gzip::tests::pack(b"plain");
        let n = wrong.len();
        wrong[n - 6] ^= 1;
        let set = [
            packed(b"crc.z", &wrong),
            packed(b"cut.z", &wrong[..18]),
            packed(b"not.z", b"no such thing"),
            packed(b"dir/.z", &wrong),
            plain(b"next", b"n"),
            trailer(0),
        ];
        let (all, end) = file(&set, Some(Codec::Gzip));
        for (g, want) in all.iter().zip([&b"plain"[..], b"pla", b""]) {
            let Got::Entry(e, data, Some(DataError::Bad(_)), _) = g else {
                panic!("not damaged");
            };
            assert_eq!(data, want, "{}", e.path.show());
        }
        assert!(matches!(&all[3], Got::Skipped(_, Code::BadName, _)));
        assert!(matches!(&all[4], Got::Entry(_, d, None, _) if d == b"n"));
        assert!(end.is_ok());
    }

    #[test]
    fn a_device_has_its_number_whichever_way_afio_stored_it() {
        let dev = |fields| {
            sound([old(fields, b"d", b""), trailer(0)].concat(), None)
                .0
                .remove(0)
                .0
        };
        let numbers = |major, minor| Kind::Block { major, minor };
        // /dev/vda1, 254:1, and /dev/nvme0n1p1, 259:1.
        assert_eq!(
            dev([5, 7, 0o060_660, 0, 6, 1, 254 << 8 | 1, 0]).kind,
            numbers(254, 1)
        );
        assert_eq!(
            dev([1, 0o1401, 0o060_660, 0, 6, 1, 0, 0]).kind,
            numbers(259, 1)
        );
        // A minor over 255, and overlayfs's whiteout.
        let r = 0x0010_0801;
        assert_eq!(
            dev([r >> 16, r & 0xffff, 0o060_660, 0, 0, 1, 0, 0]).kind,
            numbers(8, 0x101)
        );
        let whiteout = Kind::Char { major: 0, minor: 0 };
        assert_eq!(dev([0, 0, 0o020_000, 0, 0, 1, 0, 0]).kind, whiteout);
    }

    #[test]
    fn a_link_is_one_only_to_an_earlier_name_with_all_the_same_marks() {
        let h = |mode, nlink, mtime| [1, 9, mode, 0, 0, nlink, 1, mtime];
        let f = 0o100_644;
        let set = [
            old(h(f, 2, 5), b"one", b"1"),
            // The same inode number means nothing without more than one link,
            old(h(f, 1, 5), b"lone", b""),
            // nor with another time or mode, nor for a directory.
            old(h(f, 2, 6), b"later", b""),
            old(h(0o100_600, 2, 5), b"mode", b""),
            old(h(0o040_755, 2, 5), b"dir", b""),
            old(h(f, 2, 5), b"link", b""),
            trailer(0),
        ];
        let (all, end) = sound(set.concat(), None);
        let links: Vec<_> = all
            .iter()
            .filter(|(e, _)| matches!(e.kind, Kind::HardLink { .. }))
            .map(|(e, _)| (e.path.bytes(), e.kind.clone()))
            .collect();
        assert_eq!(links, [(&b"link"[..], Kind::HardLink { to: rel(b"one") })]);
        let split: Vec<_> = end.split_links.iter().map(|s| s.names[0].bytes()).collect();
        assert_eq!(split, [&b"later"[..], b"mode"]);
    }

    /// The names a set gives, and the link's first name or what became of it.
    fn links(set: &[Vec<u8>]) -> Vec<(String, Result<Option<String>, String>)> {
        let name = |n: &[u8]| String::from_utf8(n.to_vec()).unwrap();
        let (all, end) = file(set, None);
        assert!(end.is_ok());
        let one = |g: Got| match g {
            Got::Skipped(n, code, text) => {
                assert_eq!(code, Code::LinkTarget);
                (name(&n), Err(text))
            }
            Got::Entry(e, ..) => {
                let to = match e.kind {
                    Kind::HardLink { to } => Some(name(to.bytes())),
                    _ => None,
                };
                (name(e.path.bytes()), Ok(to))
            }
        };
        all.into_iter().map(one).collect()
    }

    /// An afio before 2.4.8 cut inode numbers to 16 bits, and two files can
    /// have the same one then.
    #[test]
    fn a_link_that_could_be_to_two_files_is_told_by_its_owner_or_not_made() {
        let h = |mode, uid| [1, 7, mode, uid, 0, 2, 1, 5];
        let f = 0o100_644;
        let to = |n: &str, to: &str| (n.to_string(), Ok(Some(to.to_string())));
        let own = |n: &str| (n.to_string(), Ok(None));
        let set = [
            old(h(f, 1000), b"a", b"AAAA"),
            old(h(f, 0), b"b", b"BBBB"),
            old(h(f, 1000), b"a2", b""),
            old(h(f, 0), b"b2", b""),
            trailer(0),
        ];
        let want = [own("a"), own("b"), to("a2", "a"), to("b2", "b")];
        assert_eq!(links(&set), want);

        // The same owner too, or one that neither has.
        let set = [
            old(h(f, 0), b"a", b"AAAA"),
            old(h(f, 0), b"b", b"BBBB"),
            old(h(f, 0), b"a2", b""),
            old(h(f, 9), b"c", b""),
            // Nothing can be missing from these.
            old(h(0o010_644, 0), b"p", b""),
            old(h(0o010_644, 9), b"q", b""),
            old(h(0o010_644, 9), b"q2", b""),
            old(h(0o100_600, 0), b"e", b""),
            old(h(0o100_600, 9), b"e2", b""),
            trailer(0),
        ];
        let mut got = links(&set);
        assert!(got.remove(3).1.unwrap_err().contains("another owner"));
        assert!(got.remove(2).1.unwrap_err().contains("several"));
        let alone = ["a", "b", "p", "q", "e", "e2"].map(own);
        assert_eq!(got[..4], alone[..4]);
        assert_eq!(got[4], to("q2", "q"));
        assert_eq!(got[5..], alone[4..]);
    }

    /// A file in a snapshot of btrfs has the number of the file it is a snapshot of, its
    /// owner, link count and times, and another device.
    #[test]
    fn a_snapshots_files_are_no_links_to_those_it_is_of() {
        let h = |dev| [dev, 300, 0o100_644, 0, 0, 2, 1, 5];
        let set = [
            old(h(0x2d), b"usr/a", b"data"),
            old(h(0x2d), b"usr/b", b""),
            old(h(0x31), b"snap/usr/a", b"data"),
            old(h(0x31), b"snap/usr/b", b""),
            trailer(0),
        ];
        let (all, end) = sound(set.concat(), None);
        let kinds: Vec<_> = all.iter().map(|m| m.0.kind.clone()).collect();
        let to = |n: &[u8]| Kind::HardLink { to: rel(n) };
        let want = [Kind::File, to(b"usr/a"), Kind::File, to(b"snap/usr/a")];
        assert_eq!(kinds, want);
        assert!(end.split_links.is_empty());
    }

    #[test]
    fn a_link_count_of_65536_is_0_in_the_header() {
        let h = |nlink| [1, 7, 0o100_644, 0, 0, nlink, 1, 5];
        let set = [old(h(0), b"a", b"data"), old(h(0), b"b", b""), trailer(0)].concat();
        let (all, end) = sound(set, None);
        assert_eq!(all[1].0.kind, Kind::HardLink { to: rel(b"a") });
        let names = vec![rel(b"a"), rel(b"b")];
        let nlink = 65536;
        assert_eq!(end.split_links, [SplitLink { names, nlink }]);
    }

    #[test]
    fn a_links_two_headers_can_be_of_different_kinds() {
        // Only 070727 has the device's upper bits: 259:1 here.
        let first = {
            let mut l = large(0o100_644, [0, 0, 2, 1], 7, b"first", b"", b"x");
            l[14..30].copy_from_slice(b"0000000000000009");
            l
        };
        let second = old([0x0301, 9, 0o100_644, 0, 0, 2, 1, 7], b"second", b"");
        let (all, end) = sound([first, second, trailer(0)].concat(), None);
        assert_eq!(all[1].0.kind, Kind::HardLink { to: rel(b"first") });
        assert!(end.split_links.is_empty());
    }

    #[test]
    fn what_gives_no_file_is_said_and_so_are_the_links_to_it() {
        let h = |mode, ino, nlink| [1, ino, mode, 0, 0, nlink, 1, 5];
        let set = [
            old(h(0o100_644, 1, 3), b"../out", b"data"),
            old(h(0o100_644, 1, 3), b"in", b""),
            old(h(0o100_644, 1, 3), b"a/../../b", b""),
            old(
                [1, 1, 0o100_644, 0, 0, 1, 2, 5],
                b"CONTROL_FILE/x",
                b"rm -rf",
            ),
            old(h(0o120_777, 4, 2), b"no-target", b""),
            old(h(0o120_777, 5, 1), b"nul", b"a\0b"),
            old(h(0o120_777, 6, 1), b"long", &[b'x'; 4096]),
            old(h(0o150_000, 7, 1), b"what", b"skipped"),
            old(h(0o100_644, 8, 1), b"after", b"a"),
            trailer(0),
        ];
        let (all, end) = file(&set, None);
        let codes: Vec<_> = all
            .iter()
            .map(|g| match g {
                Got::Skipped(name, code, _) => (&name[..], Some(*code)),
                Got::Entry(e, ..) => (e.path.bytes(), None),
            })
            .collect();
        assert_eq!(
            codes,
            [
                (&b"../out"[..], Some(Code::BadName)),
                (b"in", Some(Code::LinkTarget)),
                (b"a/../../b", Some(Code::BadName)),
                (b"CONTROL_FILE/x", Some(Code::Unsupported)),
                (b"no-target", Some(Code::DataDamaged)),
                (b"nul", Some(Code::DataDamaged)),
                (b"long", Some(Code::DataDamaged)),
                (b"what", Some(Code::Unsupported)),
                (b"after", None),
            ]
        );
        assert!(end.unwrap().split_links.is_empty());
    }

    #[test]
    fn a_target_afio_may_have_cut_is_reported_and_the_link_still_made() {
        let link =
            |ino, name: &[u8], n| old([1, ino, 0o120_777, 0, 0, 2, 0, 0], name, &vec![b'x'; n]);
        let set = [
            link(1, b"whole", 1022),
            link(1, b"whole2", 0),
            link(2, b"cut", 1023),
            link(2, b"cut2", 0),
            trailer(0),
        ];
        let (all, end) = file(&set, None);
        let got: Vec<_> = all
            .iter()
            .map(|g| match g {
                Got::Skipped(name, code, _) => (&name[..], Some(*code)),
                Got::Entry(e, ..) => (e.path.bytes(), None),
            })
            .collect();
        let bad = Some(Code::DataDamaged);
        let want: [(&[u8], _); 6] = [
            (b"whole", None),
            (b"whole2", None),
            (b"cut", bad),
            (b"cut", None),
            (b"cut2", bad),
            (b"cut2", None),
        ];
        assert_eq!(got, want);
        assert!(end.unwrap().notes.is_empty());
    }

    #[test]
    fn what_follows_the_end_is_noted() {
        let mut set = [plain(b"a", b""), trailer(50)].concat();
        assert!(sound(set.clone(), None).1.notes.is_empty());
        set.extend(plain(b"second archive", b""));
        let (all, end) = sound(set, None);
        assert_eq!((all.len(), end.notes.len()), (1, 1));
        assert!(end.notes[0].contains("follow"));
    }

    #[test]
    fn data_without_a_checksum_are_told_from_the_rest() {
        let packed = crate::gzip::tests::pack(b"plain");
        let set = [
            old([1, 2, 0o100_644, 0, 0, 1, 0, 0], b"f.z", &packed),
            plain(b"stored", b"s"),
            plain(b"empty", b""),
            trailer(0),
        ];
        let mut r = Reader::new(Arc::new(set.concat()), Some(Codec::Gzip), tools());
        let mut next = || {
            assert!(matches!(r.step(), Ok(Step::Entry(_))));
            r.data(&mut NullSink::default()).unwrap().unsummed
        };
        assert_eq!([next(), next(), next()], [false, true, false]);
    }

    #[test]
    fn data_can_be_left_or_fail_and_the_next_member_still_comes() {
        struct Full(SinkError);
        impl DataSink for Full {
            fn data(&mut self, _: &[u8]) -> Result<(), SinkError> {
                Err(self.0.clone())
            }
            fn hole(&mut self, _: u64) -> Result<(), SinkError> {
                Ok(())
            }
        }
        let set = [
            plain(b"a", b"1"),
            plain(b"b", b"2"),
            plain(b"c", b"3"),
            trailer(0),
        ]
        .concat();
        let mut r = Reader::new(Arc::new(set), None, Tools::default());
        assert!(r.data(&mut NullSink::default()).is_err());
        assert!(matches!(r.step(), Ok(Step::Entry(_))));
        assert!(matches!(r.step(), Ok(Step::Entry(_))));
        for e in [SinkError::File("f".into()), SinkError::Stop("s".into())] {
            let got = r.data(&mut Full(e.clone()));
            // Once only: the second time there is nothing left.
            assert!(got == Err(DataError::Sink(e)) || matches!(got, Err(DataError::Bad(_))));
        }
        assert!(matches!(r.step(), Ok(Step::Entry(e)) if e.path == rel(b"c")));
    }

    #[test]
    fn an_old_afios_time_before_1970_is_negative() {
        let t = |t| {
            sound(
                [old([1, 1, 0o100_644, 0, 0, 1, 1, t], b"f", b""), trailer(0)].concat(),
                None,
            )
            .0[0]
                .0
                .mtime
                .sec
        };
        assert_eq!(t(u32::MAX), -1);
        assert_eq!(t(0x7fff_ffff), 0x7fff_ffff);
    }
}
