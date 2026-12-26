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
    use super::{Header, LINK_SUSPECT, NAME_MAX, Reader, header, header_len, unpack};
    use crate::codec::{Codec, TOOL_DIRS, Tools};
    use crate::entry::{Entry, Kind, RelPath, Time};
    use crate::gzip::tests::pack;
    use crate::set::{DataEnd, DataError, DataSink, NullSink, SetReader, SinkError, Step};
    use crate::source::{Range, Source};
    use std::io::{self, ErrorKind};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    // ---- Making sets ----

    /// One member with a 070707 header.  FIELDS: dev, ino, mode, uid, gid,
    /// nlink, rdev, mtime.
    pub(crate) fn old(fields: [u32; 8], name: &[u8], data: &[u8]) -> Vec<u8> {
        // autoreviewed: original kept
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
        old([0, 0, 0, 0, 0, 1, 0, 0], b"TRAILER!!!", &vec![0; padding])
    }

    /// What the tests' members are made from.  The lengths don't count:
    /// `small` and `large` put in the right ones.
    const FILE: Header = Header {
        len: 0,
        dev: 1,
        ino: 2,
        mode: 0o100_644,
        uid: 0,
        gid: 0,
        nlink: 1,
        rdev: 0,
        mtime: 5,
        name: 0,
        extra: 0,
        size: 0,
    };
    const LINKED: Header = Header { nlink: 2, ..FILE };
    const SYMLINK: Header = Header {
        mode: 0o120_777,
        ..FILE
    };

    /// A member with a 070707 header.
    fn small(h: &Header, name: &str, data: &[u8]) -> Vec<u8> {
        let (ino, mtime) = (h.ino.try_into().unwrap(), h.mtime.try_into().unwrap());
        let fields = [h.dev, ino, h.mode, h.uid, h.gid, h.nlink, h.rdev, mtime];
        old(fields, name.as_bytes(), data)
    }

    /// A member with a 070727 header, and EXTRA after its name.
    fn large(h: &Header, name: &str, extra: &str, data: &[u8]) -> Vec<u8> {
        // autorewritten
        let head = format!(
            "070727{:08X}{:016X}m{:06o}{:08X}{:08X}{:08X}{:08X}{:016X}n{:04X}0000{:04X}s{:016X}:\
             {name}\0{extra}",
            h.dev,
            h.ino,
            h.mode,
            h.uid,
            h.gid,
            h.nlink,
            h.rdev,
            h.mtime,
            name.len() + 1,
            extra.len(),
            data.len()
        );
        [head.as_bytes(), data].concat()
    }

    /// A member `name` with four bytes of data, whose header says SIZE.
    fn of_size(h: &Header, size: u64) -> Vec<u8> {
        let mut member = large(h, "name", "", b"data");
        member[99..115].copy_from_slice(format!("{size:016X}").as_bytes());
        member
    }

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../tests/fixtures/afio/", $name)).to_vec()
        };
    }

    // ---- Telling what a set gives ----

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    fn reader(set: impl Source + 'static, codec: Option<Codec>) -> Reader {
        Reader::new(Arc::new(set), codec, tools())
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

    /// BYTES in a line: of more than 40 only the start, and how many.
    fn short(bytes: &[u8]) -> String {
        if bytes.len() <= 40 {
            bytes.escape_ascii().to_string()
        } else {
            format!("{}...{}", bytes[..4].escape_ascii(), bytes.len())
        }
    }

    fn show(path: &RelPath) -> String {
        short(path.bytes())
    }

    /// `KIND#FILE NAME`, where FILE is `Entry::file`, and then a link's end
    /// or a device's number.
    fn entry(e: &Entry) -> String {
        // autorewritten
        let (kind, more) = match &e.kind {
            Kind::File => ("file", String::new()),
            Kind::HardLink { to } => ("link", format!(" -> {}", show(to))),
            Kind::Dir => ("dir", String::new()),
            Kind::Symlink { target } => ("symlink", format!(" -> {}", short(target))),
            Kind::Char { major, minor } => ("char", format!(" {major}:{minor}")),
            Kind::Block { major, minor } => ("block", format!(" {major}:{minor}")),
            Kind::Fifo => ("fifo", String::new()),
            Kind::Socket => ("socket", String::new()),
        };
        let file = e.file.map_or(String::new(), |n| format!("#{n}"));
        format!("{kind}{file} {}{more}", show(&e.path))
    }

    /// The last entry's data and what is said of them; `summed` if a
    /// checksum showed that they are right.
    fn data(r: &mut Reader) -> String {
        // autorewritten
        let mut keep = Keep::default();
        let said = match r.data(&mut keep) {
            Ok(end) => {
                assert_eq!(end.bytes, keep.0.len() as u64);
                let summed = end.bytes > 0 && !end.unsummed;
                let zeros = if end.zero_tail { ", zeros follow" } else { "" };
                format!("{}{zeros}", if summed { ", summed" } else { "" })
            }
            Err(DataError::Bad(why)) => format!(", but {why}"),
            Err(DataError::Sink(e)) => panic!("{e:?}"),
        };
        format!(" '{}'{said}", short(&keep.0))
    }

    /// What the next step gives, a line for each thing, and whether it is
    /// the last.
    fn next(r: &mut Reader) -> (Vec<String>, bool) {
        // autorewritten
        match r.step() {
            Ok(Step::Entry(e)) => {
                let has_data = e.kind == Kind::File || e.has_data;
                let data = if has_data { data(r) } else { String::new() };
                (vec![entry(&e) + &data], false)
            }
            Ok(Step::Skipped { name, code, text }) => {
                let line = format!("skipped {}: {code:?}: {text}", short(&name));
                (vec![line], false)
            }
            Ok(Step::End(end)) => {
                let mut lines = Vec::new();
                for split in end.split_links {
                    let names: Vec<_> = split.names.iter().map(show).collect();
                    lines.push(format!("split {} of {}", names.join(" "), split.nlink));
                }
                lines.extend(end.notes.iter().map(|n| format!("note: {n}")));
                lines.push("end".into());
                (lines, true)
            }
            Err(e) => (vec![format!("damage at {}: {}", e.offset, e.text)], true),
        }
    }

    /// All that R still gives.
    fn rest(mut r: Reader) -> Vec<String> {
        // autorewritten
        let mut all = Vec::new();
        while all.len() < 1000 {
            let (lines, last) = next(&mut r);
            all.extend(lines);
            if last {
                return all;
            }
        }
        panic!("it doesn't end: {:?}", &all[..9]);
    }

    /// All that a set gives whose name has no compressor.
    fn all(set: &[u8]) -> Vec<String> {
        rest(reader(set.to_vec(), None))
    }

    /// The same of an `.afio.gz`.
    fn all_gz(set: &[u8]) -> Vec<String> {
        rest(reader(set.to_vec(), Some(Codec::Gzip)))
    }

    /// What MEMBERS give in a whole set, without the `end`.
    fn told(members: &[Vec<u8>]) -> Vec<String> {
        until_end(all(&[&members.concat()[..], &trailer(0)].concat()))
    }

    fn told_gz(members: &[Vec<u8>]) -> Vec<String> {
        until_end(all_gz(&[&members.concat()[..], &trailer(0)].concat()))
    }

    fn until_end(mut lines: Vec<String>) -> Vec<String> {
        assert_eq!(lines.pop().unwrap(), "end", "{lines:?}");
        lines
    }

    /// The entry of a set's first member.
    fn first(set: Vec<u8>, codec: Option<Codec>) -> Entry {
        match reader(set, codec).step() {
            Ok(Step::Entry(e)) => *e,
            _ => panic!("no entry"),
        }
    }

    const NO_TRAILER: &str = "the set ends without afio's trailer";
    const SHORTER: &str = "note: the set file is shorter than afio made it, after its last member";
    const MORE: &str = "note: other data follow the set's trailer; they weren't read";

    // ---- The set ----

    /// The tree of tests/fixtures/make.sh, in five forms and whether each
    /// has a checksum.
    fn trees() -> Vec<(Vec<u8>, Option<Codec>, bool)> {
        // autorewritten
        let mut trees = vec![
            (fixture!("tree.afio.none"), None, false),
            (fixture!("tree.afio.gz"), Some(Codec::Gzip), true),
            (fixture!("tree.afio.bz2"), Some(Codec::Bzip2), true),
            (fixture!("tree.afio.lzma"), Some(Codec::Lzma), false),
            (fixture!("tree.afio.xz"), Some(Codec::Xz), true),
        ];
        trees.retain(|(_, codec, _)| {
            let missing = codec.and_then(|c| tools().missing(c));
            if let Some(program) = missing {
                eprintln!("skipped: {program} isn't installed");
            }
            missing.is_none()
        });
        trees
    }

    #[test]
    fn afios_own_archives_give_the_tree_they_were_made_of() {
        // autorewritten
        for (set, codec, summed) in trees() {
            let summed = if summed { ", summed" } else { "" };
            let want = [
                "dir ", // the tree's top
                "dir a",
                "file a/1960 'old\\n'",
                "file a/2050 'late\\n'",
                "symlink a/abs -> /nonexistent/x",
                "dir a/dir",
                "file#0 a/e1 ''",
                "link#0 a/e2 -> a/e1 ''",
                "file a/empty ''",
                "fifo a/fifo",
                "file#1 a/h1 'linked'",
                "link#1 a/h2 -> a/h1 'linked'",
                "symlink#2 a/s1 -> same",
                "link#2 a/s2 -> a/s1",
                "file a/setuid 'su\\n'",
                "file a/small 'hello\\n'",
                "socket a/sock",
                "file a/tab\\there \\xff 'odd\\n'",
                // The only one that afio found worth compressing.
                &format!("file a/text '1\\n2\\n...18893'{summed}"),
                "symlink a/up -> ../../up",
                "file a/x.z 'stored, though it ends in .z\\n'",
                "file a/y.gz 'gggg...5000'",
                "split a/h1 a/h2 of 3",
                "end",
            ];
            assert_eq!(rest(reader(set, codec)), want);
        }
    }

    /// Goes on to the member NAME of a tree.
    fn find(r: &mut Reader, name: &str) -> Entry {
        for _ in 0..30 {
            match r.step() {
                Ok(Step::Entry(e)) if show(&e.path) == name => return *e,
                _ => {}
            }
        }
        panic!("no {name}")
    }

    #[test]
    fn afios_own_archives_keep_mode_owner_time_and_size() {
        // autorewritten
        for (set, codec, _) in trees() {
            // A compressed file's own length isn't recorded.
            let text_size = codec.is_none().then_some(18893);
            let mut r = reader(set, codec);
            for (name, mode, owner, time, size) in [
                ("a/1960", 0o644, (0, 0), -315_521_755, Some(4)),
                ("a/2050", 0o644, (0, 0), 2_524_705_445, Some(5)),
                ("a/abs", 0o777, (3, 3), 1_580_702_706, None),
                ("a/dir", 0o1777, (0, 0), 1_580_702_706, None),
                ("a/setuid", 0o4755, (1, 4), 1_580_702_706, Some(3)),
                ("a/text", 0o644, (1, 4), 1_580_702_706, text_size),
            ] {
                let e = find(&mut r, name);
                let got = (e.mode, (e.uid, e.gid), e.mtime.sec, e.size);
                assert_eq!(got, (mode, owner, time, size), "{name}");
            }
        }
    }

    #[test]
    fn a_large_file_comes_whole_from_each_form() {
        // autorewritten
        let lines: Vec<_> = (1..=4000).map(|i| i.to_string()).collect();
        let text = lines.join("\n") + "\n";
        for (set, codec, _) in trees() {
            let mut r = reader(set, codec);
            find(&mut r, "a/text");
            let mut keep = Keep::default();
            r.data(&mut keep).unwrap();
            assert!(keep.0 == text.as_bytes(), "{codec:?}");
        }
    }

    #[test]
    fn a_file_that_shrank_between_afios_two_passes_is_whole_and_said_to_have() {
        let want = [
            "file a/text '1\\n2\\n...18893', summed, zeros follow",
            "end",
        ];
        assert_eq!(all_gz(&fixture!("zero-tail.afio.gz")), want);
    }

    #[test]
    fn a_file_with_the_trailers_name_does_not_end_the_set() {
        let want = [
            "file TRAILER!!! 'not the end\\n'",
            "file z 'after\\n'",
            "end",
        ];
        assert_eq!(all(&fixture!("fake-trailer.afio.none")), want);
    }

    #[test]
    fn mode_0_without_the_trailers_name_does_not_end_the_set() {
        assert_eq!(
            told(&[small(&Header { mode: 0, ..FILE }, "TRAILER!!", b"")]),
            ["skipped TRAILER!!: Unsupported: a member of an unknown type (0)"]
        );
    }

    /// Where each member of SET starts, where its data do and where they
    /// end.  The last one is the trailer.
    fn places(set: &[u8]) -> Vec<[usize; 3]> {
        // autorewritten
        let mut places = Vec::new();
        let mut start = 0;
        loop {
            let len = header_len(&set[start..start + 6]).unwrap();
            let h = header(&set[start..start + usize::try_from(len).unwrap()]).unwrap();
            let data = start + usize::try_from(h.len + h.name).unwrap();
            let end = data + usize::try_from(h.size).unwrap();
            places.push([start, data, end]);
            if h.mode == 0 {
                return places;
            }
            start = end;
        }
    }

    #[test]
    fn a_set_cut_anywhere_gives_what_came_before_and_says_where_it_ends() {
        // autorewritten
        for (set, codec) in [
            (fixture!("tree.afio.gz"), Some(Codec::Gzip)),
            (fixture!("fake-trailer.afio.none"), None),
        ] {
            let whole = rest(reader(set.clone(), codec));
            let places = places(&set);
            for (i, &[start, data, end]) in places.iter().enumerate() {
                // What it gives from this member on, if it is cut at N.
                let cut = |n: usize| {
                    let mut got = rest(reader(set[..n].to_vec(), codec));
                    assert_eq!(got[..i], whole[..i], "cut at {n}");
                    got.split_off(i)
                };
                assert_eq!(cut(start), [format!("damage at {start}: {NO_TRAILER}")]);
                for n in start + 1..data {
                    let want = format!("damage at {start}: the set ends within a header");
                    assert_eq!(cut(n), [want]);
                }
                // Not every length of the large file and the padding.
                for n in (data..end).step_by(1 + (end - data) / 50) {
                    let got = cut(n);
                    if i + 1 < places.len() {
                        assert_ne!(got[0], whole[i], "cut at {n}");
                        assert_eq!(got[1..], [format!("damage at {n}: {NO_TRAILER}")]);
                    } else {
                        let mut want = whole[i..].to_vec();
                        want.insert(want.len() - 1, SHORTER.into());
                        assert_eq!(got, want);
                    }
                }
            }
        }
    }

    #[test]
    fn a_flipped_bit_costs_nothing_before_it_and_in_data_nothing_after_it() {
        // autorewritten
        let set = fixture!("tree.afio.gz");
        let whole = all_gz(&set);
        let mut places = places(&set);
        // Its padding is another test's.
        let [trailer, name_end, _] = places.pop().unwrap();
        let flipped = |at: usize| {
            let mut set = set.clone();
            set[at] ^= 1 << (at % 8);
            all_gz(&set)
        };
        for (i, &[start, data, end]) in places.iter().enumerate() {
            for at in (start..data).step_by(5) {
                assert_eq!(flipped(at)[..i], whole[..i], "a flip at {at}");
            }
            for at in (data..end).step_by(1 + (end - data) / 50) {
                let got = flipped(at);
                assert_eq!(got[..i], whole[..i], "a flip at {at}");
                // The next one can be a link to it.
                assert_eq!(got[i + 2..], whole[i + 2..], "a flip at {at}");
            }
        }
        for at in trailer..name_end {
            let got = flipped(at);
            assert_eq!(got[..places.len()], whole[..places.len()], "{at}");
        }
    }

    /// A medium that gives a byte at a time, is interrupted before each, and
    /// can't be read at BAD.
    struct Worn {
        bytes: Vec<u8>,
        bad: u64,
        interrupted: AtomicBool,
    }

    impl Source for Worn {
        fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
            if !self.interrupted.fetch_xor(true, Ordering::Relaxed) {
                return Err(ErrorKind::Interrupted.into());
            }
            if pos == self.bad {
                return Err(io::Error::other("a bad place"));
            }
            self.bytes.read_at(&mut buf[..1], pos)
        }
        fn size(&self) -> u64 {
            self.bytes.size()
        }
    }

    fn worn(bytes: Vec<u8>, bad: u64) -> Worn {
        let interrupted = AtomicBool::new(false);
        Worn {
            bytes,
            bad,
            interrupted,
        }
    }

    #[test]
    fn a_medium_that_reads_slowly_gives_the_same() {
        let set = fixture!("tree.afio.gz");
        let slow = reader(worn(set.clone(), u64::MAX), Some(Codec::Gzip));
        assert_eq!(rest(slow), all_gz(&set));
    }

    #[test]
    fn a_bad_place_costs_what_is_there() {
        // autorewritten
        // They start at 0, 81 and 161, and their data at 78, 159 and 248.
        let (file, link) = (small(&FILE, "f", b"one"), small(&SYMLINK, "l", b"to"));
        let set = [file, link, trailer(3)].concat();
        let bad = |place| rest(reader(worn(set.clone(), place), None));
        let (file, link) = ("file f 'one'", "symlink l -> to");
        for place in [0, 5, 6, 75, 76, 77] {
            assert_eq!(bad(place), ["damage at 0: can't be read: a bad place"]);
        }
        assert_eq!(bad(79), ["file f 'o', but a bad place", link, "end"]);
        assert_eq!(bad(81), [file, "damage at 81: can't be read: a bad place"]);
        let no_target = "skipped l: DataDamaged: a symbolic link's target can't be read";
        assert_eq!(bad(160), [file, no_target, "end"]);
        let after = "damage at 161: can't be read after its trailer: a bad place";
        assert_eq!(bad(249), [file, link, after]);
    }

    #[test]
    fn only_zeros_can_follow_the_trailer_without_a_note() {
        // autorewritten
        let mut set = [trailer(50), vec![0; 200_000]].concat();
        assert_eq!(all(&set), ["end"]);
        // Its header and name have 87 bytes.
        for at in [87, 87 + 65_535, 87 + 65_536, set.len() - 1] {
            set[at] = 1;
            assert_eq!(all(&set), [MORE, "end"]);
            set[at] = 0;
        }
        let second = [trailer(0), plain(b"second", b"")].concat();
        assert_eq!(all(&second), [MORE, "end"]);
    }

    #[test]
    fn a_trailer_can_have_a_large_header() {
        let end = large(&Header { mode: 0, ..FILE }, "TRAILER!!!", "more", b"\0\0");
        assert_eq!(all(&end), ["end"]);
    }

    #[test]
    fn a_trailer_with_an_impossible_size_still_ends_the_set() {
        let mut end = large(&Header { mode: 0, ..FILE }, "TRAILER!!!", "", b"");
        end[99..115].copy_from_slice(b"FFFFFFFFFFFFFFFF");
        assert_eq!(all(&end), [SHORTER, "end"]);
    }

    #[test]
    fn a_header_of_another_kind_is_damage() {
        // autorewritten
        let newc = "a cpio header of the \"newc\" kind";
        let binary = "a cpio header of the old binary kind";
        for (start, what) in [
            (&b"070701"[..], newc),
            (b"070702", newc),
            (b"\xc7\x71\0\0\0\0", binary),
            (b"\x71\xc7\0\0\0\0", binary),
            (b"070708", "not an afio header"),
            (b"\x1f\x8b\x08\0\0\0", "not an afio header"),
        ] {
            let set = [&plain(b"a", b"")[..], start].concat();
            assert_eq!(all(&set), ["file a ''", &format!("damage at 78: {what}")]);
        }
    }

    #[test]
    fn a_damaged_header_says_what_is_wrong_and_where() {
        let mut set = [plain(b"a", b""), plain(b"b", b"")].concat();
        set[78 + 20] = b'x';
        let what = "damage at 78: a header with something else in a number's place";
        assert_eq!(all(&set), ["file a ''", what]);
    }

    #[test]
    fn a_names_length_is_checked() {
        // autorewritten
        for (len, what) in [
            ("0000", "a header with a name of 0 bytes"),
            ("0003", "a header whose name has no end"),
            ("0006", "a header whose name has no end"),
            ("1000", "the set ends within a header"),
            ("1001", "a header with a name of 4097 bytes"),
            ("FFFF", "a header with a name of 65535 bytes"),
        ] {
            let mut set = large(&FILE, "name", "", b"data");
            set[86..90].copy_from_slice(len.as_bytes());
            assert_eq!(all(&set), [format!("damage at 0: {what}")]);
        }
    }

    #[test]
    fn the_longest_name_has_4095_bytes() {
        assert_eq!(NAME_MAX, 4096);
        let name = "abc/".repeat(1023) + "abc";
        assert_eq!(told(&[small(&FILE, &name, b"")]), ["file abc/...4095 ''"]);
    }

    #[test]
    fn a_size_past_the_sets_end_costs_the_file_and_the_rest() {
        // autorewritten
        // 121 bytes come before the data.
        for size in [5, 1 << 44, u64::MAX - 121] {
            let want = [
                format!("file name 'data', but the set ends after 4 of its {size} bytes"),
                format!("damage at 125: {NO_TRAILER}"),
            ];
            assert_eq!(all(&of_size(&FILE, size)), want);
        }
        for size in [u64::MAX - 120, u64::MAX] {
            let want = ["damage at 0: a header with an impossible size"];
            assert_eq!(all(&of_size(&FILE, size)), want);
        }
    }

    #[test]
    fn the_readers_place_is_after_the_last_members_data_but_within_the_set() {
        // autorewritten
        let set = [plain(b"a", b"one"), plain(b"b", b""), trailer(5)].concat();
        let places = |set: &[u8]| {
            let mut r = reader(set.to_vec(), None);
            let mut places = vec![r.offset()];
            for _ in 0..3 {
                let _ = r.step();
                places.push(r.offset());
            }
            places
        };
        assert_eq!(places(&set), [0, 81, 159, 251]);
        assert_eq!(places(&set[..80]), [0, 80, 80, 80]);
        assert_eq!(places(&set[..100]), [0, 81, 81, 81]);
    }

    #[test]
    fn after_the_end_there_is_only_damage() {
        let mut r = reader([small(&LINKED, "a", b""), trailer(0)].concat(), None);
        assert_eq!(next(&mut r).0, ["file#0 a ''"]);
        assert_eq!(next(&mut r).0, ["split a of 2", "end"]);
        for _ in 0..2 {
            let want = format!("damage at 165: {NO_TRAILER}");
            assert_eq!(next(&mut r).0, [want]);
        }
    }

    #[test]
    fn after_damage_the_same_damage_comes_again() {
        let mut r = reader(b"nothing of afio's".to_vec(), None);
        for _ in 0..2 {
            assert_eq!(next(&mut r).0, ["damage at 0: not an afio header"]);
        }
    }

    // ---- A file's data ----

    fn nothing_left() -> Result<DataEnd, DataError> {
        Err(DataError::Bad("no data left to read".into()))
    }

    #[test]
    fn data_are_given_once_and_only_after_a_member_that_has_some() {
        // autorewritten
        let mode = 0o010_644;
        let fifo = small(&Header { mode, ..FILE }, "p", b"");
        let set = [plain(b"a", b"one"), fifo, plain(b"b", b"two"), trailer(0)];
        let mut r = reader(set.concat(), None);
        let sink = &mut NullSink::default();
        assert_eq!(r.data(sink), nothing_left());
        assert!(r.step().is_ok());
        assert_eq!(r.data(sink).unwrap().bytes, 3);
        assert_eq!(r.data(sink), nothing_left());
        assert!(r.step().is_ok());
        assert_eq!(r.data(sink), nothing_left());
        // The trailer takes away what wasn't asked for.
        assert!(r.step().is_ok() && r.step().is_ok());
        assert_eq!(r.data(sink), nothing_left());
    }

    #[test]
    fn data_nobody_asks_for_are_not_read() {
        let set = [plain(b"a", b"one"), plain(b"b", b"two"), trailer(0)];
        // Within the first one's data.
        let mut r = reader(worn(set.concat(), 79), None);
        assert!(r.step().is_ok());
        assert_eq!(rest(r), ["file b 'two'", "end"]);
    }

    #[test]
    fn a_sink_that_fails_says_how_and_the_next_member_still_comes() {
        // autorewritten
        struct Full(SinkError);
        impl DataSink for Full {
            fn data(&mut self, _: &[u8]) -> Result<(), SinkError> {
                Err(self.0.clone())
            }
            fn hole(&mut self, _: u64) -> Result<(), SinkError> {
                unreachable!("afio has no holes")
            }
        }
        for e in [SinkError::File("f".into()), SinkError::Stop("s".into())] {
            for a in [plain(b"a", b"1"), small(&FILE, "a.z", &pack(b"1"))] {
                let set = [a, plain(b"b", b"2"), trailer(0)].concat();
                let mut r = reader(set, Some(Codec::Gzip));
                assert!(r.step().is_ok());
                let mut full = Full(e.clone());
                assert_eq!(r.data(&mut full), Err(DataError::Sink(e.clone())));
                assert_eq!(r.data(&mut full), nothing_left());
                assert_eq!(rest(r), ["file b '2'", "end"]);
            }
        }
    }

    #[test]
    fn stored_data_have_no_checksum_and_an_empty_file_needs_none() {
        // autorewritten
        for (data, unsummed) in [(&b"some"[..], true), (b"", false)] {
            let mut r = reader(plain(b"f", data), None);
            assert!(r.step().is_ok());
            let end = DataEnd {
                bytes: data.len() as u64,
                zero_tail: false,
                unsummed,
            };
            assert_eq!(r.data(&mut NullSink::default()), Ok(end));
        }
    }

    #[test]
    fn a_damaged_compressed_file_costs_only_itself() {
        // autorewritten
        let good = pack(b"plain");
        let mut wrong = good.clone();
        wrong[good.len() - 6] ^= 1;
        assert_eq!(
            told_gz(&[
                small(&FILE, "crc.z", &wrong),
                small(&FILE, "cut.z", &good[..18]),
                small(&FILE, "not.z", b"?"),
                small(&FILE, "good.z", &good),
            ]),
            [
                "file crc 'plain', but damaged gzip data (its CRC is wrong)",
                "file cut 'pla', but the compressed data end too soon",
                "file not '', but it should be compressed, and doesn't start like that",
                "file good 'plain', summed",
            ]
        );
    }

    // ---- A member ----

    const DOTS: &str = "BadName: a name with a \"..\" component";

    #[test]
    fn an_entry_has_all_that_its_header_says() {
        // autorewritten
        let h = Header {
            mode: 0o106_751,
            uid: 100_000,
            gid: u32::MAX,
            nlink: 3,
            mtime: -5,
            ..FILE
        };
        let want = Entry {
            path: RelPath::clean(b"dir/f").unwrap(),
            kind: Kind::File,
            file: Some(0),
            has_data: false,
            uid: 100_000,
            gid: u32::MAX,
            mode: 0o6751,
            mtime: Time { sec: -5, nsec: 0 },
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: Some(4),
        };
        assert_eq!(first(large(&h, "/dir//f", "", b"data"), None), want);
    }

    #[test]
    fn what_follows_a_large_headers_name_is_not_data() {
        let two = [
            large(&FILE, "a", "more", b"one"),
            large(&FILE, "b", "", b""),
        ];
        assert_eq!(told(&two), ["file a 'one'", "file b ''"]);
    }

    #[test]
    fn only_a_file_that_is_not_compressed_has_a_size() {
        let size = |h, name, data: &[u8]| first(small(h, name, data), Some(Codec::Gzip)).size;
        assert_eq!(size(&FILE, "f", b"data"), Some(4));
        assert_eq!(size(&FILE, "f", b""), Some(0));
        assert_eq!(size(&FILE, "f.z", &pack(b"data")), None);
        assert_eq!(size(&SYMLINK, "l", b"to"), None);
    }

    #[test]
    fn a_member_is_of_the_kind_its_mode_says() {
        // autorewritten
        for (mode, data, want) in [
            (0o100_000, "data", "file x 'data'"),
            (0o040_000, "", "dir x"),
            (0o120_000, "to", "symlink x -> to"),
            (0o010_000, "", "fifo x"),
            (0o140_000, "", "socket x"),
            // FILE's device and inode number make the number.
            (0o020_000, "", "char x 256:2"),
            (0o060_000, "", "block x 256:2"),
        ] {
            let member = small(&Header { mode, ..FILE }, "x", data.as_bytes());
            assert_eq!(told(&[member]), [want]);
        }
    }

    #[test]
    fn a_member_of_an_unknown_type_is_passed_over() {
        // autorewritten
        for (mode, kind) in [
            (0o000_777, "0"),
            (0o030_777, "30000"),
            (0o110_777, "110000"),
            (0o150_777, "150000"),
            (0o170_777, "170000"),
        ] {
            let member = small(&Header { mode, ..FILE }, "x", b"data");
            let why = format!("skipped x: Unsupported: a member of an unknown type ({kind})");
            assert_eq!(told(&[member, plain(b"f", b"")]), [&why, "file f ''"]);
        }
    }

    #[test]
    fn a_device_has_its_number_from_its_own_field_or_else_from_dev_and_ino() {
        // autorewritten
        for (dev, ino, rdev, want) in [
            // /dev/vda1.
            (5, 7, 0xfe01, "254:1"),
            // /dev/nvme0n1p1: too much for a small header's field.
            (1, 0x0301, 0, "259:1"),
            // More than afio puts there.
            (1, 0xffff_0301, 0, "259:1"),
            (5, 7, 0x1002, "16:2"),
            // A minor number over 255 is in two pieces.
            (5, 7, 0x0010_0801, "8:257"),
            (5, 7, u32::MAX, "4095:1048575"),
            // overlayfs's whiteout.
            (0, 0, 0, "0:0"),
        ] {
            let mode = 0o020_600;
            let h = Header {
                dev,
                ino,
                mode,
                rdev,
                ..FILE
            };
            assert_eq!(told(&[large(&h, "d", "", b"")]), [format!("char d {want}")]);
        }
    }

    #[test]
    fn a_symbolic_link_without_a_sound_target_is_not_made() {
        // autorewritten
        let to = |target: &[u8]| told(&[small(&SYMLINK, "name", target)]).remove(0);
        let bad = |why| format!("skipped name: DataDamaged: a symbolic link{why}");
        assert_eq!(to(b""), bad(" without its target"));
        assert_eq!(to(b"a\0b"), bad("'s target with a NUL byte"));
        assert_eq!(to(&[b'x'; 4095]), "symlink name -> xxxx...4095");
        let long = bad("'s target longer than Linux allows");
        assert_eq!(to(&[b'x'; 4096]), long);
        // However long, it isn't read, nor room made for it.
        assert_eq!(all(&of_size(&SYMLINK, 1 << 60))[0], long);
        let cut = all(&of_size(&SYMLINK, 5));
        assert_eq!(cut[0], bad("'s target can't be read"));
    }

    #[test]
    fn a_target_afio_may_have_cut_is_told_before_each_name_of_the_link() {
        // autorewritten
        assert_eq!(LINK_SUSPECT, 1023);
        let doubt = "DataDamaged: its target is 1023 bytes long, and afio cuts a longer one there \
                     without a word: it may not be whole";
        let link = |name, len| {
            let h = Header {
                nlink: 2,
                ..SYMLINK
            };
            small(&h, name, &vec![b'x'; len])
        };
        assert_eq!(
            told(&[link("a", 1023), link("b", 0)]),
            [
                &format!("skipped a: {doubt}"),
                "symlink#0 a -> xxxx...1023",
                &format!("skipped b: {doubt}"),
                "link#0 b -> a",
            ]
        );
        for len in [1022, 1024] {
            let a = format!("symlink#0 a -> xxxx...{len}");
            assert_eq!(told(&[link("a", len), link("b", 0)]), [&a, "link#0 b -> a"]);
        }
        // Only a target can be cut.
        let file = small(&FILE, "f", &[b'x'; 1023]);
        assert_eq!(told(&[file]), ["file f 'xxxx...1023'"]);
    }

    #[test]
    fn a_compressed_file_loses_one_z() {
        let packed = pack(b"plain");
        assert_eq!(
            told_gz(&[small(&FILE, "a.z", &packed), small(&FILE, "b.z.z", &packed)]),
            ["file a 'plain', summed", "file b.z 'plain', summed"]
        );
    }

    #[test]
    fn a_z_is_the_files_own_unless_afio_compressed_it() {
        // autorewritten
        // Its flag says that it is stored.
        assert_eq!(told_gz(&[plain(b"f.z", b"data")]), ["file f.z 'data'"]);
        // Nothing is compressed in a set without a compressor.
        assert_eq!(told(&[small(&FILE, "f.z", b"data")]), ["file f.z 'data'"]);
        // Nor is what has no data, or isn't a regular file.
        assert_eq!(told_gz(&[small(&FILE, "f.z", b"")]), ["file f.z ''"]);
        assert_eq!(
            told_gz(&[small(&SYMLINK, "l.z", b"to")]),
            ["symlink l.z -> to"]
        );
        for name in ["f.Z", "fz", "f.zz"] {
            let want = format!("file {name} 'data'");
            assert_eq!(told_gz(&[small(&FILE, name, b"data")]), [want]);
        }
    }

    #[test]
    fn a_compressed_file_needs_a_name_before_its_z() {
        let packed = pack(b"plain");
        let why = "BadName: a compressed file without a name";
        assert_eq!(
            told_gz(&[small(&FILE, ".z", &packed), small(&FILE, "dir/.z", &packed)]),
            [format!("skipped : {why}"), format!("skipped dir/: {why}")]
        );
    }

    #[test]
    fn a_name_that_leaves_the_tree_is_not_made() {
        let packed = small(&FILE, "../b.z", &pack(b"plain"));
        assert_eq!(
            told_gz(&[plain(b"../a", b"data"), packed]),
            [
                format!("skipped ../a: {DOTS}"),
                format!("skipped ../b: {DOTS}")
            ]
        );
    }

    #[test]
    fn a_control_file_is_not_used() {
        // autorewritten
        let member = |mode, rdev| {
            let h = Header { mode, rdev, ..FILE };
            told_gz(&[small(&h, "x.z", b"rm -rf")])
        };
        let why = "skipped x.z: Unsupported: a control file of afio's, which Mondo doesn't make; \
                   it isn't used";
        assert_eq!(member(0o100_644, 2), [why]);
        assert_eq!(member(0o100_644, 3), [why]);
        // Of a device the same bits are its number.
        assert_eq!(member(0o020_644, 2), ["char x.z 0:2"]);
    }

    // ---- Hard links ----

    const NOT_MADE: &str = "LinkTarget: a hard link to a member that can't be made";
    const OTHER_OWNER: &str =
        "LinkTarget: a hard link, and the file it seems to be one to has another owner";
    const SEVERAL: &str = "LinkTarget: a hard link, and the set has several files with its inode \
                           number, owner, mode and time: it can't be told which it is one to";

    #[test]
    fn a_later_name_is_a_link_to_the_first_and_has_its_data() {
        // autorewritten
        let h = Header { nlink: 3, ..FILE };
        assert_eq!(
            told_gz(&[
                small(&h, "a.z", &pack(b"plain")),
                plain(b"between", b"1"),
                small(&h, "b", b""),
                small(&h, "c", b""),
            ]),
            [
                "file#0 a 'plain', summed",
                "file between '1'",
                "link#0 b -> a 'plain', summed",
                "link#0 c -> a 'plain', summed",
            ]
        );
    }

    #[test]
    fn a_link_to_a_symbolic_link_has_no_data() {
        // autorewritten
        let h = Header {
            nlink: 2,
            ..SYMLINK
        };
        let set = [small(&h, "a", b"to"), small(&h, "b", b"")].concat();
        let mut r = reader(set, None);
        assert!(r.step().is_ok());
        assert!(matches!(r.step(), Ok(Step::Entry(e)) if !e.has_data));
        assert_eq!(r.data(&mut NullSink::default()), nothing_left());
    }

    #[test]
    fn an_empty_file_can_have_links_too() {
        assert_eq!(
            told(&[small(&LINKED, "a", b""), small(&LINKED, "b", b"")]),
            ["file#0 a ''", "link#0 b -> a ''"]
        );
    }

    /// What `b`, empty and with header H, is after `a`, which is LINKED and
    /// has data.
    fn after_a(h: &Header) -> String {
        told(&[small(&LINKED, "a", b"one"), large(h, "b", "", b"")]).remove(1)
    }

    #[test]
    fn a_link_agrees_with_its_file_in_inode_device_time_and_mode() {
        // autorewritten
        let link = "link#0 b -> a 'one'";
        assert_eq!(after_a(&LINKED), link);
        assert_eq!(after_a(&Header { nlink: 3, ..LINKED }), link);
        assert_eq!(after_a(&Header { rdev: 1, ..LINKED }), link);
        for other in [
            Header { ino: 3, ..LINKED },
            Header {
                ino: 1 << 32 | 2,
                ..LINKED
            },
            Header { dev: 0, ..LINKED },
            Header {
                dev: 0x8001,
                ..LINKED
            },
            Header { mtime: 6, ..LINKED },
            Header {
                mode: 0o100_600,
                ..LINKED
            },
        ] {
            assert_eq!(after_a(&other), "file#1 b ''");
        }
    }

    /// A 070707 header has only 16 bits of the device.
    #[test]
    fn a_files_names_can_have_headers_of_different_kinds() {
        let dev = 0x1_0001;
        assert_eq!(after_a(&Header { dev, ..LINKED }), "link#0 b -> a 'one'");
    }

    #[test]
    fn a_member_with_one_name_or_a_directory_is_no_link() {
        assert_eq!(after_a(&FILE), "file b ''");
        let dir = Header {
            mode: 0o040_755,
            ..LINKED
        };
        let two = [small(&dir, "a", b""), small(&dir, "b", b"")];
        assert_eq!(told(&two), ["dir a", "dir b"]);
    }

    #[test]
    fn a_member_with_data_is_no_link() {
        // autorewritten
        assert_eq!(
            told(&[small(&LINKED, "a", b"one"), small(&LINKED, "b", b"2")]),
            [
                "file#0 a 'one'",
                "file#1 b '2'",
                "split a of 2",
                "split b of 2"
            ]
        );
    }

    /// A file in a snapshot of btrfs has the inode number of the file it is a
    /// snapshot of, its owner, link count and times, and another device.
    #[test]
    fn a_snapshots_files_are_no_links_to_those_it_is_of() {
        // autorewritten
        let h = |dev| Header { dev, ..LINKED };
        assert_eq!(
            told(&[
                small(&h(0x2d), "a", b"data"),
                small(&h(0x2d), "b", b""),
                small(&h(0x31), "snap/a", b"data"),
                small(&h(0x31), "snap/b", b""),
            ]),
            [
                "file#0 a 'data'",
                "link#0 b -> a 'data'",
                "file#1 snap/a 'data'",
                "link#1 snap/b -> snap/a 'data'",
            ]
        );
    }

    /// An afio before 2.4.8 cut inode numbers to 16 bits, and two files can
    /// have the same one then.
    #[test]
    fn of_two_files_with_the_same_marks_a_link_is_to_its_owners() {
        // autorewritten
        let h = |uid, gid| Header { uid, gid, ..LINKED };
        assert_eq!(
            told(&[
                small(&h(1, 0), "a", b"1"),
                small(&h(0, 1), "b", b"2"),
                small(&h(0, 1), "b2", b""),
                small(&h(1, 0), "a2", b""),
                small(&h(1, 1), "c", b""),
            ]),
            [
                "file#0 a '1'",
                "file#1 b '2'",
                "link#1 b2 -> b '2'",
                "link#0 a2 -> a '1'",
                &format!("skipped c: {OTHER_OWNER}"),
            ]
        );
    }

    #[test]
    fn a_link_that_could_be_to_two_files_is_not_made() {
        // autorewritten
        assert_eq!(
            told(&[
                small(&LINKED, "a", b"one"),
                small(&LINKED, "a2", b""),
                small(&LINKED, "b", b"two"),
                small(&LINKED, "c", b""),
            ]),
            [
                "file#0 a 'one'",
                "link#0 a2 -> a 'one'",
                "file#1 b 'two'",
                &format!("skipped c: {SEVERAL}"),
                "split b of 2",
            ]
        );
    }

    #[test]
    fn nothing_can_be_missing_from_another_owners_empty_member() {
        // autorewritten
        let h = |uid| Header { uid, ..LINKED };
        assert_eq!(
            told(&[
                small(&h(0), "a", b""),
                small(&h(9), "b", b""),
                small(&h(9), "b2", b""),
            ]),
            [
                "file#0 a ''",
                "file#1 b ''",
                "link#1 b2 -> b ''",
                "split a of 2"
            ]
        );
    }

    #[test]
    fn a_link_to_what_cannot_be_made_is_not_made() {
        // autorewritten
        let no_target = "DataDamaged: a symbolic link without its target";
        let unknown = "Unsupported: a member of an unknown type (150000)";
        for (mode, name, data, why) in [
            (0o100_644, "..", "data", DOTS),
            (0o100_644, "..", "", DOTS),
            (0o120_777, "a", "", no_target),
            (0o150_000, "a", "data", unknown),
        ] {
            let h = Header { mode, ..LINKED };
            assert_eq!(
                told(&[small(&h, name, data.as_bytes()), small(&h, "b", b"")]),
                [
                    format!("skipped {name}: {why}"),
                    format!("skipped b: {NOT_MADE}")
                ]
            );
        }
    }

    #[test]
    fn a_later_name_that_cannot_be_made_costs_only_itself() {
        // autorewritten
        let h = Header { nlink: 3, ..FILE };
        assert_eq!(
            told(&[
                small(&h, "a", b"one"),
                small(&h, "..", b""),
                small(&h, "c", b""),
            ]),
            [
                "file#0 a 'one'",
                &format!("skipped ..: {DOTS}"),
                "link#0 c -> a 'one'",
                "split a c of 3",
            ]
        );
    }

    #[test]
    fn what_has_one_name_and_cannot_be_made_costs_only_itself() {
        assert_eq!(
            told(&[small(&FILE, "..", b"one"), small(&LINKED, "b", b"")])[1..],
            ["file#0 b ''", "split b of 2"]
        );
    }

    #[test]
    fn a_file_with_more_names_than_the_set_holds_is_split() {
        // autorewritten
        let member = |ino, name| {
            let h = Header {
                ino,
                nlink: 3,
                ..FILE
            };
            small(&h, name, b"")
        };
        let [a, b, c] = ["a", "b", "c"].map(|name| member(7, name));
        let split = |members: &[Vec<u8>]| told(members).split_off(members.len());
        assert_eq!(split(&[a.clone(), b.clone()]), ["split a b of 3"]);
        assert!(split(&[a.clone(), b.clone(), c]).is_empty());
        // A name that the set has twice is one name.
        assert_eq!(split(&[a.clone(), b, a.clone()]), ["split a b of 3"]);
        // They come in the set's order.
        let more = [member(9, "x"), a, member(8, "y")];
        assert_eq!(
            split(&more),
            ["split x of 3", "split a of 3", "split y of 3"]
        );
    }

    #[test]
    fn a_link_count_of_65536_is_0_in_a_small_header() {
        // autorewritten
        let h = Header { nlink: 0, ..FILE };
        assert_eq!(
            told(&[small(&h, "a", b"one"), small(&h, "b", b"")]),
            [
                "file#0 a 'one'",
                "link#0 b -> a 'one'",
                "split a b of 65536"
            ]
        );
    }

    // ---- Headers ----

    const SMALL: &str = concat!(
        "070707",
        "000001",      // device
        "000002",      // inode number
        "100644",      // mode
        "000003",      // user
        "000004",      // group
        "000005",      // links
        "000006",      // its number, if it is a device
        "00000000007", // time
        "000010",      // the name's length
        "00000000011", // the data's length
    );
    /// 070717: the same fields, with more room for the inode number.
    const INODE: &str = concat!(
        "070717",
        "000001",
        "77777777777",
        "100644",
        "000003",
        "000004",
        "000005",
        "000006",
        "00000000007",
        "000010",
        "00000000011",
    );
    const LARGE: &str = concat!(
        "070727",
        "0000000A",
        "000000000000000B",
        "m100644",
        "0000000C",
        "0000000D",
        "0000000E",
        "0000000F",
        "0000000000000010",
        "n0011",
        "0012", // flags
        "0013",
        "s0000000000000014:",
    );
    /// Where LARGE has its fixed letters.
    const LETTERS: [usize; 4] = [30, 85, 98, 115];

    fn with(header: &str, at: usize, part: &str) -> Vec<u8> {
        let mut bytes = header.as_bytes().to_vec();
        bytes[at..at + part.len()].copy_from_slice(part.as_bytes());
        bytes
    }

    #[test]
    fn a_header_has_the_length_of_its_kind() {
        for h in [SMALL, INODE, LARGE] {
            assert_eq!(header_len(&h.as_bytes()[..6]), Ok(h.len() as u64));
        }
        assert_eq!(header_len(b"07070"), Err("not an afio header".into()));
    }

    #[test]
    fn a_small_header_has_its_fields_in_octal() {
        // autorewritten
        let want = |len, ino| Header {
            len,
            dev: 1,
            ino,
            mode: 0o100_644,
            uid: 3,
            gid: 4,
            nlink: 5,
            rdev: 6,
            mtime: 7,
            name: 8,
            extra: 0,
            size: 9,
        };
        assert_eq!(header(SMALL.as_bytes()), Ok(want(76, 2)));
        assert_eq!(header(INODE.as_bytes()), Ok(want(81, 0o77_777_777_777)));
    }

    #[test]
    fn a_large_header_has_its_fields_in_hex_but_for_the_mode() {
        // autorewritten
        let want = Header {
            len: 116,
            dev: 10,
            ino: 11,
            mode: 0o100_644,
            uid: 12,
            gid: 13,
            nlink: 14,
            rdev: 15,
            mtime: 16,
            name: 17,
            extra: 19,
            size: 20,
        };
        assert_eq!(header(LARGE.as_bytes()), Ok(want));
    }

    #[test]
    fn a_header_can_have_the_largest_numbers() {
        // autorewritten
        let numbers = "777777777777177777777777777777777777777777";
        let h = header(&with(SMALL, 6, numbers)).unwrap();
        let six = 0o777_777;
        assert_eq!((h.dev, h.ino, h.mode), (six, u64::from(six), 0xffff));
        assert_eq!([h.uid, h.gid, h.nlink, h.rdev], [six; 4]);
        let h = header(&with(LARGE, 6, "ffffffffFFFFFFFFFFFFFFFFm177777")).unwrap();
        assert_eq!((h.dev, h.ino, h.mode), (u32::MAX, u64::MAX, 0xffff));
        let h = header(&with(LARGE, 99, "FFFFFFFFFFFFFFFF")).unwrap();
        assert_eq!(h.size, u64::MAX);
    }

    #[test]
    fn a_header_takes_nothing_but_digits_and_its_letters() {
        // autorewritten
        let number = "a header with something else in a number's place";
        let letter = "a header without one of its fixed letters";
        for other in [" ", "+", "-", "x", "/", ":", "\0"] {
            for h in [SMALL, INODE] {
                for at in 6..h.len() {
                    assert_eq!(header(&with(h, at, other)), Err(number.into()), "{at}");
                }
            }
            for at in 6..115 {
                let why = if LETTERS.contains(&at) {
                    letter
                } else {
                    number
                };
                assert_eq!(header(&with(LARGE, at, other)), Err(why.into()), "{at}");
            }
        }
        assert_eq!(header(&with(LARGE, 115, "0")), Err(letter.into()));
        // Digits of another kind.
        assert_eq!(header(&with(SMALL, 75, "8")), Err(number.into()));
        assert_eq!(header(&with(LARGE, 36, "8")), Err(number.into()));
        assert_eq!(header(&with(LARGE, 13, "G")), Err(number.into()));
    }

    #[test]
    fn a_header_cut_anywhere_is_damage() {
        // autorewritten
        for h in [SMALL, INODE, LARGE] {
            for n in 0..h.len() {
                let why = if h == LARGE && LETTERS.contains(&n) {
                    "a header without one of its fixed letters"
                } else {
                    "a header that ends too soon"
                };
                assert_eq!(header(&h.as_bytes()[..n]), Err(why.into()), "{n}");
            }
        }
    }

    #[test]
    fn a_mode_has_16_bits() {
        let why = "a header with an impossible mode";
        assert_eq!(header(&with(SMALL, 18, "200000")), Err(why.into()));
        assert_eq!(header(&with(LARGE, 31, "200000")), Err(why.into()));
        // What is wrong with the rest of the header comes first.
        let both = with(LARGE, 31, "200000");
        let why = header(&[&both[..115], b"x"].concat()).unwrap_err();
        assert_eq!(why, "a header without one of its fixed letters");
    }

    #[test]
    fn only_a_small_header_has_too_little_room_for_the_link_count() {
        let count = |h: Vec<u8>| header(&h).unwrap().nlink;
        assert_eq!(count(with(SMALL, 36, "000000")), 65536);
        assert_eq!(count(with(SMALL, 36, "000001")), 1);
        assert_eq!(count(with(LARGE, 53, "00000000")), 0);
    }

    #[test]
    fn a_time_before_1970_is_negative() {
        // autorewritten
        let small = |t: i64| {
            header(&with(SMALL, 48, &format!("{t:011o}")))
                .unwrap()
                .mtime
        };
        assert_eq!(small(0x7fff_ffff), 0x7fff_ffff);
        assert_eq!(small(0x8000_0000), -0x8000_0000);
        assert_eq!(small(0xffff_ffff), -1);
        // More than the 32 bits that an old afio wrote.
        assert_eq!(small(0x1_0000_0000), 0x1_0000_0000);
        let large = |t: &str| header(&with(LARGE, 69, t)).unwrap().mtime;
        assert_eq!(large("7FFFFFFFFFFFFFFF"), i64::MAX);
        assert_eq!(large("8000000000000000"), i64::MIN);
        assert_eq!(large("FFFFFFFFFFFFFFFF"), -1);
    }

    // ---- Unpacking ----

    /// What is in PACKED, which a name says is compressed with `BY_NAME`, and
    /// how it ended.
    fn unpacked(
        packed: &[u8],
        by_name: Codec,
        tools: &Tools,
    ) -> (Vec<u8>, Result<DataEnd, String>) {
        // autorewritten
        let mut keep = Keep::default();
        let from = Range::whole(Arc::new(packed.to_vec()));
        let end = unpack(from, by_name, tools, &mut keep).map_err(|e| match e {
            DataError::Bad(why) => why,
            DataError::Sink(e) => panic!("{e:?}"),
        });
        (keep.0, end)
    }

    #[test]
    fn data_are_unpacked_and_what_is_wrong_with_them_is_said() {
        // autorewritten
        let good = pack(b"plain");
        let gz = |packed: &[u8]| unpacked(packed, Codec::Gzip, &Tools::default());
        let end = |zero_tail| {
            Ok(DataEnd {
                bytes: 5,
                zero_tail,
                unsummed: false,
            })
        };
        assert_eq!(gz(&good), (b"plain".to_vec(), end(false)));
        assert_eq!(
            gz(&[&good[..], &[0]].concat()),
            (b"plain".to_vec(), end(true))
        );
        let (data, end) = gz(&[&good[..], b"x"].concat());
        let why = "damaged gzip data (other data follow it)";
        assert_eq!((&data[..], end), (&b"plain"[..], Err(why.into())));
        let (data, end) = gz(&good[..18]);
        let why = "the compressed data end too soon";
        assert_eq!((&data[..], end), (&b"pla"[..], Err(why.into())));
    }

    #[test]
    fn the_first_bytes_say_what_it_is_compressed_with_not_the_name() {
        // autorewritten
        let none = Tools::default();
        for by_name in [Codec::Bzip2, Codec::Lzma] {
            assert_eq!(unpacked(&pack(b"plain"), by_name, &none).0, b"plain");
        }
        for (magic, program) in [
            (&b"BZh"[..], "bzip2"),
            (b"\x89LZO\0\r\n\x1a\n", "lzop"),
            (b"\xfd7zXZ\0", "xz"),
        ] {
            let why = format!("{program} isn't installed");
            assert_eq!(unpacked(magic, Codec::Gzip, &none), (vec![], Err(why)));
        }
    }

    #[test]
    fn only_lzma_has_no_first_bytes_of_its_own() {
        let none = Tools::default();
        let end = |by_name| unpacked(b"what is this", by_name, &none).1;
        let why = "it should be compressed, and doesn't start like that";
        for by_name in [Codec::Gzip, Codec::Bzip2, Codec::Lzop, Codec::Xz] {
            assert_eq!(end(by_name), Err(why.into()));
        }
        assert_eq!(end(Codec::Lzma), Err("xz isn't installed".into()));
    }

    #[test]
    fn data_that_cannot_be_read_are_not_unpacked() {
        // autorewritten
        let end = |bad| {
            let from = Range::whole(Arc::new(worn(pack(b"plain"), bad)));
            unpack(
                from,
                Codec::Gzip,
                &Tools::default(),
                &mut NullSink::default(),
            )
        };
        assert_eq!(end(0), Err(DataError::Bad("a bad place".into())));
        assert_eq!(
            end(12),
            Err(DataError::Bad("can't be read: a bad place".into()))
        );
        assert_eq!(end(u64::MAX).unwrap().bytes, 5);
    }
}
