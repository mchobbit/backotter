//! star's archives (`H=exustar`): POSIX tar with pax records, star's own
//! sparse map, xattr and ACL records, the whole archive through bzip2 or
//! not compressed.  docs/design/mondo-unpack.md, "star sets".  The records
//! archive on the first medium (`images/all.tar.gz`, GNU tar's) is read by
//! the same code.

use crate::codec::{self, Codec, STREAM_MAX, Tail, Tools, Unpack};
use crate::entry::{AclEntry, Entry, Kind, PATH_MAX, RelPath, Time, Xattr, show};
use crate::gzip::Gunzip;
use crate::lists::acl_entry;
use crate::report::Code;
use crate::set::{
    DataEnd, DataError, DataSink, Marks, NamesByPath, SetDamage, SetEnd, SetReader, Step,
};
use crate::source::{Range, Source};
use std::collections::{BTreeSet, VecDeque};
use std::io::{self, BufReader, ErrorKind, Read};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The most one file's pax records may take: Linux allows 64 KiB a value.
pub const PAX_MAX: u64 = 16 << 20;
/// The most entries of a sparse file's map (it comes whole before the data,
/// so it is held): 16 bytes each.  A file with more is reported, not made.
pub const MAP_MAX: usize = 4 << 20;

const BLOCK: usize = 512;
/// The most unknown keywords, and doubtful links, named in the notes.
const NOTED_MAX: usize = 100;

/// A plain tar, or one coming out of a decompressor.
pub enum Input {
    Plain(Box<dyn Read>),
    Packed(Box<dyn Unpack>),
}

pub struct Reader {
    input: Input,
    /// Why the input gave no more; it's never asked again.
    broken: Option<String>,
    /// The compressed file, for a look at what follows the archive in it.
    packed: Option<Range>,
    /// In the tar itself, not in a compressed file that holds it.
    pos: u64,
    /// How much of the set file has been read, where `open` counts it.
    read: Option<Arc<AtomicU64>>,
    /// Of the last member, still ahead in the input.
    left: u64,
    /// The data of the entry `step` gave last, until they're asked for.
    data: Option<Body>,
    /// Records before the next member's own header.
    pax: Pax,
    /// What `step` has to say before it reads on.
    ready: VecDeque<Step>,
    names: Names,
    /// The files so far, for the hard links to them.
    files: NamesByPath,
    /// Keywords of records that nothing here knows.
    unknown: BTreeSet<String>,
}

/// The reader for a star set, whose bytes are SRC: compressed or not is
/// told by them alone, since the set's name says what the user chose, and
/// star always used bzip2.
///
/// # Errors
///
/// It can't be read, or the program for it can't be started.
pub fn open(src: Arc<dyn Source>, tools: &Tools) -> Result<Reader, SetDamage> {
    // autorewritten
    let damage = |e: io::Error| SetDamage {
        offset: 0,
        text: e.to_string(),
    };
    let read = Arc::new(AtomicU64::new(0));
    let range = Range::whole(Arc::new(Counted {
        src,
        read: read.clone(),
    }));
    // As long as the longest magic number, lzop's.
    let mut head = [0; 9];
    let n = range.peek(0, &mut head).map_err(damage)?;
    let (input, packed) = if let Some(codec) = Codec::from_magic(&head[..n]) {
        let unpacked = codec::open_set(codec, range.clone(), tools).map_err(damage)?;
        (Input::Packed(unpacked), Some(range))
    } else {
        let plain = BufReader::with_capacity(64 << 10, range);
        (Input::Plain(Box::new(plain)), None)
    };
    Ok(Reader {
        packed,
        read: Some(read),
        ..Reader::new(input)
    })
}

/// Remembers how far it has been read, whoever reads it.
struct Counted {
    src: Arc<dyn Source>,
    read: Arc<AtomicU64>,
}

impl Source for Counted {
    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        let n = self.src.read_at(buf, pos)?;
        // The look for zeros at the end comes first and isn't progress; it
        // goes backwards, so the last read says where it is.
        self.read
            .store(pos.saturating_add(n as u64), Ordering::Relaxed);
        Ok(n)
    }
    fn size(&self) -> u64 {
        self.src.size()
    }
}

impl Reader {
    pub fn new(input: Input) -> Self {
        // autorewritten
        Self {
            input,
            broken: None,
            packed: None,
            pos: 0,
            read: None,
            left: 0,
            data: None,
            pax: Pax::default(),
            ready: VecDeque::new(),
            names: Names::default(),
            files: NamesByPath::default(),
            unknown: BTreeSet::new(),
        }
    }

    /// Where to look up a name the archive doesn't have whole.  NAMES is
    /// called once, and only if there is such a name.
    #[must_use]
    pub fn with_names(mut self, names: Box<FileList>) -> Self {
        self.names.ask = Some(names);
        self
    }
}

impl SetReader for Reader {
    fn step(&mut self) -> Result<Step, SetDamage> {
        // autorewritten
        loop {
            if let Some(step) = self.ready.pop_front() {
                return Ok(step);
            }
            self.skip()?;
            let offset = self.pos;
            let Some(block) = self.block()? else {
                return Err(self.too_soon("the archive ends without its end block"));
            };
            if block.iter().all(|&b| b == 0) {
                return self.end();
            }
            let damage = |text| SetDamage { offset, text };
            let h = header(&block).map_err(|e| damage(e.into()))?;
            match h.kind {
                // Pax records: a member's (`X` is Solaris's letter), or everyone's.
                b'x' | b'X' | b'g' => {
                    let records = self.records(h.size)?;
                    self.pax.bytes += h.size;
                    if self.pax.bytes > PAX_MAX {
                        return Err(self.damage("too many records for one file"));
                    }
                    self.pax_records(&records, h.kind == b'g').map_err(damage)?;
                }
                // GNU tar's long names.
                b'L' => self.pax.long_name = Some(until_nul(&self.records(h.size)?).to_vec()),
                b'K' => self.pax.long_link = Some(until_nul(&self.records(h.size)?).to_vec()),
                // The archive's own label.
                b'V' => self.left = self.room(h.size)?,
                _ => self.member(&h)?,
            }
        }
    }

    fn data(&mut self, out: &mut dyn DataSink) -> Result<DataEnd, DataError> {
        // autorewritten
        let Some(body) = self.data.take() else {
            return Err(DataError::Bad("no data left to read".into()));
        };
        match &body {
            Body::Plain(size) => self.copy(*size, out)?,
            Body::Sparse(map, size) => self.copy_sparse(map, *size, out)?,
        }
        Ok(DataEnd {
            bytes: body.size(),
            zero_tail: false,
            // tar sums its headers only; bzip2 sums all of it.
            unsummed: matches!(self.input, Input::Plain(_)),
        })
    }

    fn offset(&self) -> u64 {
        match &self.read {
            Some(n) => n.load(Ordering::Relaxed),
            None => self.pos,
        }
    }
}

/// Reading the input, and what to say where it ends or fails.
impl Reader {
    /// Fills BUF, as far as there is input.
    fn get(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        // autorewritten
        if let Some(why) = &self.broken {
            return Err(why.clone());
        }
        let from: &mut dyn Read = match &mut self.input {
            Input::Plain(r) => r,
            Input::Packed(r) => r,
        };
        let mut n = 0;
        while n < buf.len() {
            match from.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    // What came just before it is lost, and with it the
                    // place in the archive.
                    self.broken = Some(e.to_string());
                    return Err(e.to_string());
                }
            }
        }
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }

    /// A whole block; `None` at the input's end.
    fn block(&mut self) -> Result<Option<[u8; BLOCK]>, SetDamage> {
        // autorewritten
        let mut block = [0; BLOCK];
        let offset = self.pos;
        let text = match self.get(&mut block) {
            Ok(0) => return Ok(None),
            Ok(BLOCK) => return Ok(Some(block)),
            Ok(_) => self.why("the archive ends within a header"),
            Err(e) => e,
        };
        Err(SetDamage { offset, text })
    }

    /// Reads on in the last member: as much as BUF holds, or all that is left
    /// of it.  TEXT is what to say if the input ends before that.
    fn read_on(&mut self, buf: &mut [u8], text: &str) -> Result<usize, SetDamage> {
        let n = at_most(self.left, buf.len());
        let got = self.get(&mut buf[..n]).map_err(|e| self.damage(e))?;
        if got < n {
            return Err(self.too_soon(text));
        }
        self.left -= n as u64;
        Ok(n)
    }

    /// Passes over what is left of the last member.
    fn skip(&mut self) -> Result<(), SetDamage> {
        if self.left == 0 {
            return Ok(());
        }
        let mut buf = vec![0; 64 << 10];
        while self.left > 0 {
            self.read_on(&mut buf, "the archive ends within a file's data")?;
        }
        Ok(())
    }

    /// The SIZE bytes behind a header that hold records, not a file's data.
    fn records(&mut self, size: u64) -> Result<Vec<u8>, SetDamage> {
        // autorewritten
        self.left = self.room(size)?;
        if size > PAX_MAX {
            return Err(self.damage(format!("{size} bytes of records for one file")));
        }
        // It grows with what is really there, whatever the header says.
        let mut all = Vec::new();
        let mut buf = [0; 4096];
        while self.left > 0 {
            let n = self.read_on(&mut buf, "the archive ends within a file's records")?;
            all.extend_from_slice(&buf[..n]);
        }
        all.truncate(at_most(size, all.len()));
        Ok(all)
    }

    /// What a member of SIZE bytes takes up in the archive.
    fn room(&self, size: u64) -> Result<u64, SetDamage> {
        padded(size).ok_or_else(|| self.damage("a header with an impossible size"))
    }

    /// LEN bytes of the member's data into OUT.
    fn copy(&mut self, mut len: u64, out: &mut dyn DataSink) -> Result<(), DataError> {
        // autorewritten
        if len == 0 {
            return Ok(());
        }
        let mut buf = vec![0; 64 << 10];
        while len > 0 {
            let n = at_most(len, buf.len());
            let got = self.get(&mut buf[..n]).map_err(DataError::Bad)?;
            len -= got as u64;
            self.left -= got as u64;
            // What came before the input's end still counts.
            out.data(&buf[..got])?;
            if got < n {
                let text = self.why("the archive ends within the file's data");
                return Err(DataError::Bad(text));
            }
        }
        Ok(())
    }

    /// A file of SIZE bytes that has data only where MAP says.
    fn copy_sparse(
        &mut self,
        map: &[(u64, u64)],
        size: u64,
        out: &mut dyn DataSink,
    ) -> Result<(), DataError> {
        // autorewritten
        let mut at = 0;
        for &(offset, len) in map {
            if offset > at {
                out.hole(offset - at)?;
            }
            self.copy(len, out)?;
            at = offset + len;
        }
        if size > at {
            out.hole(size - at)?;
        }
        Ok(())
    }

    /// Lets go of the input, for good.  A decompressor says now whether all it
    /// gave was sound, and what came after it.
    fn finish(&mut self) -> Result<Tail, String> {
        let nothing = Input::Plain(Box::new(io::empty()));
        match std::mem::replace(&mut self.input, nothing) {
            Input::Packed(r) => r.finish(),
            Input::Plain(_) => Ok(Tail::default()),
        }
    }

    /// Why the input ended too soon: TEXT, unless a decompressor knows better.
    /// Nothing more is read after this.
    fn why(&mut self, text: &str) -> String {
        let why = match self.finish() {
            Ok(tail) if tail.other => format!("{text}, and {FOLLOW}"),
            Ok(_) => text.into(),
            Err(e) => e,
        };
        self.broken = Some(why.clone());
        why
    }

    /// As `why`, for damage to the archive right here.
    fn too_soon(&mut self, text: &str) -> SetDamage {
        let why = self.why(text);
        self.damage(why)
    }

    /// The archive can't be followed past `pos`.
    fn damage(&self, text: impl Into<String>) -> SetDamage {
        SetDamage {
            offset: self.pos,
            text: text.into(),
        }
    }
}

/// LEN, or MAX if that is less.
fn at_most(len: u64, max: usize) -> usize {
    usize::try_from(len).map_or(max, |len| len.min(max))
}

/// Where a file's data are, in what is left of its member.
enum Body {
    Plain(u64),
    /// Offset and length of each region with data, and the whole length.
    Sparse(Vec<(u64, u64)>, u64),
}

impl Body {
    /// The file's own length.
    fn size(&self) -> u64 {
        match self {
            Self::Plain(size) | Self::Sparse(_, size) => *size,
        }
    }
}

/// What a member is, besides its name and its marks.
struct Content {
    kind: Kind,
    /// The number of the file it is a name of.
    file: u64,
    /// A regular file's.
    body: Option<Body>,
}

/// Why a member gives no entry.
enum Refusal {
    /// It is only this one.
    Member(Code, String),
    /// Nothing after it can be found either.
    Archive(SetDamage),
}

impl From<SetDamage> for Refusal {
    fn from(damage: SetDamage) -> Self {
        Self::Archive(damage)
    }
}

impl Reader {
    /// The member with header H: what to say of it, in order, in `ready`.
    fn member(&mut self, h: &Header) -> Result<(), SetDamage> {
        // autorewritten
        let mut pax = std::mem::take(&mut self.pax);
        let size = match h.kind {
            // star ignores their size field.
            b'2'..=b'6' => 0,
            _ => pax.size.unwrap_or(h.size),
        };
        self.left = self.room(size)?;
        self.data = None;

        let (name, path) = self.path(h, &mut pax);
        let path = match path {
            Ok(path) => path,
            Err(text) => {
                self.refuse(&name, Code::BadName, text);
                return Ok(());
            }
        };
        let marks = Marks {
            mode: h.mode,
            uid: pax.uid.unwrap_or(h.uid),
            gid: pax.gid.unwrap_or(h.gid),
            mtime: pax.mtime.unwrap_or(Time {
                sec: h.mtime,
                nsec: 0,
            }),
        };
        match self.content(h, &mut pax, size, &path, marks) {
            Ok(content) => self.entry(&name, path, marks, content, pax),
            Err(Refusal::Member(code, text)) => {
                // The links that follow may mean this one, not an earlier file.
                self.files.skipped(path, marks);
                self.refuse(&name, code, text);
            }
            Err(Refusal::Archive(damage)) => return Err(damage),
        }
        Ok(())
    }

    /// The member's name for the report, and its path, or what is wrong with
    /// the name.
    fn path(&mut self, h: &Header, pax: &mut Pax) -> (Vec<u8>, Result<RelPath, String>) {
        // autorewritten
        let name = match pax.long_name.take() {
            Some(name) => Ok(name),
            None => self.names.real(&h.name, h.whole, pax.path.take(), true),
        };
        match name {
            Ok(name) => {
                let path = RelPath::clean(&name);
                (name, path)
            }
            Err(e) => (h.name.clone(), Err(e)),
        }
    }

    /// The member NAME, or something of it, can't be restored.
    fn refuse(&mut self, name: &[u8], code: Code, text: impl Into<String>) {
        self.ready.push_back(Step::Skipped {
            name: name.to_vec(),
            code,
            text: text.into(),
        });
    }

    /// The member's entry, after what can't be restored of it.
    fn entry(&mut self, name: &[u8], path: RelPath, marks: Marks, content: Content, pax: Pax) {
        // autorewritten
        let acl_access = self.acl(name, pax.access.as_deref(), "ACL");
        let acl_default = self.acl(name, pax.default.as_deref(), "default ACL");
        if pax.nfs4 {
            self.refuse(name, Code::Acl, "an NFSv4 ACL, which Linux can't set");
        }
        self.ready.push_back(Step::Entry(Box::new(Entry {
            path,
            kind: content.kind,
            file: Some(content.file),
            has_data: false,
            uid: marks.uid,
            gid: marks.gid,
            mode: marks.mode,
            mtime: marks.mtime,
            atime: pax.atime,
            xattrs: pax.xattrs,
            acl_access,
            acl_default,
            size: content.body.as_ref().map(Body::size),
        })));
        self.data = content.body;
    }

    /// The entries of an ACL; none if one of them can't be read.
    fn acl(&mut self, name: &[u8], text: Option<&[u8]>, what: &str) -> Vec<AclEntry> {
        // autorewritten
        let entries: Result<_, _> = text
            .unwrap_or_default()
            .split(|&b| b == b',')
            .filter(|e| !e.is_empty())
            .map(acl_entry)
            .collect();
        entries.unwrap_or_else(|e| {
            let text = format!("its {what} in the archive makes no sense: {e}");
            self.refuse(name, Code::Acl, text);
            Vec::new()
        })
    }

    /// All that the member is.  A hard link has the file number of an earlier
    /// member.
    fn content(
        &mut self,
        h: &Header,
        pax: &mut Pax,
        size: u64,
        path: &RelPath,
        marks: Marks,
    ) -> Result<Content, Refusal> {
        // autorewritten
        let (kind, body) = self.kind(h, pax, size, path)?;
        let file = match &kind {
            Kind::HardLink { to } => {
                let file = self.files.link(path.clone(), to, marks);
                file.map_err(|e| Refusal::Member(Code::LinkTarget, e))?
            }
            _ => self.files.member(path.clone(), marks),
        };
        Ok(Content { kind, file, body })
    }

    /// The member's kind, and where a regular file's data are.
    fn kind(
        &mut self,
        h: &Header,
        pax: &mut Pax,
        size: u64,
        path: &RelPath,
    ) -> Result<(Kind, Option<Body>), Refusal> {
        // autorewritten
        if pax.gnu_sparse {
            let text = "a sparse file of GNU tar's kind, which star doesn't make";
            return Err(Refusal::Member(Code::Unsupported, text.into()));
        }
        let major = pax.major.unwrap_or(h.major);
        let minor = pax.minor.unwrap_or(h.minor);
        let kind = match h.kind {
            // Before POSIX a directory was a file with a slash.
            0 if h.name.ends_with(b"/") => Kind::Dir,
            0 | b'0' | b'7' => return Ok((Kind::File, Some(Body::Plain(size)))),
            b'S' => return Ok((Kind::File, Some(self.sparse(h, pax)?))),
            b'1' => self.hard_link(h, pax)?,
            b'2' => self.symlink(h, pax, path)?,
            b'3' => Kind::Char { major, minor },
            b'4' => Kind::Block { major, minor },
            b'5' => Kind::Dir,
            b'6' => Kind::Fifo,
            t => {
                let text = format!("a member of an unknown type (\"{}\")", show(&[t]));
                return Err(Refusal::Member(Code::Unsupported, text));
            }
        };
        Ok((kind, None))
    }

    fn hard_link(&mut self, h: &Header, pax: &mut Pax) -> Result<Kind, Refusal> {
        let target = self.target(h, pax, true)?;
        let to = RelPath::clean(&target)
            .map_err(|e| Refusal::Member(Code::BadName, format!("a hard link to {e}")))?;
        Ok(Kind::HardLink { to })
    }

    fn symlink(&mut self, h: &Header, pax: &mut Pax, path: &RelPath) -> Result<Kind, Refusal> {
        // autorewritten
        let target = self.target(h, pax, false)?;
        if target.is_empty() || target.contains(&0) || target.len() >= PATH_MAX {
            let text = "a symbolic link with an impossible target";
            return Err(Refusal::Member(Code::BadName, text.into()));
        }
        if !h.link_whole && target.is_ascii() {
            self.names.doubt(path);
        }
        Ok(Kind::Symlink { target })
    }

    /// Where a link leads.  Only a HARD one's target is a name of the set's.
    fn target(&mut self, h: &Header, pax: &mut Pax, hard: bool) -> Result<Vec<u8>, Refusal> {
        if let Some(target) = pax.long_link.take() {
            return Ok(target);
        }
        self.names
            .real(&h.link, h.link_whole, pax.linkpath.take(), hard)
            .map_err(|e| Refusal::Member(Code::BadName, format!("a link: {e} (of its target)")))
    }

    /// A sparse file: first the map of its regions, in blocks of its own, then
    /// their data without the holes; the member's size counts both.
    fn sparse(&mut self, h: &Header, pax: &Pax) -> Result<Body, Refusal> {
        // autorewritten
        // The header itself has room for some of the map, but star leaves
        // that empty for `exustar`, and says there that nothing follows.
        if h.gnu || h.odd_map {
            // Where its data end can't be told for certain either.
            let text = "a sparse file of a kind Mondo's star doesn't make";
            return Err(self.damage(text).into());
        }
        let real = pax.realsize.unwrap_or(h.realsize);
        let map = self.map(real)?;
        // The regions don't overlap, so this can't be more than REAL.
        let data = map.iter().map(|&(_, len)| len).sum();
        if padded(data) != Some(self.left) {
            return Err(bad_map("doesn't fit its data"));
        }
        Ok(Body::Sparse(map, real))
    }

    /// The map of a sparse file of REAL bytes: its regions rise, don't overlap
    /// and are within the file.
    fn map(&mut self, real: u64) -> Result<Vec<(u64, u64)>, Refusal> {
        // autorewritten
        let mut map = Vec::new();
        let mut at = 0;
        let (mut more, mut open) = (true, true);
        while more {
            let b = self.map_block()?;
            more = b[504] == b'1';
            for e in b[..504].chunks_exact(24) {
                let (Some(off), Some(len)) = (unsigned(&e[..12]), unsigned(&e[12..])) else {
                    return Err(bad_map("has something else in a number's place"));
                };
                // An entry of zeros ends the map, even if more blocks follow.
                open &= (off, len) != (0, 0);
                if !open {
                    break;
                }
                let end = off.checked_add(len);
                let Some(end) = end.filter(|&end| off >= at && end <= real) else {
                    return Err(bad_map("makes no sense"));
                };
                if map.len() == MAP_MAX {
                    let text = format!("a sparse file in more than {MAP_MAX} pieces");
                    return Err(Refusal::Member(Code::Unsupported, text));
                }
                map.push((off, len));
                at = end;
            }
        }
        Ok(map)
    }

    fn map_block(&mut self) -> Result<[u8; BLOCK], Refusal> {
        // autorewritten
        if self.left < BLOCK as u64 {
            return Err(bad_map("is longer than its data"));
        }
        let Some(b) = self.block()? else {
            let text = "the archive ends within a sparse file's map";
            return Err(self.too_soon(text).into());
        };
        self.left -= BLOCK as u64;
        Ok(b)
    }
}

fn bad_map(why: &str) -> Refusal {
    Refusal::Member(Code::DataDamaged, format!("a sparse file whose map {why}"))
}

/// Gives the names of a set as its file list has them.
type FileList = dyn FnOnce() -> Result<Vec<Vec<u8>>, String>;

/// Tells the real names where star didn't store them well.
///
/// star writes a name's raw bytes in the header, cut to the field there, and
/// turns them into UTF-8 for the pax record, which goes wrong in any locale
/// that isn't UTF-8.
#[derive(Default)]
struct Names {
    /// Until it has been asked.
    ask: Option<Box<FileList>>,
    /// Its answer, sorted.
    list: Option<Vec<Vec<u8>>>,
    locale: Locale,
    /// Symlinks whose target may have been cut, were the locale such.
    doubtful: Vec<String>,
}

/// How star turned names into UTF-8 for its pax records, as far as the
/// members so far have shown it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Locale {
    #[default]
    Unknown,
    /// Unchanged.
    Utf8,
    /// The C locale's: cut at the first byte that isn't ASCII.
    Cuts,
}

impl Names {
    /// The name (or link target) that a header has as FIELD, WHOLE or cut,
    /// and the pax records as RECORD.  LISTED: it is one the file list has.
    fn real(
        &mut self,
        field: &[u8],
        whole: bool,
        record: Option<Vec<u8>>,
        listed: bool,
    ) -> Result<Vec<u8>, String> {
        // autorewritten
        let Some(record) = record else {
            return Ok(field.to_vec());
        };
        // Only such a name shows what the locale does, or suffers from it.
        let odd = !field.is_ascii();
        if odd {
            self.learn_locale(field, &record);
        }
        if whole {
            return Ok(if odd { field.to_vec() } else { record });
        }
        if listed {
            if let Some(name) = self.look_up(field, &record)? {
                return Ok(name);
            }
        }
        if odd && !record.starts_with(field) {
            return Err("star didn't store its name whole, and the file list doesn't tell".into());
        }
        Ok(record)
    }

    /// Compares the header's own bytes with what star made of them.
    fn learn_locale(&mut self, field: &[u8], record: &[u8]) {
        if record.starts_with(field) {
            self.locale = Locale::Utf8;
        } else if field.starts_with(record) {
            self.locale = Locale::Cuts;
        }
    }

    /// The one name of the file list that star would have stored as FIELD,
    /// cut, and RECORD.  `None` if there is none (or no list).
    fn look_up(&mut self, field: &[u8], record: &[u8]) -> Result<Option<Vec<u8>>, String> {
        // autorewritten
        let locale = self.locale;
        let list = self.list();
        let has = |name: &[u8]| list.binary_search_by(|l| l.as_slice().cmp(name)).is_ok();
        let (field, name) = (without_slash(field), without_slash(record));
        let mut fit = Vec::new();

        // The record is right.
        if name.starts_with(field) && has(name) {
            if locale == Locale::Utf8 {
                return Ok(Some(name.to_vec()));
            }
            fit.push(name.to_vec());
        }

        // The record is cut.  The header shows more of the name, or else what
        // follows the record in the real name isn't ASCII.
        let (start, first) = if record.len() < field.len() && field.starts_with(record) {
            (field, field.to_vec())
        } else {
            (record, [record, &[0x80]].concat())
        };
        let from = list.partition_point(|l| *l < first);
        let cut = list[from..].iter().take_while(|l| l.starts_with(start));
        // Two are as bad as more.
        fit.extend(cut.take(2).cloned());

        // The record is Latin-1 turned into UTF-8.
        if let Some(raw) = latin1(name).filter(|raw| raw != name && has(raw)) {
            fit.push(raw);
        }

        // None is here twice: a cut name is longer than the record, and one in
        // Latin-1 is shorter.
        match fit.len() {
            0 | 1 => Ok(fit.pop()),
            _ => Err("star may have cut its name, and several in the file list fit".into()),
        }
    }

    /// The names of the file list, sorted; none if there is no list.
    fn list(&mut self) -> &[Vec<u8>] {
        self.list.get_or_insert_with(|| {
            let answer = self.ask.take().and_then(|ask| ask().ok());
            let mut list = answer.unwrap_or_default();
            list.sort_unstable();
            list.dedup();
            list
        })
    }

    /// The symlink at PATH has a long target that shows no byte star could
    /// have cut it at; the file list has no targets to compare it with.
    fn doubt(&mut self, path: &RelPath) {
        if self.doubtful.len() < NOTED_MAX {
            self.doubtful.push(path.show());
        }
    }

    /// The links in doubt, now that all names have shown what they can.
    fn doubts(&self) -> &[String] {
        match self.locale {
            Locale::Cuts => &self.doubtful,
            Locale::Unknown | Locale::Utf8 => &[],
        }
    }
}

/// A directory has a slash in the archive, and none in the file list.
fn without_slash(name: &[u8]) -> &[u8] {
    name.strip_suffix(b"/").unwrap_or(name)
}

/// The bytes a name had, if it was Latin-1 before it was made UTF-8.
fn latin1(name: &[u8]) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(name).ok()?;
    s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect()
}

/// What follows can't be told from a part of the backup.
const FOLLOW: &str = "other data follow what bzip2 unpacked";

impl Reader {
    /// The first zero block has been read.
    fn end(&mut self) -> Result<Step, SetDamage> {
        // autorewritten
        let mut notes = Vec::new();
        let only_zeros = self.only_zeros().map_err(|e| self.damage(e))?;
        if !only_zeros {
            notes.push("other data follow the archive's end; they weren't read".into());
        }
        let tail = self.finish().map_err(|e| self.damage(e))?;
        if tail.zeros > 0 {
            notes.push("zeros follow the compressed archive".into());
        }
        if tail.other {
            let note = if only_zeros {
                self.left_over()
            } else {
                Err(FOLLOW.into())
            };
            notes.push(note.map_err(|e| self.damage(e))?);
        }
        notes.extend(self.unknown.iter().map(|keyword| {
            format!("the archive has \"{keyword}\" records, which bko-mondo doesn't use")
        }));
        notes.extend(self.names.doubts().iter().map(|link| {
            format!(
                "{link}: star cut other names in this set at a letter that isn't ASCII, and may \
                 have cut this link's target too"
            )
        }));
        Ok(Step::End(SetEnd {
            split_links: Vec::new(),
            notes,
        }))
    }

    /// Whether the rest of the input is nothing but zeros.  It's read to its
    /// end either way: only there does a decompressor know that all was sound.
    fn only_zeros(&mut self) -> Result<bool, String> {
        let mut only_zeros = true;
        let mut buf = vec![0; 64 << 10];
        loop {
            match self.get(&mut buf)? {
                0 => return Ok(only_zeros),
                n => only_zeros = only_zeros && buf[..n].iter().all(|&b| b == 0),
            }
        }
    }

    /// What to say of the bytes behind a whole archive, whose stream was
    /// sound.  Else why they count as damage: they may be another archive, or
    /// have the only copy of a file, which nothing but the file list shows.
    ///
    /// Mondo runs star again when it complained, if only of a file that was
    /// gone or of a hard link in another set.  star writes over the first try
    /// and doesn't cut the file off, so what a shorter second try leaves of the
    /// first is still there.  (afio cuts it off.)
    fn left_over(&mut self) -> Result<String, String> {
        // autorewritten
        let packed = self.packed.as_ref().ok_or(FOLLOW)?;
        let rest = match codec::after_bzip2(packed) {
            Ok(Some(rest)) if rest.left() > 0 => rest,
            _ => return Err(FOLLOW.into()),
        };
        // What can't be read may be one.
        if has_archive(&rest).unwrap_or(true) {
            return Err(FOLLOW.into());
        }
        if self.names.list().is_empty() {
            return Err(format!(
                "{FOLLOW}, and there is no file list to show whether a file is missing"
            ));
        }
        Ok(format!(
            "the set is whole; the {} bytes after its end aren't part of it and weren't used \
             (most likely left over from a first, longer try of Mondo's)",
            rest.left()
        ))
    }
}

const GZIP: &[u8] = b"\x1f\x8b\x08";
/// How a .bz2 stream goes on after `BZh` and its level.
const BZIP2_BLOCK: [&[u8]; 2] = [b"1AY&SY", b"\x17\x72\x45\x38\x50\x90"];
const CPIO: [&[u8]; 5] = [b"070701", b"070702", b"070707", b"070717", b"070727"];
/// What a tar header has at 257.
const TAR: &[u8] = b"ustar";

/// The most places in one tail where gzip data are tried out.
const TRIED_MAX: u32 = 10_000;

/// Whether an archive, packed or not, begins anywhere in REST.  Packed data
/// that are only the end of one look like nothing.
fn has_archive(rest: &Range) -> io::Result<bool> {
    // autorewritten
    let mut buf = vec![0; 64 << 10];
    let n = rest.peek(0, &mut buf)?;
    if is_nearly_archive(&buf[..n]) {
        return Ok(true);
    }
    let (mut at, mut tried) = (0, 0);
    loop {
        let n = rest.peek(at, &mut buf)?;
        let last = n < buf.len();
        // What a header needs to be told by is whole here, or in the next.
        let new = if last { n } else { n - BLOCK };
        for i in 0..new {
            let b = &buf[i..n];
            if b.starts_with(GZIP) {
                // Three bytes are met by chance in some MB, so it is unpacked.
                tried += 1;
                if tried > TRIED_MAX || is_gzip(rest.from(at + i as u64)) {
                    return Ok(true);
                }
            }
            if is_archive(b) {
                return Ok(true);
            }
        }
        if last {
            return Ok(false);
        }
        at += new as u64;
    }
}

/// Whether an archive begins right at B's start: any kind but gzip's, which
/// has too little to be told by.
fn is_archive(b: &[u8]) -> bool {
    // autorewritten
    let packed = match b {
        [b'B', b'Z', b'h', _, block @ ..] => BZIP2_BLOCK.iter().any(|m| block.starts_with(m)),
        [0x89 | 0xfd, ..] => Codec::from_magic(b).is_some(),
        // An old .lzma whose length wasn't known: from a pipe.
        [0x5d, 0, 0, _, _, len @ ..] => len.starts_with(&[0xff; 8]),
        [b'0', ..] => CPIO.iter().any(|m| b.starts_with(m)),
        _ => false,
    };
    packed || b.get(257..262) == Some(TAR)
}

/// Whether something comes out of FROM, even if it is damaged further on or
/// has more behind it.
fn is_gzip(from: Range) -> bool {
    let mut some = Vec::new();
    let mut gzip = Gunzip::new(from, STREAM_MAX).take(4096);
    gzip.read_to_end(&mut some).is_ok() || !some.is_empty()
}

/// Whether an archive, packed or not, begins right at B's start, though one
/// of the bytes it is told by may be damaged.  A tail is too short for so many
/// of them to be right by chance.
fn is_nearly_archive(b: &[u8]) -> bool {
    // autorewritten
    let near = |at: usize, magic: &[u8]| {
        let there = b.get(at..at + magic.len());
        there.is_some_and(|there| there.iter().zip(magic).filter(|(a, b)| a != b).count() <= 1)
    };
    // gzip's flags have three bits that are always 0.
    let flags = b.get(3).is_some_and(|flags| flags & 0xe0 == 0);
    b.starts_with(GZIP)
        || (near(0, GZIP) && flags)
        || BZIP2_BLOCK.iter().any(|m| near(4, m))
        || near(0, b"\xfd7zXZ\0")
        || near(0, b"\x89LZO\0\r\n\x1a\n")
        // An old .lzma, see `is_archive`.
        || near(5, &[0xff; 8])
        || CPIO.iter().any(|m| near(0, m))
        || near(257, TAR)
}

/// One header block, its numbers read.
#[allow(clippy::struct_excessive_bools)]
struct Header {
    kind: u8,
    /// Prefix and name together.
    name: Vec<u8>,
    /// False where `name` may be only the first 100 bytes.
    whole: bool,
    link: Vec<u8>,
    link_whole: bool,
    mode: u32,
    uid: u32,
    gid: u32,
    size: u64,
    mtime: i64,
    /// Of a device; else 0.
    major: u32,
    minor: u32,
    /// Of a sparse file; else 0.
    realsize: u64,
    /// Some of its map, or of something else, is in the header.
    odd_map: bool,
    /// GNU tar's own form, which has no prefix.
    gnu: bool,
}

fn header(b: &[u8; BLOCK]) -> Result<Header, &'static str> {
    let sum = octal(&b[148..156]).ok_or("not a tar header")?;
    if !checksums(b).contains(&sum) {
        return Err("not a tar header (its checksum is wrong)");
    }
    read_fields(b).ok_or("a tar header with something else in a number's place")
}

/// The sum of all bytes, blanks in the sum's own place.  Old tars added signed
/// bytes; star takes both.
fn checksums(b: &[u8; BLOCK]) -> [i64; 2] {
    let mut b = *b;
    b[148..156].fill(b' ');
    let unsigned = b.iter().map(|&c| i64::from(c)).sum();
    let signed = b.iter().map(|&c| i64::from(i8::from_ne_bytes([c]))).sum();
    [unsigned, signed]
}

/// `None`: there is something else in a number's place.
fn read_fields(b: &[u8; BLOCK]) -> Option<Header> {
    // autorewritten
    let small = |field: &[u8]| u32::try_from(number(field)?).ok();
    let kind = b[156];
    let device = matches!(kind, b'3' | b'4');
    let sparse = kind == b'S';
    let gnu = &b[257..263] == b"ustar ";

    let field = until_nul(&b[..100]);
    // star's prefix has 131 bytes, the last always 0, then come times where
    // POSIX's goes on.  Up to the first NUL is right for both.  A sparse file
    // has something else there: see `odd_map`.
    let prefix = match &b[257..263] {
        b"ustar\0" if !sparse => until_nul(&b[345..500]),
        _ => &[],
    };
    let name = if prefix.is_empty() {
        field.to_vec()
    } else {
        [prefix, b"/", field].concat()
    };
    let link = until_nul(&b[157..257]);
    Some(Header {
        kind,
        name,
        whole: !prefix.is_empty() || field.len() < 100,
        link: link.to_vec(),
        link_whole: link.len() < 100,
        // Some tars leave the file's type in it.
        mode: small(&b[100..108])? & 0o7777,
        uid: small(&b[108..116])?,
        gid: small(&b[116..124])?,
        size: unsigned(&b[124..136])?,
        mtime: number(&b[136..148])?,
        major: if device { small(&b[329..337])? } else { 0 },
        minor: if device { small(&b[337..345])? } else { 0 },
        realsize: if sparse && !gnu {
            unsigned(&b[452..464])?
        } else {
            0
        },
        odd_map: sparse && (b[345] != 0 || b[355..452].iter().any(|&c| c != 0)),
        gnu,
    })
}

/// A number field: octal digits, or with the top bit of its first byte set,
/// binary.  An empty one is 0.
fn number(b: &[u8]) -> Option<i64> {
    // autorewritten
    let (&first, rest) = b.split_first()?;
    if first & 0x80 == 0 {
        return octal(b);
    }
    if let Some(([_, between @ ..], low)) = b.split_last_chunk::<8>() {
        // star extends a negative number's sign over the last 8 bytes, GNU tar
        // over all.  Those 8 are right for both; the ones before say nothing.
        let zeros = first == 0x80 && between.iter().all(|&b| b == 0);
        let ones = first == 0xff && between.iter().all(|&b| b == 0xff);
        return (zeros || ones).then(|| i64::from_be_bytes(*low));
    }
    // At most 8 bytes, and the top bit isn't part of the number.
    let high = i64::from(first & 0x7f);
    Some(rest.iter().fold(high, |v, &b| v << 8 | i64::from(b)))
}

/// As `number`, for what can't be negative.
fn unsigned(b: &[u8]) -> Option<u64> {
    u64::try_from(number(b)?).ok()
}

/// Digits, blanks before them, and blanks or NULs after them.
fn octal(b: &[u8]) -> Option<i64> {
    let b = b.trim_ascii_start();
    let digits = b.iter().take_while(|c| (b'0'..=b'7').contains(c)).count();
    let (digits, rest) = b.split_at(digits);
    if !rest.iter().all(|c| matches!(c, b' ' | 0)) {
        return None;
    }
    // At most 12 digits, so 36 bits.
    Some(digits.iter().fold(0, |v, c| v << 3 | i64::from(c - b'0')))
}

/// SIZE, filled up to whole blocks.
fn padded(size: u64) -> Option<u64> {
    size.checked_next_multiple_of(BLOCK as u64)
}

fn until_nul(b: &[u8]) -> &[u8] {
    b.split(|&b| b == 0).next().unwrap_or_default()
}

/// What the records before a member say of it.
#[derive(Default)]
struct Pax {
    /// GNU tar's way, a member of its own.
    long_name: Option<Vec<u8>>,
    long_link: Option<Vec<u8>>,
    path: Option<Vec<u8>>,
    linkpath: Option<Vec<u8>>,
    size: Option<u64>,
    realsize: Option<u64>,
    uid: Option<u32>,
    gid: Option<u32>,
    major: Option<u32>,
    minor: Option<u32>,
    mtime: Option<Time>,
    atime: Option<Time>,
    xattrs: Vec<Xattr>,
    access: Option<Vec<u8>>,
    default: Option<Vec<u8>>,
    nfs4: bool,
    gnu_sparse: bool,
    /// All of it, for the limit.
    bytes: u64,
}

/// Global records that say nothing a restore needs; more may follow each.
const KNOWN_GLOBAL: [&[u8]; 6] = [
    b"SCHILY.release",
    b"SCHILY.archtype",
    b"SCHILY.volhdr.",
    b"SCHILY.devminorbits",
    b"hdrcharset",
    b"comment",
];

/// A member's records that say nothing a restore needs.
const PASSED_OVER: [&[u8]; 13] = [
    b"ctime",
    // The owner is taken by number.
    b"uname",
    b"gname",
    b"comment",
    b"charset",
    b"hdrcharset",
    b"SCHILY.dev",
    b"SCHILY.ino",
    b"SCHILY.nlink",
    b"SCHILY.filetype",
    b"SCHILY.tarfiletype",
    b"SCHILY.devminorbits",
    b"SCHILY.acl.type",
];

impl Reader {
    /// The records of one header.  GLOBAL ones are about the archive: one that
    /// only a member can have is as good as unknown there.
    fn pax_records(&mut self, mut b: &[u8], global: bool) -> Result<(), String> {
        // autorewritten
        while !b.is_empty() {
            let (key, value, rest) = record(b).ok_or("a file's records make no sense")?;
            let known = if global {
                KNOWN_GLOBAL.iter().any(|k| key.starts_with(k))
            } else {
                self.pax.set(key, value)?
            };
            if !known && self.unknown.len() < NOTED_MAX {
                self.unknown.insert(show(&key[..key.len().min(100)]));
            }
            b = rest;
        }
        Ok(())
    }
}

impl Pax {
    /// False for a keyword nothing here knows.
    fn set(&mut self, key: &[u8], value: &[u8]) -> Result<bool, String> {
        // autorewritten
        match key {
            // An empty one is a name cut at its first byte.
            b"path" => self.path = Some(value.to_vec()),
            b"linkpath" => self.linkpath = Some(value.to_vec()),
            b"size" => self.size = parse(key, value, length)?,
            b"SCHILY.realsize" => self.realsize = parse(key, value, length)?,
            b"uid" => self.uid = parse(key, value, decimal)?,
            b"gid" => self.gid = parse(key, value, decimal)?,
            b"SCHILY.devmajor" => self.major = parse(key, value, decimal)?,
            b"SCHILY.devminor" => self.minor = parse(key, value, decimal)?,
            b"mtime" => self.mtime = parse(key, value, time)?,
            b"atime" => self.atime = parse(key, value, time)?,
            // An empty one has no entries, which is the same as none.
            b"SCHILY.acl.access" => self.access = Some(value.to_vec()),
            b"SCHILY.acl.default" => self.default = Some(value.to_vec()),
            b"SCHILY.acl.ace" => self.nfs4 = !value.is_empty(),
            _ => {
                if let Some(name) = key.strip_prefix(b"SCHILY.xattr.") {
                    // An empty value is an empty attribute: star means it so.
                    self.xattrs.push((name.to_vec(), value.to_vec()));
                } else if key.starts_with(b"GNU.sparse.") {
                    self.gnu_sparse = true;
                } else {
                    return Ok(PASSED_OVER.contains(&key));
                }
            }
        }
        Ok(true)
    }
}

/// VALUE as READ takes it.  An empty one takes back what came before: the
/// header counts again.
fn parse<T>(key: &[u8], value: &[u8], read: fn(&[u8]) -> Option<T>) -> Result<Option<T>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    match read(value) {
        Some(value) => Ok(Some(value)),
        None => Err(format!("a \"{}\" record that makes no sense", show(key))),
    }
}

/// The next pax record, `LEN KEY=VALUE\n`: key, value, what follows.  Only
/// LEN says where it ends: a value can hold anything.
fn record(b: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let space = b.iter().take(20).position(|&c| c == b' ')?;
    let (one, rest) = b.split_at_checked(decimal(&b[..space])?)?;
    let one = one.get(space + 1..)?.strip_suffix(b"\n")?;
    let equals = one.iter().position(|&c| c == b'=')?;
    Some((&one[..equals], &one[equals + 1..], rest))
}

/// Digits only: Rust's own parser would take a sign too.
fn decimal<T: FromStr>(b: &[u8]) -> Option<T> {
    if !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// A file's length, which the kernel holds as a signed number.
fn length(b: &[u8]) -> Option<u64> {
    decimal::<i64>(b)?.try_into().ok()
}

/// star prints a time's two parts as the kernel has them: `-2.500000000` is
/// 1.5 s before 1970.
fn time(b: &[u8]) -> Option<Time> {
    // autorewritten
    let mut parts = b.splitn(2, |&c| c == b'.');
    let (whole, fraction) = (parts.next()?, parts.next().unwrap_or_default());
    let sec = match whole.strip_prefix(b"-") {
        Some(digits) => -decimal::<i64>(digits)?,
        None => decimal(whole)?,
    };
    if !fraction.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let digit = |i| fraction.get(i).map_or(0, |c| u32::from(c - b'0'));
    let nsec = (0..9).fold(0, |nsec, i| nsec * 10 + digit(i));
    Some(Time { sec, nsec })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        BLOCK, FOLLOW, Input, MAP_MAX, PAX_MAX, Pax, Reader, header, number, open, padded, time,
        unsigned, until_nul,
    };
    use crate::codec::{TOOL_DIRS, Tail, Tools, Unpack};
    use crate::entry::{AclTag, Entry, Kind, Time, show};
    use crate::gzip::tests::pack as gzip;
    use crate::set::{
        DataEnd, DataError, DataSink, NullSink, SetDamage, SetReader, SinkError, Step,
    };
    use crate::source::{Range, Source};
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::fmt::Write as _;
    use std::io::{self, Cursor, ErrorKind, Read};
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::Arc;

    // What archives are made of.

    /// The member with BYTES put into its header at AT, and the sum made right.
    fn with(mut member: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        member[at..at + bytes.len()].copy_from_slice(bytes);
        member[148..156].fill(b' ');
        let sum: u32 = member[..BLOCK].iter().map(|&c| u32::from(c)).sum();
        member[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        member
    }

    /// A number as a header has it.
    fn octal(n: u64) -> Vec<u8> {
        format!("{n:011o} ").into_bytes()
    }

    /// A member with its data, padded.
    pub(crate) fn member(kind: u8, name: &[u8], data: &[u8]) -> Vec<u8> {
        // autorewritten
        let mut b = vec![0; BLOCK];
        b[..name.len()].copy_from_slice(name);
        b[100..108].copy_from_slice(b"0000644 ");
        b[108..116].copy_from_slice(b"0000001 ");
        b[116..124].copy_from_slice(b"0000002 ");
        b[124..136].copy_from_slice(&octal(data.len() as u64));
        b[136..148].copy_from_slice(b"00000000012 ");
        b[156] = kind;
        let mut b = with(b, 257, b"ustar\x0000");
        b.extend(data);
        b.resize(b.len().next_multiple_of(BLOCK), 0);
        b
    }

    /// As `member`, with a time; a hard link's DATA are its target.
    pub(crate) fn dated(kind: u8, name: &[u8], data: &[u8], mtime: u32) -> Vec<u8> {
        let b = if kind == b'1' {
            link(kind, name, data)
        } else {
            member(kind, name, data)
        };
        with(b, 136, &octal(mtime.into()))
    }

    /// A hard link ('1') or a symbolic one ('2').
    fn link(kind: u8, name: &[u8], target: &[u8]) -> Vec<u8> {
        with(member(kind, name, b""), 157, target)
    }

    pub(crate) fn pax(records: &[(&str, &[u8])]) -> Vec<u8> {
        let records: Vec<_> = records.iter().map(|(k, v)| record(k, v)).collect();
        member(b'x', b"././@PaxHeader", &records.concat())
    }

    /// `LEN KEY=VALUE\n`, where LEN counts itself.
    fn record(key: &str, value: &[u8]) -> Vec<u8> {
        let others = key.len() + value.len() + 3;
        let len = (1..9)
            .map(|digits| others + digits)
            .find(|len| len.to_string().len() + others == *len);
        let start = format!("{} {key}=", len.unwrap());
        [start.as_bytes(), value, b"\n"].concat()
    }

    /// The end of a tar.
    pub(crate) fn end() -> Vec<u8> {
        vec![0; 2 * BLOCK]
    }

    /// A whole archive.
    fn tar(members: &[Vec<u8>]) -> Vec<u8> {
        [members.concat(), end()].concat()
    }

    fn file(name: &str, data: &str) -> Vec<u8> {
        member(b'0', name.as_bytes(), data.as_bytes())
    }

    /// One block of a sparse file's map.
    fn map(regions: &[(u64, u64)]) -> Vec<u8> {
        let numbers = regions.iter().flat_map(|&(off, len)| [off, len]);
        let mut b: Vec<u8> = numbers.flat_map(octal).collect();
        b.resize(BLOCK, 0);
        b
    }

    /// As `map`, where one more block follows.
    fn map_and_more(regions: &[(u64, u64)]) -> Vec<u8> {
        let mut b = map(regions);
        b[504] = b'1';
        b
    }

    /// The sparse file "s" of REAL bytes, as star writes it.
    fn sparse(maps: &[u8], real: u64, data: &[u8]) -> Vec<u8> {
        with(
            member(b'S', b"s", &[maps, data].concat()),
            452,
            &octal(real),
        )
    }

    // What they are read from.

    fn plain(tar: Vec<u8>) -> Reader {
        Reader::new(Input::Plain(Box::new(Cursor::new(tar))))
    }

    /// What each read of the input gives; then it is at its end.
    struct Script(VecDeque<io::Result<Vec<u8>>>);

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            // autorewritten
            let Some(next) = self.0.pop_front() else {
                return Ok(0);
            };
            let mut bytes = next?;
            let n = bytes.len().min(buf.len());
            buf[..n].copy_from_slice(&bytes[..n]);
            if n < bytes.len() {
                self.0.push_front(Ok(bytes.split_off(n)));
            }
            Ok(n)
        }
    }

    fn script<const N: usize>(reads: [io::Result<Vec<u8>>; N]) -> Reader {
        Reader::new(Input::Plain(Box::new(Script(reads.into()))))
    }

    fn bad_place<T>() -> io::Result<T> {
        Err(io::Error::other("a bad place"))
    }

    /// A decompressor that gives these bytes, and says this at the end.
    struct Fake(Cursor<Vec<u8>>, Result<Tail, String>);

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Unpack for Fake {
        fn finish(self: Box<Self>) -> Result<Tail, String> {
            self.1
        }
    }

    fn unpacked(tar: Vec<u8>, end: Result<Tail, String>) -> Reader {
        Reader::new(Input::Packed(Box::new(Fake(Cursor::new(tar), end))))
    }

    /// Nothing follows the compressed archive.
    const ALONE: Tail = Tail {
        zeros: 0,
        other: false,
    };
    const FOLLOWED: Tail = Tail {
        zeros: 0,
        other: true,
    };

    // What is read from them.

    /// A file's data as text, each hole as its length in angle brackets.
    #[derive(Default)]
    struct Text(String);

    impl DataSink for Text {
        fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
            self.0 += &show(buf);
            Ok(())
        }
        fn hole(&mut self, len: u64) -> Result<(), SinkError> {
            write!(self.0, "<{len}>").unwrap();
            Ok(())
        }
    }

    /// All that R has to say, one line for each thing.
    fn told(r: Reader) -> Vec<String> {
        told_with_entries(r).0
    }

    fn told_with_entries(mut r: Reader) -> (Vec<String>, Vec<Entry>) {
        // autorewritten
        let (mut lines, mut entries) = (Vec::new(), Vec::new());
        loop {
            match r.step() {
                Err(SetDamage { offset, text }) => {
                    lines.push(format!("damage at {offset}: {text}"));
                    return (lines, entries);
                }
                Ok(Step::End(end)) => {
                    assert_eq!(end.split_links, []);
                    lines.extend(end.notes.iter().map(|n| format!("note: {n}")));
                    lines.push("end".into());
                    return (lines, entries);
                }
                Ok(Step::Skipped { name, code, text }) => {
                    lines.push(format!("{code:?} {}: {text}", show(&name)));
                }
                Ok(Step::Entry(e)) => {
                    lines.push(told_entry(&mut r, &e));
                    entries.push(*e);
                }
            }
        }
    }

    fn told_entry(r: &mut Reader, e: &Entry) -> String {
        // autorewritten
        assert!(!e.has_data);
        let path = e.path.show();
        if e.kind == Kind::File {
            let mut text = Text::default();
            return match r.data(&mut text) {
                Ok(end) => {
                    assert_eq!(e.size, Some(end.bytes));
                    format!("file {path}: {}", text.0)
                }
                Err(e) => format!("file {path}: {} {e:?}", text.0),
            };
        }
        assert_eq!(e.size, None);
        match &e.kind {
            Kind::HardLink { to } => format!("link {path} = {}", to.show()),
            Kind::Symlink { target } => format!("symlink {path} -> {}", show(target)),
            Kind::Dir => format!("dir {path}"),
            kind => format!("{kind:?} {path}"),
        }
    }

    fn entries(tar: Vec<u8>) -> Vec<Entry> {
        told_with_entries(plain(tar)).1
    }

    /// The only member's entry, which its RECORDS come before.
    fn entry(records: &[(&str, &[u8])], member: Vec<u8>) -> Entry {
        let mut all = entries(tar(&[pax(records), member]));
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    /// What R says of its first member.
    fn first(r: Reader) -> String {
        told(r).swap_remove(0)
    }

    /// What R says at the very end.
    fn last(r: Reader) -> String {
        told(r).pop().unwrap()
    }

    // ---- The archive and its members, one after another

    #[test]
    fn every_kind_of_member_is_told_in_its_order() {
        // autorewritten
        let device = |kind, name: &[u8]| {
            let b = with(member(kind, name, b""), 329, b"0000010 ");
            with(b, 337, b"0000021 ")
        };
        let set = tar(&[
            file("a", "12345"),
            link(b'1', b"b", b"a"),
            link(b'2', b"l", b"../any where"),
            device(b'3', b"c"),
            device(b'4', b"d"),
            member(b'5', b"dir/", b""),
            member(b'6', b"p", b""),
            member(b'7', b"contiguous", b"7"),
            member(0, b"old", b"0"),
            member(0, b"old-dir/", b""),
            file("slash/", "still a file"),
            file("empty", ""),
        ]);
        assert_eq!(
            told(plain(set)),
            [
                "file /a: 12345",
                "link /b = /a",
                "symlink /l -> ../any where",
                "Char { major: 8, minor: 17 } /c",
                "Block { major: 8, minor: 17 } /d",
                "dir /dir",
                "Fifo /p",
                "file /contiguous: 7",
                "file /old: 0",
                "dir /old-dir",
                "file /slash: still a file",
                "file /empty: ",
                "end",
            ]
        );
    }

    #[test]
    fn an_archive_that_ends_too_soon_is_damaged_where_it_ends() {
        // autorewritten
        let set = [
            pax(&[("uid", b"7")]),
            file("a", "12345"),
            sparse(&map(&[(0, 3)]), 3, b"xyz"),
        ]
        .concat();
        let cut = |n: usize| {
            let mut lines = told(plain(set[..n].to_vec()));
            let last = lines.pop().unwrap();
            (lines.pop().unwrap_or_default(), last)
        };
        let ends = |n, before: &str, at, what: &str| {
            let last = format!("damage at {at}: the archive ends {what}");
            assert_eq!(cut(n), (before.into(), last));
        };
        ends(0, "", 0, "without its end block");
        ends(1, "", 0, "within a header");
        ends(511, "", 0, "within a header");
        ends(512, "", 512, "within a file's records");
        ends(1023, "", 1023, "within a file's records");
        ends(1024, "", 1024, "without its end block");
        ends(1025, "", 1024, "within a header");
        let less = |data| format!("file /{data} Bad(\"the archive ends within the file's data\")");
        ends(1536, &less("a: "), 1536, "within the file's data");
        ends(1539, &less("a: 123"), 1539, "within the file's data");
        ends(1541, "file /a: 12345", 1541, "within a file's data");
        ends(2047, "file /a: 12345", 2047, "within a file's data");
        ends(2048, "file /a: 12345", 2048, "without its end block");
        ends(2560, "file /a: 12345", 2560, "within a sparse file's map");
        ends(2570, "file /a: 12345", 2560, "within a header");
        ends(3073, &less("s: x"), 3073, "within the file's data");
    }

    #[test]
    fn one_zero_block_is_an_end() {
        let set = [file("a", "1"), vec![0; BLOCK]].concat();
        assert_eq!(told(plain(set)), ["file /a: 1", "end"]);
    }

    #[test]
    fn a_whole_set_cut_anywhere_is_damaged_and_gives_what_came_before() {
        // autorewritten
        for (set, step) in [
            (tar(&[file("a", "12345"), file("b", "6")]), 1),
            (c_locale(), 13),
        ] {
            let whole = told(plain(set.clone()));
            let zeros = 1 + set.iter().rposition(|&b| b != 0).unwrap();
            let end = zeros.next_multiple_of(BLOCK) + BLOCK;
            for n in (0..end).step_by(step) {
                let mut lines = told(plain(set[..n].to_vec()));
                let last = lines.pop().unwrap();
                assert!(last.starts_with("damage at "), "{n}: {last}");
                // The last file may have only some of its data.
                lines.pop();
                assert_eq!(lines, whole[..lines.len()], "{n}");
            }
            assert_eq!(told(plain(set[..end].to_vec())), whole);
        }
    }

    #[test]
    fn no_flipped_bit_makes_it_panic() {
        // autorewritten
        let set = c_locale();
        for i in (0..set.len()).step_by(5) {
            let mut bad = set.clone();
            bad[i] ^= 1 << (i % 8);
            let mut r = plain(bad);
            let mut entries = 0;
            while let Ok(step) = r.step() {
                match step {
                    Step::Entry(_) => entries += 1,
                    Step::Skipped { .. } => {}
                    Step::End(_) => break,
                }
                let _ = r.data(&mut NullSink::default());
            }
            assert!(entries <= 6);
        }
    }

    #[test]
    fn a_decompressor_knows_better_why_the_archive_ends() {
        // autorewritten
        let cut = || file("a", "12345")[..600].to_vec();
        let sound = "damage at 600: the archive ends within a file's data";
        assert_eq!(last(unpacked(cut(), Ok(ALONE))), sound);
        assert_eq!(
            last(unpacked(cut(), Ok(FOLLOWED))),
            format!("{sound}, and other data follow what bzip2 unpacked")
        );
        assert_eq!(
            last(unpacked(cut(), Err("its sum is wrong".into()))),
            "damage at 600: its sum is wrong"
        );
    }

    #[test]
    fn an_interrupted_or_short_read_is_no_end() {
        let set = tar(&[file("a", "12345")]);
        let mut reads = Vec::new();
        for piece in set.chunks(100) {
            reads.push(Err(ErrorKind::Interrupted.into()));
            reads.push(Ok(piece.to_vec()));
        }
        let r = Reader::new(Input::Plain(Box::new(Script(reads.into()))));
        assert_eq!(told(r), ["file /a: 12345", "end"]);
    }

    #[test]
    fn a_bad_place_is_damage_wherever_it_is() {
        // autorewritten
        let set = [
            pax(&[("uid", b"7")]),
            file("a", "12345"),
            sparse(&map(&[(0, 3)]), 3, b"xyz"),
            end(),
        ]
        .concat();
        let bad_at = |n: usize| told(script([Ok(set[..n].to_vec()), bad_place()]));
        assert_eq!(bad_at(100), ["damage at 0: a bad place"]);
        assert_eq!(bad_at(600), ["damage at 512: a bad place"]);
        assert_eq!(
            bad_at(1540),
            [
                "file /a:  Bad(\"a bad place\")",
                "damage at 1536: a bad place"
            ]
        );
        let a = "file /a: 12345";
        assert_eq!(bad_at(1541), [a, "damage at 1541: a bad place"]);
        assert_eq!(bad_at(2570), [a, "damage at 2560: a bad place"]);
        let s = "file /s: xyz";
        assert_eq!(bad_at(3584), [a, s, "damage at 3584: a bad place"]);
        assert_eq!(bad_at(4096), [a, s, "damage at 4096: a bad place"]);
    }

    #[test]
    fn a_file_keeps_what_was_read_before_a_bad_place() {
        let half = file("a", &"x".repeat(200_000))[..100_000].to_vec();
        let lines = told(script([Ok(half), bad_place()]));
        let data = "x".repeat(64 << 10);
        assert_eq!(lines[0], format!("file /a: {data} Bad(\"a bad place\")"));
        assert_eq!(lines[1], "damage at 66048: a bad place");
    }

    #[test]
    fn after_an_error_the_input_is_not_asked_again() {
        // autorewritten
        let mut r = script([bad_place(), Ok(tar(&[file("a", "1")]))]);
        let bad = SetDamage {
            offset: 0,
            text: "a bad place".into(),
        };
        for _ in 0..3 {
            assert_eq!(r.step().err(), Some(bad.clone()));
        }
        let mut r = script([Ok(vec![1; 100]), Ok(Vec::new()), Ok(tar(&[file("a", "1")]))]);
        for offset in [0, 100] {
            let text = "the archive ends within a header".into();
            assert_eq!(r.step().err(), Some(SetDamage { offset, text }));
        }
        assert_eq!(
            r.get(&mut [0]),
            Err("the archive ends within a header".into())
        );
    }

    #[test]
    fn after_the_end_there_is_nothing() {
        let mut r = plain(tar(&[]));
        assert!(matches!(r.step(), Ok(Step::End(_))));
        let text = "the archive ends without its end block".into();
        assert_eq!(r.step().err(), Some(SetDamage { offset: 1024, text }));
    }

    #[test]
    fn data_are_given_once_and_only_of_a_file() {
        // autorewritten
        let mut r = plain(tar(&[file("a", "1"), member(b'5', b"d", b"")]));
        let none = Err(DataError::Bad("no data left to read".into()));
        let end = DataEnd {
            bytes: 1,
            zero_tail: false,
            unsummed: true,
        };
        assert_eq!(r.data(&mut Text::default()), none);
        assert!(r.step().is_ok());
        assert_eq!(r.data(&mut Text::default()), Ok(end));
        assert_eq!(r.data(&mut Text::default()), none);
        assert!(r.step().is_ok());
        assert_eq!(r.data(&mut Text::default()), none);
    }

    #[test]
    fn data_not_asked_for_are_passed_over_and_can_not_be_had_later() {
        let big = "x".repeat(150_000);
        let mut r = plain(tar(&[file("a", &big), member(b'6', b"p", b"")]));
        assert!(r.step().is_ok());
        assert!(matches!(r.step(), Ok(Step::Entry(e)) if e.kind == Kind::Fifo));
        let none = Err(DataError::Bad("no data left to read".into()));
        assert_eq!(r.data(&mut Text::default()), none);
        assert!(matches!(r.step(), Ok(Step::End(_))));
    }

    #[test]
    fn only_what_was_compressed_has_a_checksum() {
        let mut r = unpacked(tar(&[file("a", "1")]), Ok(ALONE));
        assert!(r.step().is_ok());
        let end = r.data(&mut Text::default()).unwrap();
        assert!(!end.unsummed);
    }

    #[test]
    fn where_the_target_takes_no_more_the_next_member_still_comes() {
        // autorewritten
        /// Takes the first piece of each file, and no hole.
        struct Full(usize);
        impl DataSink for Full {
            fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
                self.0 += buf.len();
                Err(SinkError::File("full".into()))
            }
            fn hole(&mut self, _: u64) -> Result<(), SinkError> {
                Err(SinkError::Stop("no hole".into()))
            }
        }
        let set = tar(&[
            file("a", &"x".repeat(150_000)),
            sparse(&map(&[(5, 1)]), 6, b"x"),
            sparse(&map(&[]), 6, b""),
            file("b", "1"),
        ]);
        let mut r = plain(set);
        let mut full = Full(0);
        assert!(r.step().is_ok());
        let file = DataError::Sink(SinkError::File("full".into()));
        assert_eq!(r.data(&mut full), Err(file));
        assert_eq!(full.0, 64 << 10);
        for _ in 0..2 {
            assert!(r.step().is_ok());
            let stop = DataError::Sink(SinkError::Stop("no hole".into()));
            assert_eq!(r.data(&mut full), Err(stop));
        }
        assert_eq!(told(r), ["file /b: 1", "end"]);
    }

    #[test]
    fn a_header_that_is_none_is_damage_where_it_begins() {
        let mut bad = file("b", "");
        bad[0] ^= 1;
        let set = tar(&[file("a", "1"), bad]);
        let last = "damage at 1024: not a tar header (its checksum is wrong)";
        assert_eq!(told(plain(set)), ["file /a: 1", last]);
        let text = b"not a tar at all".repeat(64);
        assert_eq!(told(plain(text)), ["damage at 0: not a tar header"]);
    }

    #[test]
    fn a_size_that_is_a_lie_costs_no_memory() {
        // autorewritten
        let most = b"\x80\0\0\0\x7f\xff\xff\xff\xff\xff\xff\xff";
        let huge = with(file("a", ""), 124, most);
        assert_eq!(
            told(plain(huge.clone())),
            [
                "file /a:  Bad(\"the archive ends within the file's data\")",
                "damage at 512: the archive ends within the file's data",
            ]
        );
        for kind in *b"xgLK" {
            let huge = with(huge.clone(), 156, &[kind]);
            let text = "9223372036854775807 bytes of records for one file";
            assert_eq!(told(plain(huge)), [format!("damage at 512: {text}")]);
        }
        let volume = with(huge, 156, b"V");
        let text = "the archive ends within a file's data";
        assert_eq!(told(plain(volume)), [format!("damage at 512: {text}")]);
    }

    // ---- The set file

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    #[test]
    fn a_set_that_is_not_compressed_says_how_far_its_file_is_read() {
        // autorewritten
        let set = tar(&[file("a", &"x".repeat(100_000)), file("b", "")]);
        let mut r = open(Arc::new(set.clone()), &Tools::default()).unwrap();
        let mut at = vec![r.offset()];
        while !matches!(r.step().unwrap(), Step::End(_)) {
            at.push(r.offset());
        }
        at.push(r.offset());
        // It is read 64 KiB at a time.
        let whole = set.len() as u64;
        assert_eq!(at, [9, 64 << 10, whole, whole]);
    }

    #[test]
    fn a_reader_of_any_other_input_says_how_far_the_archive_is_read() {
        let mut r = plain(tar(&[file("a", "1")]));
        assert_eq!(r.offset(), 0);
        assert!(r.step().is_ok());
        assert_eq!(r.offset(), 512);
        assert!(r.step().is_ok());
        assert_eq!(r.offset(), 2048);
    }

    #[test]
    fn what_a_set_is_packed_with_is_told_by_its_first_bytes() {
        // autorewritten
        let why = |set: &[u8]| {
            open(Arc::new(set.to_vec()), &Tools::default())
                .err()
                .unwrap()
        };
        for (set, text) in [
            (&b"BZh9"[..], "bzip2 isn't installed"),
            (b"\x89LZO\0\r\n\x1a\n", "lzop isn't installed"),
            (b"\xfd7zXZ\0", "xz isn't installed"),
        ] {
            let text = text.into();
            assert_eq!(why(set), SetDamage { offset: 0, text });
        }
        let set = gzip(&tar(&[file("a", "1")]));
        let r = open(Arc::new(set), &Tools::default()).unwrap();
        assert_eq!(told(r), ["file /a: 1", "end"]);
    }

    /// A set file with a bad place from the second number on.
    struct Worn(Vec<u8>, u64);

    impl Source for Worn {
        fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
            if pos >= self.1 {
                return bad_place();
            }
            let n = buf.len().min(usize::try_from(self.1 - pos).unwrap());
            self.0.read_at(&mut buf[..n], pos)
        }
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
    }

    #[test]
    fn a_set_whose_first_bytes_are_bad_is_not_opened() {
        let set = Arc::new(Worn(tar(&[]), 5));
        let text = "a bad place".into();
        let bad = open(set, &Tools::default()).err();
        assert_eq!(bad, Some(SetDamage { offset: 0, text }));
    }

    #[test]
    fn a_damaged_compressed_set_does_not_end_well() {
        // autorewritten
        let set = tar(&[file("a", "12345")]);
        let read = |packed: Vec<u8>| told(open(Arc::new(packed), &Tools::default()).unwrap());
        let good = gzip(&set);
        assert_eq!(read(good.clone()), ["file /a: 12345", "end"]);
        // Its CRC is only known to be wrong after every member.
        let mut bad = good.clone();
        let at = bad.len() - 7;
        bad[at] ^= 1;
        let crc = "damage at 1536: damaged gzip data (its CRC is wrong)";
        assert_eq!(read(bad), ["file /a: 12345", crc]);
        let cut = read(good[..600].to_vec()).pop().unwrap();
        assert!(cut.contains("too soon"), "{cut}");
    }

    // ---- star's own archives

    /// The names of a file list in the fixtures, as raw bytes.
    fn listed(list: &[u8]) -> Vec<Vec<u8>> {
        crate::lists::names(&mut &list[..]).unwrap()
    }

    #[test]
    fn stars_own_archive_gives_the_tree_it_was_made_of() {
        // autorewritten
        if no_bzip2() {
            return;
        }
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        let mut r = open(Arc::new(set.to_vec()), &tools()).unwrap();
        let mut got = Vec::new();
        loop {
            match r.step().unwrap() {
                Step::Entry(e) => {
                    let mut text = Text::default();
                    if e.kind == Kind::File {
                        let end = r.data(&mut text).unwrap();
                        assert!(e.size == Some(end.bytes) && !end.unsummed);
                    }
                    got.push((*e, text.0));
                }
                Step::Skipped { text, .. } => panic!("{text}"),
                Step::End(end) => {
                    assert_eq!(end, crate::set::SetEnd::default());
                    break;
                }
            }
        }
        assert_eq!(r.offset(), set.len() as u64);

        let names = listed(include_bytes!("../tests/fixtures/star/tree.list"));
        let found: Vec<_> = got.iter().map(|(e, _)| e.path.show()).collect();
        let listed: Vec<_> = names.iter().map(|n| show(n)).collect();
        assert_eq!(found, listed);

        let get = |name: &str| {
            let path = format!("/mnt/t/s/{name}");
            let one = got.iter().find(|(e, _)| e.path.show() == path);
            one.unwrap_or_else(|| panic!("no {path}"))
        };
        let data = |name: &str| &get(name).1[..];
        let kind = |name: &str| &get(name).0.kind;
        let at = |sec, nsec| Time { sec, nsec };

        let e = &get("small").0;
        assert_eq!((e.uid, e.gid, e.mode), (1, 4, 0o2755));
        let when = at(1_580_702_706, 123_456_789);
        assert_eq!((e.mtime, e.atime), (when, Some(when)));
        assert_eq!(get("old").0.mtime, at(-2, 500_000_000));
        assert_eq!(data("small"), "hello\\012");
        assert_eq!(data("café"), "x\\012");
        assert_eq!(data("bad\\377x"), "y\\012");
        assert_eq!(data("long-hard"), "long\\012");

        assert_eq!(data("all-hole"), "<5000000>");
        assert_eq!(data("no-end-hole"), "<65536>12345");
        let both = data("hole-both");
        assert!(both.starts_with("<299008>data\\000") && both.ends_with("\\000<745472>"));
        let regions = data("regions");
        assert_eq!(regions.matches('<').count(), 49);
        assert!((0..50).all(|i| regions.contains(&format!("r{i:02}"))));

        let d = "d".repeat(60);
        assert_eq!(data(&format!("{d}/{d}/file")), "split\\012");
        let target = format!("/{d}/{d}/{d}").into_bytes();
        assert_eq!(kind("long-link"), &Kind::Symlink { target });
        for (name, first) in [
            (&"n".repeat(150)[..], "long-hard"),
            ("h2", "h1"),
            ("l2", "l1"),
        ] {
            let (link, first) = (&get(name).0, &get(first).0);
            let to = first.path.clone();
            assert_eq!(link.kind, Kind::HardLink { to });
            assert_eq!(link.file, first.file);
        }
        assert_eq!(kind("fifo"), &Kind::Fifo);

        let mut xattrs = get("attrs").0.xattrs.clone();
        xattrs.sort();
        // `a=b` with value `q` can't be told from this.
        let want = [
            ("user.a", "b=q"),
            ("user.empty", ""),
            ("user.nl", "\n\0=\n"),
        ];
        assert_eq!(xattrs, want.map(|(n, v)| (n.into(), v.into())));

        let e = &get("acl").0;
        let (daemon, number) = (&e.acl_access[1], &e.acl_access[2]);
        assert_eq!((e.acl_access.len(), e.acl_default.len()), (7, 0));
        assert_eq!(daemon.who.as_deref(), Some(&b"daemon"[..]));
        assert_eq!((daemon.hint, daemon.perm), (Some(1), 7));
        assert_eq!((number.hint, number.tag), (None, AclTag::User));
        let e = &get("dir").0;
        assert_eq!((e.acl_access.len(), e.acl_default.len()), (0, 6));
    }

    /// Of a real set of Rocky Linux 10.
    #[test]
    fn star_stores_the_root_as_a_directory_with_a_name() {
        let set = include_bytes!("../tests/fixtures/star/root.star.none");
        let got = entries(set.to_vec());
        let e = &got[0];
        assert!(e.path.is_root() && e.kind == Kind::Dir && got.len() == 2);
        assert_eq!((e.uid, e.gid, e.mode), (0, 0, 0o555));
        assert_eq!((e.mtime.sec, e.mtime.nsec), (1_793_957_231, 8_579_949));
        let label = b"system_u:object_r:root_t:s0\0".to_vec();
        assert_eq!(e.xattrs, [(b"security.selinux".to_vec(), label)]);
    }

    #[test]
    fn a_member_without_a_name_is_not_the_root() {
        for kind in *b"05" {
            let set = tar(&[member(kind, b"", b"")]);
            assert_eq!(told(plain(set)), ["BadName : an empty name", "end"]);
        }
    }

    /// Made in the C locale: a small tree with names that aren't ASCII.
    fn c_locale() -> Vec<u8> {
        include_bytes!("../tests/fixtures/star/c-locale.star.none").to_vec()
    }

    #[test]
    fn names_the_c_locale_cut_come_back_from_the_header_or_the_list() {
        let names = listed(include_bytes!("../tests/fixtures/star/c-locale.list"));
        let want: Vec<_> = names.iter().map(|n| show(n)).collect();
        let r = plain(c_locale()).with_names(Box::new(move || Ok(names)));
        let (lines, got) = told_with_entries(r);
        let found: Vec<_> = got.iter().map(|e| e.path.show()).collect();
        assert_eq!(found, want);
        assert_eq!(lines.len(), want.len() + 1);
    }

    #[test]
    fn a_cut_name_without_a_list_is_said_to_be_one_where_it_shows() {
        let (lines, got) = told_with_entries(plain(c_locale()));
        let skipped: Vec<_> = lines.iter().filter(|l| l.starts_with("BadName")).collect();
        assert_eq!((got.len(), skipped.len()), (5, 1));
        assert!(skipped[0].starts_with("BadName /mnt/t/s/é-nn"));
        assert!(skipped[0].ends_with(&format!(": {NOT_WHOLE}")));
        assert_eq!(lines.last().unwrap(), "end");
    }

    // ---- What a header says

    #[test]
    fn an_entry_has_its_headers_numbers() {
        let b = with(file("a", "1"), 100, b"0106755 0000033 0000044 ");
        let e = &entries(tar(&[with(b, 136, b"00000000100 ")]))[0];
        // The mode without the file's type, which some tars leave in it.
        assert_eq!((e.mode, e.uid, e.gid), (0o6755, 0o33, 0o44));
        assert_eq!(e.mtime, Time { sec: 64, nsec: 0 });
        assert_eq!((e.atime, e.size), (None, Some(1)));
        assert!(e.xattrs.is_empty() && e.acl_access.is_empty() && e.acl_default.is_empty());
    }

    #[test]
    fn something_else_in_a_numbers_place_is_damage() {
        // autorewritten
        let text = "damage at 0: a tar header with something else in a number's place";
        let odd = |kind, at| told(plain(tar(&[with(member(kind, b"a", b""), at, b"x")])));
        for at in [100, 108, 116, 124, 136] {
            assert_eq!(odd(b'0', at), [text], "at {at}");
        }
        for at in [329, 337] {
            assert_eq!(odd(b'3', at), [text], "at {at}");
            assert_eq!(odd(b'4', at), [text], "at {at}");
            // Only a device has numbers there.
            assert_eq!(odd(b'0', at), ["file /a: ", "end"], "at {at}");
        }
        assert_eq!(odd(b'S', 452), [text]);
        // Owners have 32 bits, and sizes no sign.
        let set = |at, n: &[u8]| told(plain(tar(&[with(file("a", ""), at, n)])));
        assert_eq!(set(108, b"\x80\0\0\x01\0\0\0\0"), [text]);
        assert_eq!(set(124, &[0xff; 12]), [text]);
        assert_eq!(set(136, &[0xff; 12]), ["file /a: ", "end"]);
    }

    /// The sum field holds the sum of all bytes, itself as spaces.
    fn with_sum(b: &[u8], sum: i64) -> Result<(), &'static str> {
        let mut b: [u8; BLOCK] = b[..BLOCK].try_into().unwrap();
        b[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        header(&b).map(|_| ())
    }

    #[test]
    fn a_checksum_of_signed_bytes_is_right_too() {
        // autorewritten
        let b = file("\u{e9}", "");
        let sum = number(&b[148..156]).unwrap();
        let wrong = Err("not a tar header (its checksum is wrong)");
        assert_eq!(with_sum(&b, sum), Ok(()));
        // Two bytes over 127, as old tars added them.
        assert_eq!(with_sum(&b, sum - 512), Ok(()));
        for off in [-513, -511, -256, -1, 1, 512] {
            assert_eq!(with_sum(&b, sum + off), wrong, "{off}");
        }
        let mut b: [u8; BLOCK] = b[..BLOCK].try_into().unwrap();
        b[148] = b'x';
        assert_eq!(header(&b).err(), Some("not a tar header"));
        // What is in the sum's own place doesn't count, not even with a sign.
        b[148..156].copy_from_slice(&[0x80, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(header(&b).err(), Some("not a tar header"));
    }

    #[test]
    fn the_prefix_comes_before_the_name() {
        let b = with(file("name", ""), 345, b"some/where");
        assert_eq!(first(plain(tar(&[b]))), "file /some/where/name: ");
    }

    #[test]
    fn the_prefix_ends_before_stars_times() {
        let b = with(file("name", ""), 345, &[b'p'; 130]);
        let b = with(b, 476, b"13614104262 13614104262 ");
        let path = format!("/{}/name", "p".repeat(130));
        assert_eq!(first(plain(tar(&[b]))), format!("file {path}: "));
    }

    #[test]
    fn the_prefix_of_posix_has_155_bytes() {
        let b = with(file("name", ""), 345, &[b'p'; 155]);
        let b = with(b, 500, b"not its part");
        let path = format!("/{}/name", "p".repeat(155));
        assert_eq!(first(plain(tar(&[b]))), format!("file {path}: "));
    }

    #[test]
    fn only_a_posix_header_has_a_prefix() {
        for magic in [&b"ustar  \0"[..], b"\0\0\0\0\0\0\0\0"] {
            let b = with(file("name", ""), 257, magic);
            let b = with(b, 345, b"prefix");
            assert_eq!(first(plain(tar(&[b]))), "file /name: ");
        }
    }

    #[test]
    fn a_header_tells_which_names_may_be_cut() {
        // autorewritten
        let whole = |b: Vec<u8>| {
            let h = header(b[..BLOCK].try_into().unwrap()).ok().unwrap();
            (h.whole, h.link_whole)
        };
        let long = [b'n'; 100];
        assert_eq!(whole(link(b'2', &long[1..], &long[1..])), (true, true));
        assert_eq!(whole(link(b'2', &long, &long)), (false, false));
        // With a prefix it is star that split it, so that it fits.
        let split = with(member(b'0', &long, b""), 345, b"p");
        assert_eq!(whole(split), (true, true));
    }

    #[test]
    fn numbers_are_read_in_every_form_star_writes() {
        // autorewritten
        assert_eq!(number(b"0000644 "), Some(0o644));
        assert_eq!(number(b"  12\0\0\0\0"), Some(0o12));
        assert_eq!(number(b"12 \0 \0"), Some(0o12));
        assert_eq!(number(b"77777777"), Some(0o77_777_777));
        assert_eq!(number(&[0; 8]), Some(0));
        assert_eq!(number(b"        "), Some(0));
        assert_eq!(number(b""), None);
        for odd in [&b"0008 "[..], b"12 3", b"12\x003", b"-1 ", b"/", b"x"] {
            assert_eq!(number(odd), None, "{}", show(odd));
        }
        // Binary, of 8 bytes.
        assert_eq!(number(b"\x80\0\0\0\xff\xff\xff\xff"), Some(0xffff_ffff));
        assert_eq!(number(b"\x81\0\0\0\0\0\0\x02"), Some((1 << 56) + 2));
        // Of 12, with the sign over 8 bytes or over all.
        let low = b"\xff\xff\xff\xff\xff\xff\xff\xfe";
        assert_eq!(number(&[b"\x80\0\0\0", &low[..]].concat()), Some(-2));
        assert_eq!(number(&[b"\xff\xff\xff\xff", &low[..]].concat()), Some(-2));
        assert_eq!(number(b"\x80\0\0\0\0\0\0\x02\0\0\0\0"), Some(2 << 32));
        for high in [
            b"\x80\x01\0\0",
            b"\x80\0\0\x01",
            b"\xff\xff\xff\0",
            b"\xff\0\0\0",
        ] {
            assert_eq!(number(&[high, &low[..]].concat()), None);
        }
        for high in [b"\x81\0\0\0", b"\xfe\xff\xff\xff", b"\x80\xff\xff\xff"] {
            assert_eq!(number(&[high, &low[..]].concat()), None);
        }
    }

    #[test]
    fn sizes_have_no_sign_and_come_in_whole_blocks() {
        assert_eq!(unsigned(b"0000012 "), Some(10));
        assert_eq!(unsigned(&[0xff; 12]), None);
        assert_eq!(unsigned(b"x"), None);
        assert_eq!([0, 1, 512, 513].map(padded), [0, 512, 512, 1024].map(Some));
        assert_eq!(padded(u64::MAX), None);
        assert_eq!(until_nul(b"ab\0c\0"), b"ab");
        assert_eq!(until_nul(b"ab"), b"ab");
        assert_eq!(until_nul(b"\0ab"), b"");
    }

    // ---- What the records say

    /// The records B as the next member's.
    fn read_records(b: &[u8]) -> Result<Pax, String> {
        let mut r = plain(Vec::new());
        r.pax_records(b, false).map(|()| r.pax)
    }

    #[test]
    fn records_win_over_the_header() {
        // autorewritten
        let records: [(&str, &[u8]); 8] = [
            ("path", b"/long/name"),
            ("size", b"3"),
            ("uid", b"3000000"),
            ("gid", b"4294967295"),
            ("mtime", b"5.25"),
            ("atime", b"-7.5"),
            ("SCHILY.xattr.user.x", b"1\n=2\0"),
            ("SCHILY.xattr.user.empty", b""),
        ];
        let e = entry(&records, with(file("short", "123"), 124, &octal(400)));
        assert_eq!((e.path.show(), e.size), ("/long/name".into(), Some(3)));
        assert_eq!((e.uid, e.gid), (3_000_000, u32::MAX));
        let (sec, nsec) = (5, 250_000_000);
        assert_eq!(e.mtime, Time { sec, nsec });
        let (sec, nsec) = (-7, 500_000_000);
        assert_eq!(e.atime, Some(Time { sec, nsec }));
        let want = [("user.x", "1\n=2\0"), ("user.empty", "")];
        assert_eq!(e.xattrs, want.map(|(n, v)| (n.into(), v.into())));

        let e = entry(
            &[("SCHILY.devmajor", b"259"), ("SCHILY.devminor", b"70000")],
            member(b'4', b"d", b""),
        );
        let (major, minor) = (259, 70_000);
        assert_eq!(e.kind, Kind::Block { major, minor });
    }

    #[test]
    fn records_are_only_for_one_member() {
        let set = tar(&[
            pax(&[("uid", b"7"), ("SCHILY.xattr.user.x", b"1")]),
            file("a", ""),
            file("b", ""),
        ]);
        let got = entries(set);
        assert_eq!((got[0].uid, got[0].xattrs.len()), (7, 1));
        assert_eq!((got[1].uid, got[1].xattrs.len()), (1, 0));
    }

    #[test]
    fn several_headers_of_records_add_up_and_an_empty_value_takes_back() {
        // autorewritten
        let big_x = with(pax(&[("gid", b"8")]), 156, b"X");
        let set = tar(&[
            pax(&[("uid", b"7"), ("mtime", b"5"), ("size", b"9")]),
            big_x,
            pax(&[("uid", b""), ("mtime", b""), ("size", b"")]),
            file("a", "1"),
        ]);
        let e = &entries(set)[0];
        assert_eq!((e.uid, e.gid, e.mtime.sec, e.size), (1, 8, 10, Some(1)));
        let twice = [
            record("SCHILY.acl.access", b"x"),
            record("SCHILY.acl.access", b""),
        ];
        let access = read_records(&twice.concat()).ok().unwrap().access;
        assert_eq!(access.unwrap_or_default(), b"");
    }

    #[test]
    fn records_that_make_no_sense_are_damage() {
        // autorewritten
        for bad in [
            &b"5 a=b\n"[..],
            b"7 a=b\n",
            b"99999999999999999999999 a=b\n",
            b"6 a=bx",
            b"5 ab\n",
            b"0 a=b\n",
            b"1 a=b\n",
            b"2 a=b\n",
            b" a=b\n",
            b"+6 a=b\n",
            b"6\ta=b\n",
            b"x",
            b"6 a=b\n\0",
            b"00000000000000000025 a=b\n",
        ] {
            let why = read_records(bad).err();
            assert_eq!(why.as_deref(), Some("a file's records make no sense"));
        }
        assert!(read_records(b"0000000000000000024 a=b\n").is_ok());
        assert!(read_records(b"5 =b\n").is_ok());
        let set = tar(&[file("a", ""), member(b'x', b"p", b"x"), file("b", "")]);
        let text = "damage at 512: a file's records make no sense";
        assert_eq!(told(plain(set)), ["file /a: ", text]);
    }

    #[test]
    fn a_value_that_makes_no_sense_is_damage() {
        // autorewritten
        let big = "9223372036854775808";
        let wide = "4294967296";
        for (key, bad) in [
            ("size", ["-1", "x", big]),
            ("SCHILY.realsize", ["+1", "1 ", big]),
            ("uid", ["-1", "x", wide]),
            ("gid", ["-1", "x", wide]),
            ("SCHILY.devmajor", ["-1", "x", wide]),
            ("SCHILY.devminor", ["-1", "x", wide]),
            ("mtime", ["1.x", "-", ".5"]),
            ("atime", ["1.x", "-", ".5"]),
        ] {
            for value in bad {
                let why = read_records(&record(key, value.as_bytes())).err();
                let text = format!("a \"{key}\" record that makes no sense");
                assert_eq!(why, Some(text), "{value}");
            }
        }
        let most = read_records(&record("size", b"9223372036854775807"));
        assert_eq!(most.ok().unwrap().size, Some(i64::MAX as u64));
    }

    #[test]
    fn times_are_the_kernels_two_numbers() {
        // autorewritten
        let t = |s: &str| time(s.as_bytes()).map(|t| (t.sec, t.nsec));
        assert_eq!(t("12"), Some((12, 0)));
        assert_eq!(t("12."), Some((12, 0)));
        assert_eq!(t("12.5"), Some((12, 500_000_000)));
        assert_eq!(t("12.123456789"), Some((12, 123_456_789)));
        assert_eq!(t("-2.500000000"), Some((-2, 500_000_000)));
        assert_eq!(t("1.0000000019"), Some((1, 1)));
        assert_eq!(t("9223372036854775807"), Some((i64::MAX, 0)));
        for bad in [
            "",
            "-",
            "--1",
            "+1",
            "1.x",
            "1.0000000001x",
            "1.2.3",
            "1 ",
            ".5",
            "9223372036854775808",
            "99999999999999999999",
        ] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_member_can_have_16_mib_of_records_and_no_more() {
        // autorewritten
        let most = usize::try_from(PAX_MAX).unwrap();
        assert_eq!(most, 16 << 20);
        // A record of LEN bytes in all.
        let long = |len: usize| {
            let key = "SCHILY.xattr.user.x";
            let others = len.to_string().len() + key.len() + 3;
            record(key, &vec![b'x'; len - others])
        };
        let records = |b: &[u8]| member(b'x', b"p", b);
        let one = tar(&[records(&long(most)), file("a", "")]);
        assert_eq!(entries(one)[0].xattrs.len(), 1);
        let one = tar(&[records(&long(most + 1)), file("a", "")]);
        let text = "damage at 512: 16777217 bytes of records for one file";
        assert_eq!(told(plain(one)), [text]);

        let half = records(&long(most / 2));
        let two = tar(&[half.clone(), half.clone(), file("a", "")]);
        assert_eq!(entries(two)[0].xattrs.len(), 2);
        let three = tar(&[half.clone(), half, records(&long(100)), file("a", "")]);
        let at = 3 * BLOCK + most + BLOCK;
        let text = format!("damage at {at}: too many records for one file");
        assert_eq!(told(plain(three)), [text]);
    }

    #[test]
    fn a_long_name_can_be_a_member_of_its_own() {
        // autorewritten
        let l = "l".repeat(200);
        let long =
            |kind, name: &str| member(kind, b"././@LongLink", format!("{name}\0junk").as_bytes());
        let set = tar(&[
            long(b'L', &l),
            pax(&[("path", b"other")]),
            file("short", "1"),
            long(b'K', &l),
            pax(&[("linkpath", b"other")]),
            link(b'2', b"s", b"short"),
            long(b'K', &l),
            link(b'1', b"h", b"short"),
        ]);
        let want = [
            format!("file /{l}: 1"),
            format!("symlink /s -> {l}"),
            format!("link /h = /{l}"),
            "end".into(),
        ];
        assert_eq!(told(plain(set)), want);
    }

    #[test]
    fn records_nobody_knows_are_noted_once_each() {
        // autorewritten
        let long = "k".repeat(101);
        let set = tar(&[
            pax(&[("SCHILY.fflags", b"immutable"), (&long, b"1")]),
            file("a", ""),
            pax(&[("SCHILY.fflags", b"immutable"), ("a\nb", b"")]),
            file("b", ""),
        ]);
        let note = |key: &str| {
            format!("note: the archive has \"{key}\" records, which bko-mondo doesn't use")
        };
        let notes = [note("SCHILY.fflags"), note("a\\012b"), note(&long[1..])];
        assert_eq!(told(plain(set))[2..5], notes);
    }

    #[test]
    fn records_that_say_nothing_a_restore_needs_are_passed_over() {
        // autorewritten
        let known = [
            "ctime",
            "uname",
            "gname",
            "comment",
            "charset",
            "hdrcharset",
            "SCHILY.dev",
            "SCHILY.ino",
            "SCHILY.nlink",
            "SCHILY.filetype",
            "SCHILY.tarfiletype",
            "SCHILY.devminorbits",
            "SCHILY.acl.type",
        ];
        let records = known.map(|key| (key, &b"1"[..]));
        let set = tar(&[pax(&records), file("a", "")]);
        assert_eq!(told(plain(set)), ["file /a: ", "end"]);
    }

    #[test]
    fn records_for_the_whole_archive_change_no_member() {
        // autorewritten
        let global = |records| with(pax(records), 156, b"g");
        let set = tar(&[
            global(&[
                ("SCHILY.release", b"star 1.6"),
                ("SCHILY.archtype", b"exustar"),
                ("SCHILY.volhdr.dumptype", b"full"),
                ("SCHILY.devminorbits", b"20"),
                ("hdrcharset", b"BINARY"),
                ("comment", b"hi"),
            ]),
            file("a", ""),
            global(&[("uid", b"7"), ("SCHILY.volhdr", b"")]),
            file("b", ""),
        ]);
        let (lines, got) = told_with_entries(plain(set));
        assert_eq!(got[1].uid, 1);
        let note = |key: &str| {
            format!("note: the archive has \"{key}\" records, which bko-mondo doesn't use")
        };
        assert_eq!(
            lines[2..],
            [note("SCHILY.volhdr"), note("uid"), "end".into()]
        );
    }

    #[test]
    fn no_more_than_100_unknown_records_are_noted() {
        for (n, noted) in [(99, 99), (100, 100), (101, 100)] {
            let keys: Vec<_> = (0..n).map(|i| format!("odd.{i:03}")).collect();
            let records: Vec<_> = keys.iter().map(|k| (&k[..], &b"1"[..])).collect();
            let lines = told(plain(tar(&[pax(&records), file("a", "")])));
            assert_eq!(lines.len(), 1 + noted + 1);
        }
    }

    #[test]
    fn an_acl_is_read_entry_by_entry() {
        // autorewritten
        let e = entry(
            &[
                (
                    "SCHILY.acl.access",
                    b"user::rw-,,user:web1:r--:3000,mask::r--,",
                ),
                ("SCHILY.acl.default", b"other::--x"),
            ],
            file("a", ""),
        );
        let tags = |acl: &[crate::entry::AclEntry]| acl.iter().map(|e| e.tag).collect::<Vec<_>>();
        assert_eq!(
            tags(&e.acl_access),
            [AclTag::UserObj, AclTag::User, AclTag::Mask]
        );
        assert_eq!(e.acl_access[1].hint, Some(3000));
        assert_eq!(tags(&e.acl_default), [AclTag::Other]);
    }

    #[test]
    fn an_acl_that_cannot_be_read_is_reported_and_the_file_still_comes() {
        // autorewritten
        let set = tar(&[
            pax(&[
                ("SCHILY.acl.access", b"user::rw-,what"),
                ("SCHILY.acl.default", b"why"),
                ("SCHILY.acl.ace", b"x"),
            ]),
            file("a", "1"),
            pax(&[("SCHILY.acl.ace", b"")]),
            file("b", "2"),
        ]);
        assert_eq!(
            told(plain(set)),
            [
                "Acl a: its ACL in the archive makes no sense: \"what\" isn't an ACL entry",
                "Acl a: its default ACL in the archive makes no sense: \"why\" isn't an ACL entry",
                "Acl a: an NFSv4 ACL, which Linux can't set",
                "file /a: 1",
                "file /b: 2",
                "end",
            ]
        );
    }

    // ---- Members that give no file, and links

    #[test]
    fn members_that_give_no_file_are_named_and_passed_over() {
        // autorewritten
        let set = tar(&[
            member(b'V', b"volume", b"with data"),
            member(b'M', b"other", b"part of a file"),
            member(b'\x01', b"odd", b""),
            file("../up", "data"),
            pax(&[("path", b"/x/../y")]),
            file("record", ""),
            pax(&[("GNU.sparse.major", b"1")]),
            file("gnu", "data"),
            file("a", "1"),
        ]);
        let up = "a name with a \"..\" component";
        assert_eq!(
            told(plain(set)),
            [
                "Unsupported other: a member of an unknown type (\"M\")",
                "Unsupported odd: a member of an unknown type (\"\\001\")",
                &format!("BadName ../up: {up}"),
                &format!("BadName /x/../y: {up}"),
                "Unsupported gnu: a sparse file of GNU tar's kind, which star doesn't make",
                "file /a: 1",
                "end",
            ]
        );
    }

    #[test]
    fn only_a_file_and_a_hard_link_have_data_behind_them() {
        // autorewritten
        // star writes a size there that means nothing.
        let sized = |kind, target| with(link(kind, b"m", target), 124, &octal(5000));
        for (kind, target) in [
            (b'2', &b"t"[..]),
            (b'3', b""),
            (b'4', b""),
            (b'5', b""),
            (b'6', b""),
        ] {
            let set = tar(&[sized(kind, target), file("a", "1")]);
            assert_eq!(told(plain(set))[1..], ["file /a: 1", "end"]);
        }
        let hard = with(member(b'1', b"m", b"its data"), 157, b"a");
        let set = tar(&[file("a", "1"), hard, file("b", "2")]);
        let want = ["file /a: 1", "link /m = /a", "file /b: 2", "end"];
        assert_eq!(told(plain(set)), want);
    }

    #[test]
    fn a_symbolic_link_needs_a_target_that_linux_takes() {
        // autorewritten
        let to = |target: &[u8]| {
            let set = tar(&[pax(&[("linkpath", target)]), link(b'2', b"l", b"short")]);
            first(plain(set))
        };
        let bad = "BadName l: a symbolic link with an impossible target";
        assert_eq!(to(b""), bad);
        assert_eq!(to(b"a\0b"), bad);
        assert_eq!(to(&[b't'; 4096]), bad);
        let longest = "t".repeat(4095);
        assert_eq!(to(longest.as_bytes()), format!("symlink /l -> {longest}"));
        assert_eq!(first(plain(tar(&[link(b'2', b"l", b"")]))), bad);
    }

    #[test]
    fn a_hard_link_is_the_same_file_as_its_target() {
        // autorewritten
        let set = tar(&[
            file("a", "1"),
            file("b", "2"),
            link(b'1', b"c", b"b"),
            link(b'1', b"d", b"c"),
            member(b'6', b"p", b""),
        ]);
        let numbers: Vec<_> = entries(set).iter().map(|e| e.file.unwrap()).collect();
        assert_eq!(numbers, [1, 2, 2, 2, 3]);
    }

    #[test]
    fn a_hard_link_without_its_file_is_not_made() {
        // autorewritten
        let set = tar(&[
            link(b'1', b"l", b"gone"),
            member(b'M', b"odd", b""),
            link(b'1', b"m", b"odd"),
            link(b'1', b"n", b"l"),
            link(b'1', b"o", b"../up"),
            // Of another time, so it is another file.
            dated(b'0', b"a", b"", 11),
            link(b'1', b"p", b"a"),
            pax(&[("mtime", b"11")]),
            link(b'1', b"q", b"a"),
        ]);
        let none = "and the set has no file of that name before it with its owner, mode and time";
        assert_eq!(
            told(plain(set)),
            [
                &format!("LinkTarget l: a hard link to /gone, {none}"),
                "Unsupported odd: a member of an unknown type (\"M\")",
                "LinkTarget m: a hard link to /odd, which can't be made",
                "LinkTarget n: a hard link to /l, which can't be made",
                "BadName o: a hard link to a name with a \"..\" component",
                "file /a: ",
                &format!("LinkTarget p: a hard link to /a, {none}"),
                "link /q = /a",
                "end",
            ]
        );
    }

    /// Whether two names are one file only star's own link says, not the numbers it
    /// stores: a file in a snapshot of btrfs has the inode number of the one it is of.
    #[test]
    fn two_files_with_one_inode_number_are_two() {
        // autorewritten
        let of = |dev: &[u8]| {
            let (ino, nlink) = (("SCHILY.ino", &b"300"[..]), ("SCHILY.nlink", &b"2"[..]));
            pax(&[("SCHILY.dev", dev), ino, nlink])
        };
        let set = tar(&[
            of(b"45"),
            file("usr/a", "data"),
            of(b"49"),
            file("snap/usr/a", "data"),
        ]);
        let (lines, got) = told_with_entries(plain(set));
        assert_eq!(
            lines,
            ["file /usr/a: data", "file /snap/usr/a: data", "end"]
        );
        assert_ne!(got[0].file, got[1].file);
    }

    // ---- Sparse files

    /// What is said of the sparse file S; the one after it always comes.
    fn told_sparse(s: Vec<u8>) -> String {
        let mut lines = told(plain(tar(&[s, file("after", "x")])));
        assert_eq!(lines[1..], ["file /after: x", "end"]);
        lines.swap_remove(0)
    }

    #[test]
    fn a_sparse_file_is_its_regions_and_the_holes_between_them() {
        // autorewritten
        let told = |regions: &[(u64, u64)], real, data: &[u8]| {
            told_sparse(sparse(&map(regions), real, data))
        };
        assert_eq!(
            told(&[(0, 3), (10, 2)], 20, b"abcde"),
            "file /s: abc<7>de<8>"
        );
        assert_eq!(told(&[(4, 3), (7, 2)], 9, b"abcde"), "file /s: <4>abcde");
        // star marks a hole at the end with an empty region.
        assert_eq!(told(&[(0, 1), (20, 0)], 20, b"a"), "file /s: a<19>");
        assert_eq!(told(&[], 20, b""), "file /s: <20>");
        assert_eq!(told(&[], 0, b""), "file /s: ");
    }

    #[test]
    fn a_map_can_take_several_blocks() {
        let regions: Vec<_> = (0..22).map(|i| (2 * i, 1)).collect();
        let maps = [map_and_more(&regions[..21]), map(&regions[21..])].concat();
        let data = "abcdefghijklmnopqrstuv";
        let apart: Vec<_> = data.chars().map(String::from).collect();
        let want = format!("file /s: {}", apart.join("<1>"));
        assert_eq!(told_sparse(sparse(&maps, 43, data.as_bytes())), want);
    }

    #[test]
    fn an_entry_of_zeros_ends_a_map() {
        // autorewritten
        let one = map(&[(0, 1), (0, 0), (5, 1)]);
        assert_eq!(told_sparse(sparse(&one, 9, b"a")), "file /s: a<8>");
        let two = [map_and_more(&[(0, 1), (0, 0)]), map(&[(5, 1)])].concat();
        assert_eq!(told_sparse(sparse(&two, 9, b"a")), "file /s: a<8>");
        // What follows in its block isn't looked at, but the next block is.
        let mut odd = two;
        odd[48] = b'x';
        assert_eq!(told_sparse(sparse(&odd, 9, b"a")), "file /s: a<8>");
        odd[BLOCK] = b'x';
        let text = "has something else in a number's place";
        let bad = format!("DataDamaged s: a sparse file whose map {text}");
        assert_eq!(told_sparse(sparse(&odd, 9, b"a")), bad);
    }

    #[test]
    fn a_sparse_map_that_does_not_fit_costs_only_its_file() {
        // autorewritten
        let bad = |s: Vec<u8>, why: &str| {
            let text = format!("DataDamaged s: a sparse file whose map {why}");
            assert_eq!(told_sparse(s), text);
        };
        let nonsense = "makes no sense";
        bad(sparse(&map(&[(10, 2), (0, 3)]), 20, b"abcde"), nonsense);
        bad(sparse(&map(&[(0, 3), (2, 2)]), 20, b"abcde"), nonsense);
        bad(sparse(&map(&[(0, 3), (19, 2)]), 20, b"abcde"), nonsense);
        let mut far = map(&[(0, 3), (0, 2)]);
        far[24..36].copy_from_slice(b"\x80\0\0\0\x7f\xff\xff\xff\xff\xff\xff\xff");
        bad(sparse(&far, 20, b"abcde"), nonsense);

        let amount = "doesn't fit its data";
        bad(sparse(&map(&[(0, 600)]), 600, b"abcde"), amount);
        bad(sparse(&map(&[(0, 3)]), 20, &[b'x'; 600]), amount);
        bad(sparse(&map(&[(0, 3)]), 20, b""), amount);

        let long = "is longer than its data";
        bad(sparse(&map_and_more(&[(0, 0)]), 20, b""), long);
        bad(sparse(b"", 20, b""), long);

        let odd = "has something else in a number's place";
        for at in [0, 12, 24 * 20, 24 * 20 + 12] {
            let mut m = map(&[(1, 0); 21]);
            m[at] = b'x';
            bad(sparse(&m, 20, b""), odd);
        }
    }

    #[test]
    fn a_sparse_files_length_can_come_from_its_records() {
        let records = pax(&[("SCHILY.realsize", b"7")]);
        let set = tar(&[records, sparse(&map(&[(0, 1)]), 99, b"a")]);
        assert_eq!(first(plain(set)), "file /s: a<6>");
    }

    #[test]
    fn a_sparse_file_of_another_tar_is_damage() {
        // autorewritten
        let good = sparse(&map(&[(0, 1)]), 9, b"a");
        let text = "damage at 512: a sparse file of a kind Mondo's star doesn't make";
        let gnu = with(good.clone(), 257, b"ustar  \0");
        assert_eq!(told(plain(tar(&[gnu]))), [text]);
        // Where a map can begin in the header, or its times would be.
        for at in [345, 355, 451] {
            let odd = with(good.clone(), at, b"1");
            assert_eq!(told(plain(tar(&[odd]))), [text], "at {at}");
        }
        let other = with(good, 346, b"123456789");
        assert_eq!(told(plain(tar(&[other])))[0], "file /s: a<8>");
        // Its length in the header isn't looked at first.
        let gnu = with(sparse(&map(&[]), 0, b""), 257, b"ustar  \0");
        assert_eq!(told(plain(tar(&[with(gnu, 452, b"x")]))), [text]);
    }

    #[test]
    fn a_map_has_at_most_4194304_entries() {
        // autorewritten
        /// The same block over and over.
        struct Same(Vec<u8>, usize);
        impl Read for Same {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = (&self.0[self.1..]).read(buf)?;
                self.1 = (self.1 + n) % self.0.len();
                Ok(n)
            }
        }
        assert_eq!(MAP_MAX, 4 << 20);
        // An empty region at 1, in binary, which is read faster.
        let entry = b"\x80\0\0\0\0\0\0\0\0\0\0\x01\x80\0\0\0\0\0\0\0\0\0\0\0";
        let block = |entries: usize, more: u8| {
            let mut b = entry.repeat(entries);
            b.resize(BLOCK, 0);
            b[504] = more;
            b
        };
        let full = MAP_MAX / 21;
        let size = octal(((full + 1) * BLOCK) as u64);
        let head = with(sparse(b"", 1, b""), 124, &size);
        let blocks = Same(block(21, b'1'), 0).take((full * BLOCK) as u64);
        let rest = tar(&[block(MAP_MAX % 21 + 1, 0)]);
        let input = Cursor::new(head).chain(blocks).chain(Cursor::new(rest));
        let text = "Unsupported s: a sparse file in more than 4194304 pieces";
        let r = Reader::new(Input::Plain(Box::new(input)));
        assert_eq!(told(r), [text, "end"]);
    }

    // ---- Names that star stored badly

    const NOT_WHOLE: &str = "star didn't store its name whole, and the file list doesn't tell";
    const SEVERAL: &str = "star may have cut its name, and several in the file list fit";

    /// The path of a file whose NAME is cut in the header, and which is RECORD in the records,
    /// with LIST to look it up in; or why there is none.
    fn looked_up(name: &[u8], record: &[u8], list: &[&[u8]]) -> Result<Vec<u8>, String> {
        looked_up_after(Vec::new(), name, record, list)
    }

    /// The same, after another member.
    fn looked_up_after(
        before: Vec<u8>,
        name: &[u8],
        record: &[u8],
        list: &[&[u8]],
    ) -> Result<Vec<u8>, String> {
        // autorewritten
        let this = member(b'0', &name[..100], b"");
        let set = tar(&[before, pax(&[("path", record)]), this]);
        let list: Vec<_> = list.iter().map(|l| l.to_vec()).collect();
        let r = plain(set).with_names(Box::new(|| Ok(list)));
        let (mut lines, mut entries) = told_with_entries(r);
        assert_eq!(lines.pop().unwrap(), "end");
        let last = lines.pop().unwrap();
        match last.strip_prefix("BadName ") {
            Some(bad) => Err(bad.rsplit(": ").next().unwrap().into()),
            None => Ok(entries.pop().unwrap().path.bytes().to_vec()),
        }
    }

    /// N, long enough to be cut, with TAIL.
    fn long(tail: &str) -> Vec<u8> {
        format!("{}{tail}", "n".repeat(120)).into_bytes()
    }

    #[test]
    fn a_name_without_a_record_is_the_headers() {
        let set = tar(&[member(b'0', &[b'n'; 100], b"")]);
        assert_eq!(first(plain(set)), format!("file /{}: ", "n".repeat(100)));
    }

    #[test]
    fn a_whole_header_wins_only_where_it_is_not_ascii() {
        let path = |name: &str, record: &str| {
            let e = entry(&[("path", record.as_bytes())], file(name, ""));
            e.path.show()
        };
        assert_eq!(path("café", "caf"), "/café");
        assert_eq!(path("cafe", "other"), "/other");
        // Where the locale cut all of it.
        assert_eq!(path("é", ""), "/é");
    }

    #[test]
    fn a_cut_name_is_the_one_in_the_list_that_fits() {
        // autorewritten
        let (n, a, b) = (long(""), long("é"), long("ü"));
        let found = |name: &[u8]| Ok(name.to_vec());
        assert_eq!(looked_up(&a, &n, &[&a, b"x"]), found(&a));
        assert_eq!(looked_up(&a, &n, &[b"x", &n]), found(&n));
        assert_eq!(looked_up(&a, &n, &[&b, b"x"]), found(&b));
        // In any order, and twice.
        assert_eq!(looked_up(&a, &n, &[b"x", &a, b"b", &a]), found(&a));
        // The record ends just where the header does.
        assert_eq!(looked_up(&n, &n[..100], &[&n]), found(&n[..100]));
        // Without a list an ASCII header says nothing against the record.
        assert_eq!(looked_up(&n, b"other", &[]), found(b"other"));
        // Longer by something that star wouldn't have cut.
        assert_eq!(looked_up(&a, &n, &[&long("x"), &long("\x7f")]), found(&n));
    }

    #[test]
    fn a_cut_name_that_could_be_several_is_none() {
        let (n, a, b) = (long(""), long("é"), long("ü"));
        let several = Err(SEVERAL.to_owned());
        assert_eq!(looked_up(&a, &n, &[&a, &b]), several);
        assert_eq!(looked_up(&a, &n, &[&a, &n]), several);
        assert_eq!(looked_up(&a, &n, &[&a, &b, &long("ö")]), several);
        assert_eq!(looked_up(&a, &n, &[&a, &a, &b]), several);
    }

    #[test]
    fn a_record_that_shows_the_locale_is_utf8_is_right() {
        // autorewritten
        // The header has all of its own é here.
        let a = format!("é{}", "n".repeat(120)).into_bytes();
        let more = [&a[..], "ü".as_bytes()].concat();
        assert_eq!(looked_up(&a, &a, &[&a, &more]), Ok(a.clone()));
        assert_eq!(looked_up(&a, &a, &[]), Ok(a));
        // Another member can have shown it.
        let (n, u) = (long(""), long("é"));
        let shown = |record: &str| {
            let records = pax(&[("path", record.as_bytes())]);
            [records, file("café", "")].concat()
        };
        assert_eq!(
            looked_up_after(shown("café"), &n, &n, &[&n, &u]),
            Ok(n.clone())
        );
        let several = Err(SEVERAL.to_owned());
        assert_eq!(looked_up_after(shown("caf"), &n, &n, &[&n, &u]), several);
        assert_eq!(looked_up_after(shown("else"), &n, &n, &[&n, &u]), several);
        // Not where the file list doesn't have it.
        assert_eq!(looked_up_after(shown("café"), &n, &n, &[&u]), Ok(u.clone()));
    }

    #[test]
    fn a_name_cut_before_the_headers_own_end_is_looked_up_by_the_header() {
        // autorewritten
        let early = format!("é{}", "n".repeat(120)).into_bytes();
        let other = format!("é{}x", "n".repeat(119)).into_bytes();
        let short = &early[..100];
        assert_eq!(looked_up(&early, b"", &[&early, b"z"]), Ok(early.clone()));
        assert_eq!(looked_up(&early, b"", &[short]), Ok(short.to_vec()));
        let several = Err(SEVERAL.to_owned());
        assert_eq!(looked_up(&early, b"", &[&early, &other]), several);
        // One that only has the record's part in common doesn't fit.
        let not_whole = Err(NOT_WHOLE.to_owned());
        assert_eq!(looked_up(&early, b"", &["éa".as_bytes()]), not_whole);
        assert_eq!(looked_up(&early, b"", &[]), not_whole);
        // Nor does one that is the record's, but not the header's.
        assert_eq!(looked_up(&early, b"other", &[b"other"]), not_whole);
    }

    #[test]
    fn a_name_that_was_latin_1_is_looked_up_as_it_was() {
        // autorewritten
        let utf8 = long("é");
        let raw = [&[b'n'; 120][..], b"\xe9"].concat();
        assert_eq!(looked_up(&raw, &utf8, &[&raw]), Ok(raw.clone()));
        assert_eq!(looked_up(&raw, &utf8, &[&raw, &utf8]), Err(SEVERAL.into()));
        // The header shows that it wasn't UTF-8, so without a list nothing tells.
        let raw = [b"\xe9", &[b'n'; 120][..]].concat();
        let utf8 = format!("é{}", "n".repeat(120)).into_bytes();
        assert_eq!(looked_up(&raw, &utf8, &[&raw]), Ok(raw.clone()));
        assert_eq!(looked_up(&raw, &utf8, &[&utf8]), Err(NOT_WHOLE.into()));
        // Latin-1 has no U+0101, and it isn't taken for U+0001 either.
        let wide = long("ā");
        assert_eq!(looked_up(&wide, &wide, &[&long("\u{1}")]), Ok(wide));
    }

    #[test]
    fn a_directory_has_its_slash_only_in_the_archive() {
        let (n, a) = (long(""), long("é"));
        let slash = |name: &[u8]| [name, b"/"].concat();
        assert_eq!(looked_up(&slash(&a), &n, &[&a]), Ok(a.clone()));
        assert_eq!(looked_up(&slash(&n), &slash(&n), &[&n]), Ok(n));
        // The slash is the last byte the header has.
        let early = format!("é{}/", "n".repeat(97)).into_bytes();
        let bare = &early[..99];
        assert_eq!(looked_up(&early, b"", &[bare]), Ok(bare.to_vec()));
    }

    #[test]
    fn the_file_list_is_asked_for_once_and_only_if_needed() {
        // autorewritten
        let cut = || {
            let name = [b'n'; 120];
            [pax(&[("path", &name)]), member(b'0', &name[..100], b"")].concat()
        };
        let whole = || [pax(&[("path", b"long")]), file("a", "")].concat();
        for (set, times) in [
            (
                tar(&[whole(), file("b", ""), member(b'0', &[b'n'; 100], b"")]),
                0,
            ),
            (tar(&[cut(), cut(), whole()]), 1),
        ] {
            for list in [Ok(vec![b"x".to_vec()]), Err("no list".to_owned())] {
                let asked = Rc::new(Cell::new(0));
                let count = asked.clone();
                let names = move || {
                    count.set(count.get() + 1);
                    list
                };
                let r = plain(set.clone()).with_names(Box::new(names));
                assert_eq!(asked.get(), 0);
                assert_eq!(last(r), "end");
                assert_eq!(asked.get(), times);
            }
        }
    }

    #[test]
    fn a_links_target_is_looked_up_only_if_it_is_a_hard_link() {
        // autorewritten
        let (n, a) = (long(""), long("é"));
        let set = |kind| {
            tar(&[
                pax(&[("path", &a)]),
                member(b'0', &a[..100], b""),
                pax(&[("linkpath", &n)]),
                link(kind, b"l", &a[..100]),
            ])
        };
        let read = |kind| {
            let list = vec![a.clone()];
            told(plain(set(kind)).with_names(Box::new(|| Ok(list)))).remove(1)
        };
        let (n, a) = (show(&n), show(&a));
        assert_eq!(read(b'1'), format!("link /l = /{a}"));
        assert_eq!(read(b'2'), format!("symlink /l -> {n}"));
    }

    #[test]
    fn a_link_whose_target_was_not_stored_whole_is_not_made() {
        let target = format!("é{}", "n".repeat(120)).into_bytes();
        for kind in *b"12" {
            let l = link(kind, b"l", &target[..100]);
            let set = tar(&[pax(&[("linkpath", b"")]), l]);
            let text = format!("BadName l: a link: {NOT_WHOLE} (of its target)");
            assert_eq!(first(plain(set)), text);
        }
    }

    /// Links with long targets, N of them, and then a file "café" that is RECORD in the records.
    fn long_links(n: usize, target: &[u8], record: &str) -> Vec<String> {
        // autorewritten
        let mut set = Vec::new();
        for i in 0..n {
            set.extend(pax(&[("linkpath", target)]));
            set.extend(link(
                b'2',
                format!("l{i}").as_bytes(),
                &target[..target.len().min(100)],
            ));
        }
        set.extend(pax(&[("path", record.as_bytes())]));
        told(plain(tar(&[set, file("café", "")]))).split_off(n + 1)
    }

    #[test]
    fn a_long_target_is_doubted_where_star_cut_other_names() {
        // autorewritten
        let why = "star cut other names in this set at a letter that isn't ASCII, and may have \
                   cut this link's target too";
        let doubt = |i: usize| format!("note: /l{i}: {why}");
        assert_eq!(
            long_links(2, &long(""), "caf"),
            [doubt(0), doubt(1), "end".into()]
        );
        assert_eq!(long_links(1, &long(""), "café"), ["end"]);
        assert_eq!(long_links(1, &long(""), "other"), ["end"]);
        // One that is whole in the header, or shows a letter that was not cut.
        assert_eq!(long_links(1, b"short", "caf"), ["end"]);
        assert_eq!(long_links(1, &long("é"), "caf"), ["end"]);
        // No more than a hundred.
        for (n, noted) in [(99, 99), (100, 100), (101, 100)] {
            assert_eq!(long_links(n, &long(""), "caf").len(), noted + 1);
        }
    }

    // ---- What follows the end

    #[test]
    fn other_data_after_the_end_are_noted() {
        let note = "note: other data follow the archive's end; they weren't read";
        let set = [tar(&[]), file("a", ""), file("b", "")].concat();
        assert_eq!(told(plain(set)), [note, "end"]);
        // However far behind, and with zeros after them.
        let set = [vec![0; 200_000], vec![1], vec![0; 200_000]].concat();
        assert_eq!(told(plain(set)), [note, "end"]);
        assert_eq!(told(plain(vec![0; 200_000])), ["end"]);
    }

    #[test]
    fn a_decompressor_is_asked_at_the_end_whether_all_was_sound() {
        // autorewritten
        let set = || tar(&[file("a", "1")]);
        let bad = unpacked(set(), Err("its sum is wrong".into()));
        assert_eq!(
            told(bad),
            ["file /a: 1", "damage at 2048: its sum is wrong"]
        );
        let zeros = Tail {
            zeros: 1,
            other: false,
        };
        let note = "note: zeros follow the compressed archive";
        assert_eq!(
            told(unpacked(set(), Ok(zeros))),
            ["file /a: 1", note, "end"]
        );
    }

    #[test]
    fn notes_come_in_their_order() {
        // autorewritten
        let links = |set: Vec<u8>| {
            let target = long("");
            let l = link(b'2', b"l", &target[..100]);
            let c = pax(&[("path", b"caf"), ("odd", b"1")]);
            [pax(&[("linkpath", &target)]), l, c, file("café", ""), set].concat()
        };
        let zeros = Tail {
            zeros: 9,
            other: false,
        };
        let set = links([end(), vec![1]].concat());
        let lines = told(unpacked(set, Ok(zeros)));
        let starts = [
            "symlink ",
            "file ",
            "note: other data follow the archive's end",
            "note: zeros follow",
            "note: the archive has \"odd\" records",
            "note: /l: star cut",
            "end",
        ];
        assert_eq!(lines.len(), starts.len());
        assert!(
            lines.iter().zip(starts).all(|(l, s)| l.starts_with(s)),
            "{lines:?}"
        );
    }

    /// What `bzip2` makes of nothing.
    const BZIP2_EMPTY: &[u8] = b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0";
    /// `FOLLOW` at the end of an archive without members.
    const LOUD: &str = "damage at 1024: other data follow what bzip2 unpacked";

    /// A whole archive, with these bytes behind its compressed stream.
    fn followed_by(rest: Arc<dyn Source>, names: Result<Vec<Vec<u8>>, String>) -> Reader {
        let mut r = unpacked(end(), Ok(FOLLOWED)).with_names(Box::new(|| names));
        r.packed = Some(Range::whole(rest));
        r
    }

    fn behind(tail: &[u8]) -> Vec<String> {
        let set = [BZIP2_EMPTY, tail].concat();
        told(followed_by(Arc::new(set), Ok(vec![b"x".to_vec()])))
    }

    fn harmless(n: usize) -> [String; 2] {
        let note = format!(
            "note: the set is whole; the {n} bytes after its end aren't part of it and weren't \
             used (most likely left over from a first, longer try of Mondo's)"
        );
        [note, "end".into()]
    }

    /// The bytes each kind of archive is told by: where they are, and an example.
    fn magics() -> Vec<(std::ops::Range<usize>, Vec<u8>)> {
        // autorewritten
        let tar = [&[b'.'; 257][..], b"ustar"].concat();
        let mut all = vec![
            (4..10, b"BZh91AY&SY".to_vec()),
            (4..10, b"BZh9\x17\x72\x45\x38\x50\x90".to_vec()),
            (0..6, b"\xfd7zXZ\0".to_vec()),
            (0..9, b"\x89LZO\0\r\n\x1a\n".to_vec()),
            (
                5..13,
                b"\x5d\0\0\x80\0\xff\xff\xff\xff\xff\xff\xff\xff".to_vec(),
            ),
            (257..262, tar),
        ];
        let cpio = [b"070701", b"070702", b"070707", b"070717", b"070727"];
        all.extend(cpio.map(|m| (0..6, m.to_vec())));
        all
    }

    #[test]
    fn an_archive_anywhere_behind_a_set_is_damage() {
        // autorewritten
        for (_, magic) in magics() {
            // Also where one piece that is read ends and the next begins.
            for n in [
                1, 100, 65_023, 65_024, 65_025, 65_200, 65_530, 65_536, 70_000,
            ] {
                let tail = [&vec![b'r'; n][..], &magic, b"rr"].concat();
                assert_eq!(behind(&tail), [LOUD], "{} at {n}", show(&magic));
            }
            // The last thing there is.
            let tail = [b"rrrr", &magic[..]].concat();
            assert_eq!(behind(&tail), [LOUD], "{}", show(&magic));
            assert_eq!(behind(&tail[..tail.len() - 1]), harmless(tail.len() - 1));
        }
    }

    #[test]
    fn behind_other_bytes_an_archive_is_told_by_all_of_its_magic() {
        // autorewritten
        for (at, magic) in magics() {
            for i in at {
                let mut tail = [b"rrrr", &magic[..]].concat();
                tail[4 + i] ^= 0x40;
                assert_eq!(behind(&tail), harmless(tail.len()), "{}", show(&tail));
            }
        }
        for odd in [
            &b"rrrrBZx91AY&SY"[..],
            b"rrrr\x5d\x01\0\x80\0\xff\xff\xff\xff\xff\xff\xff\xff",
        ] {
            assert_eq!(behind(odd), harmless(odd.len()));
        }
    }

    #[test]
    fn right_behind_a_set_one_byte_of_the_magic_may_be_damaged() {
        // autorewritten
        for (at, magic) in magics() {
            for i in at.clone() {
                let mut tail = magic.clone();
                // `bzip2` itself would read on where all is right.
                tail[3] ^= u8::from(tail[0] == b'B') * 0x40;
                tail[i] ^= 0x40;
                assert_eq!(behind(&tail), [LOUD], "{}", show(&tail));
                let next = if i + 1 < at.end { i + 1 } else { at.start };
                tail[next] ^= 0x40;
                assert_eq!(behind(&tail), harmless(tail.len()), "{}", show(&tail));
            }
        }
    }

    #[test]
    fn right_behind_a_set_gzips_flags_count_where_its_magic_is_damaged() {
        // autorewritten
        for tail in [&b"\x1f\x8b\x08"[..], b"\x1f\x8b\x08\xff", b"\x1f\x8b\x09\0"] {
            assert_eq!(behind(tail), [LOUD], "{}", show(tail));
        }
        assert_eq!(behind(b"\x1e\x8b\x08\x1f"), [LOUD]);
        for tail in [
            &b"\x1f\x8b\x09"[..],
            b"\x1f\x8b\x09\x20",
            b"\x1f\x8b\x09\x40",
            b"\x1f\x8b\x09\x80",
            b"\x1e\x8b\x09\0",
        ] {
            assert_eq!(behind(tail), harmless(tail.len()), "{}", show(tail));
        }
    }

    #[test]
    fn behind_other_bytes_gzip_data_are_those_that_give_something() {
        // autorewritten
        let good = gzip(&b"300 bytes".repeat(33));
        for n in [1, 65_100, 70_000] {
            let tail = [&vec![b'r'; n][..], &good, b"junk"].concat();
            assert_eq!(behind(&tail), [LOUD], "{n}");
        }
        assert_eq!(behind(&[b"r", &gzip(b"")[..]].concat()), [LOUD]);
        let mut damaged = [b"r", &good[..]].concat();
        let sum = damaged.len() - 8;
        damaged[sum] ^= 1;
        assert_eq!(behind(&damaged), [LOUD]);
        let nothing = b"r\x1f\x8b\x08\xffrrrrrrrrrrrrrrr";
        assert_eq!(behind(nothing), harmless(nothing.len()));
    }

    #[test]
    fn only_10000_places_are_tried_for_gzip_data() {
        let places = |n| [b"r", &b"\x1f\x8b\x08\xff".repeat(n)[..]].concat();
        assert_eq!(behind(&places(10_000)), harmless(40_001));
        assert_eq!(behind(&places(10_001)), [LOUD]);
    }

    #[test]
    fn old_bytes_are_harmless_only_where_a_list_shows_what_is_missing() {
        // autorewritten
        let set = || Arc::new([BZIP2_EMPTY, b"rubbish"].concat());
        let some = Ok(vec![b"x".to_vec()]);
        assert_eq!(told(followed_by(set(), some)), harmless(7));
        let text = format!("{LOUD}, and there is no file list to show whether a file is missing");
        for none in [Ok(Vec::new()), Err("it can't be read".into())] {
            assert_eq!(told(followed_by(set(), none)), [&text[..]]);
        }
        // Nor is there one where nobody gave any.
        let mut r = unpacked(end(), Ok(FOLLOWED));
        r.packed = Some(Range::whole(set()));
        assert_eq!(told(r), [&text[..]]);
    }

    #[test]
    fn what_can_not_be_looked_at_behind_a_set_is_damage() {
        // autorewritten
        let some = || Ok(vec![b"x".to_vec()]);
        let set = [BZIP2_EMPTY, &vec![b'r'; 200_000]].concat();
        assert_eq!(
            told(followed_by(Arc::new(set.clone()), some())),
            harmless(200_000)
        );
        assert_eq!(behind(b"r"), harmless(1));
        // A bad place at once, in the first piece, or further on.
        for bad in [0, 1000, 65_540, 150_000] {
            let worn = Arc::new(Worn(set.clone(), bad));
            assert_eq!(told(followed_by(worn, some())), [LOUD], "{bad}");
        }
        // The stream's end isn't found, or nothing is behind it.
        for odd in [&b"no bzip2 at all"[..], BZIP2_EMPTY] {
            assert_eq!(told(followed_by(Arc::new(odd.to_vec()), some())), [LOUD]);
        }
        // Not a set file at all.
        assert_eq!(told(unpacked(end(), Ok(FOLLOWED))), [LOUD]);
        assert!(LOUD.ends_with(FOLLOW));
    }

    #[test]
    fn with_more_in_its_own_stream_an_archive_is_not_whole() {
        // autorewritten
        let mut r = followed_by(
            Arc::new([BZIP2_EMPTY, b"rubbish"].concat()),
            Ok(vec![b"x".to_vec()]),
        );
        let more = [end(), vec![1]].concat();
        r.input = Input::Packed(Box::new(Fake(Cursor::new(more), Ok(FOLLOWED))));
        assert_eq!(
            told(r),
            ["damage at 1025: other data follow what bzip2 unpacked"]
        );
    }

    // ---- The same with bzip2 itself

    fn no_bzip2() -> bool {
        let none = tools().bzip2.is_none();
        if none {
            eprintln!("skipped: bzip2 isn't installed");
        }
        none
    }

    fn bzip2(tar: &[u8]) -> Vec<u8> {
        let program = tools().bzip2.unwrap();
        let input = Range::whole(Arc::new(tar.to_vec()));
        let mut child = crate::child::Child::start(&program, &["-c"], input, 1 << 30).unwrap();
        let mut out = Vec::new();
        child.read_to_end(&mut out).unwrap();
        out
    }

    /// All that is said of a set with a file list.
    fn read(set: &[u8]) -> Vec<String> {
        let r = open(Arc::new(set.to_vec()), &tools()).unwrap();
        told(r.with_names(Box::new(|| Ok(vec![b"x".to_vec()]))))
    }

    /// What was left of the first try in two real sets.
    const LEFT_OVER: [&[u8]; 2] = [
        include_bytes!("../tests/fixtures/star/left-over.64"),
        include_bytes!("../tests/fixtures/star/left-over.95"),
    ];

    #[test]
    fn what_a_first_try_left_behind_a_whole_set_is_no_damage() {
        // autorewritten
        if no_bzip2() {
            return;
        }
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        let mut whole = read(set);
        assert_eq!(whole.pop().unwrap(), "end");
        let much = LEFT_OVER.concat().repeat(2000);
        for tail in [LEFT_OVER[0], LEFT_OVER[1], &much] {
            let lines = read(&[set, tail].concat());
            assert_eq!(lines, [&whole[..], &harmless(tail.len())].concat());
            // Zeros behind it are part of it, and noted besides.
            let tail = [tail, &[0; 9]].concat();
            let lines = read(&[set, &tail[..]].concat());
            let zeros = ["note: zeros follow the compressed archive".into()];
            let want = [&whole[..], &zeros, &harmless(tail.len())].concat();
            assert_eq!(lines, want);
        }
    }

    #[test]
    fn a_set_that_is_not_whole_is_damaged_whatever_is_behind_it() {
        // autorewritten
        if no_bzip2() {
            return;
        }
        let tail = LEFT_OVER[1];
        // The stream is sound, the archive in it isn't at its end.
        let members = [file("a", "12345"), file("b", "6")].concat();
        for n in [
            0,
            100,
            BLOCK,
            BLOCK + 3,
            2 * BLOCK,
            3 * BLOCK,
            members.len(),
        ] {
            let last = read(&[&bzip2(&members[..n]), tail].concat()).pop().unwrap();
            assert!(
                last.starts_with("damage at ") && last.ends_with(FOLLOW),
                "{n}: {last}"
            );
        }
        // A sum that is wrong, or a stream cut off.
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        let whole = read(&[set, tail].concat());
        for i in (4..set.len()).step_by(11) {
            let mut bad = set.to_vec();
            bad[i] ^= 0x10;
            let lines = read(&[&bad[..], tail].concat());
            let damaged = lines.last().unwrap().starts_with("damage at ");
            assert!(damaged || lines == whole, "{i}");
        }
        for n in (4..set.len()).step_by(97) {
            let last = read(&[&set[..n], tail].concat()).pop().unwrap();
            assert!(last.starts_with("damage at "), "{n}: {last}");
        }
    }

    #[test]
    fn a_second_archive_behind_a_set_is_never_taken_for_old_bytes() {
        // autorewritten
        if no_bzip2() {
            return;
        }
        let set = tar(&[file("a", "1")]);
        let old = tar(&[file("a", "1"), file("c", "7")]);
        let (first, second) = (bzip2(&set), bzip2(&old));
        let loud = [
            "file /a: 1",
            "damage at 2048: other data follow what bzip2 unpacked",
        ];
        let afio = include_bytes!("../tests/fixtures/afio/tree.afio.none");
        for other in [&gzip(&old)[..], &old, afio] {
            assert_eq!(read(&[&first[..], other].concat()), loud);
        }
        // `bzip2` reads on into one of its own, and that is another note.
        let both = [&first[..], &second].concat();
        let more = "note: other data follow the archive's end; they weren't read";
        assert_eq!(read(&both), ["file /a: 1", more, "end"]);
        let last = read(&[&both[..], LEFT_OVER[1]].concat()).pop().unwrap();
        assert!(
            last.starts_with("damage at ") && last.ends_with(FOLLOW),
            "{last}"
        );
        // It stops at one whose level is damaged, even with a sound one behind.
        let mut level = second.clone();
        level[3] ^= 0x40;
        assert_eq!(read(&[&first[..], &level].concat()), loud);
        assert_eq!(read(&[&first[..], &level, &second].concat()), loud);
    }
}
