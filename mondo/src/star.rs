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
    use super::*;
    use crate::codec::TOOL_DIRS;
    use crate::entry::AclTag;
    use crate::set::SinkError;
    use std::path::Path;

    /// A header, its checksum right, and nothing after it.
    fn head(kind: u8, name: &[u8], size: usize) -> Vec<u8> {
        let mut b = vec![0; BLOCK];
        b[..name.len()].copy_from_slice(name);
        b[100..108].copy_from_slice(b"0000644 ");
        b[108..116].copy_from_slice(b"0000001 ");
        b[116..124].copy_from_slice(b"0000002 ");
        b[124..136].copy_from_slice(format!("{size:011o} ").as_bytes());
        b[136..148].copy_from_slice(b"00000000012 ");
        b[156] = kind;
        b[257..265].copy_from_slice(b"ustar\x0000");
        sum(&mut b);
        b
    }

    fn sum(b: &mut [u8]) {
        b[148..156].fill(b' ');
        let sum: u32 = b[..BLOCK].iter().map(|&c| u32::from(c)).sum();
        b[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    }

    /// A member with its data, padded.
    pub(crate) fn member(kind: u8, name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut b = head(kind, name, data.len());
        b.extend(data);
        b.resize(b.len().next_multiple_of(BLOCK), 0);
        b
    }

    /// As `member`, with a time; a hard link's DATA are its target.
    pub(crate) fn dated(kind: u8, name: &[u8], data: &[u8], mtime: u32) -> Vec<u8> {
        let mut b = if kind == b'1' {
            let mut b = head(kind, name, 0);
            b[157..157 + data.len()].copy_from_slice(data);
            b
        } else {
            member(kind, name, data)
        };
        b[136..148].copy_from_slice(format!("{mtime:011o} ").as_bytes());
        sum(&mut b);
        b
    }

    pub(crate) fn pax(records: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = Vec::new();
        for (k, v) in records {
            let more = k.len() + v.len() + 3;
            let len = (1..9)
                .map(|digits| more + digits)
                .find(|n| n.to_string().len() + more == *n);
            data.extend(format!("{} {k}=", len.unwrap()).bytes());
            data.extend(*v);
            data.push(b'\n');
        }
        member(b'x', b"././@PaxHeader", &data)
    }

    /// The end of a tar.
    pub(crate) fn end() -> Vec<u8> {
        vec![0; 2 * BLOCK]
    }

    fn plain(tar: Vec<u8>) -> Reader {
        Reader::new(Input::Plain(Box::new(io::Cursor::new(tar))))
    }

    /// Data as they come: bytes, and how long each hole is.
    #[derive(Default)]
    struct Keep(Vec<u8>, Vec<(u64, u64)>);
    impl DataSink for Keep {
        fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
            self.0.extend(buf);
            Ok(())
        }
        fn hole(&mut self, len: u64) -> Result<(), SinkError> {
            self.1.push((self.0.len() as u64, len));
            Ok(())
        }
    }

    type Got = Vec<(Entry, Keep)>;
    type Skips = Vec<(Vec<u8>, Code, String)>;

    fn walk(mut r: Reader) -> (Got, Skips, Result<SetEnd, SetDamage>) {
        let (mut got, mut skips) = (Vec::new(), Vec::new());
        loop {
            match r.step() {
                Err(e) => return (got, skips, Err(e)),
                Ok(Step::End(e)) => return (got, skips, Ok(e)),
                Ok(Step::Skipped { name, code, text }) => skips.push((name, code, text)),
                Ok(Step::Entry(e)) => {
                    let mut keep = Keep::default();
                    if e.kind == Kind::File {
                        match r.data(&mut keep) {
                            Ok(end) => {
                                let holes: u64 = keep.1.iter().map(|h| h.1).sum();
                                assert_eq!(end.bytes, keep.0.len() as u64 + holes);
                                assert_eq!(e.size, Some(end.bytes));
                            }
                            // The next step has to fail as well.
                            Err(_) => assert!(r.step().is_err()),
                        }
                    }
                    got.push((*e, keep));
                }
            }
        }
    }

    fn sound(r: Reader) -> (Got, SetEnd) {
        let (got, skips, end) = walk(r);
        assert!(skips.is_empty(), "{skips:?}");
        (got, end.unwrap())
    }

    fn rel(s: &[u8]) -> RelPath {
        RelPath::clean(s).unwrap()
    }

    fn lines(b: &[u8]) -> Vec<Vec<u8>> {
        crate::lists::names(&mut &b[..]).unwrap()
    }

    #[test]
    fn stars_own_archive_gives_the_tree_it_was_made_of() {
        let tools = Tools::find(&TOOL_DIRS.map(Path::new));
        if tools.bzip2.is_none() {
            eprintln!("skipped: bzip2 isn't installed");
            return;
        }
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        let src: Arc<dyn Source> = Arc::new(set.to_vec());
        let r = open(src, &tools).unwrap();
        let read = r.read.clone().unwrap();
        let (got, end) = sound(r);
        assert_eq!(read.load(Ordering::Relaxed), set.len() as u64);
        assert_eq!(end, SetEnd::default());

        let names = lines(include_bytes!("../tests/fixtures/star/tree.list"));
        let found: Vec<_> = got.iter().map(|(e, _)| e.path.clone()).collect();
        assert_eq!(found, names.iter().map(|n| rel(n)).collect::<Vec<_>>());

        let get = |name: &[u8]| {
            let path = rel(&[b"mnt/t/s/", name].concat());
            let one = got.iter().find(|(e, _)| e.path == path);
            one.unwrap_or_else(|| panic!("no {}", path.show()))
        };
        let e = &get(b"small").0;
        assert_eq!((e.uid, e.gid, e.mode), (1, 4, 0o2755));
        let when = Time {
            sec: 1_580_702_706,
            nsec: 123_456_789,
        };
        assert_eq!((e.mtime, e.atime), (when, Some(when)));
        assert_eq!(get(b"small").1.0, b"hello\n");
        let old = Time {
            sec: -2,
            nsec: 500_000_000,
        };
        assert_eq!(get(b"old").0.mtime, old);

        // The sparse ones.
        let Keep(data, holes) = &get(b"hole-both").1;
        assert!(data.starts_with(b"data\0") && data.len() == 4096);
        assert_eq!(holes, &[(0, 73 << 12), (4096, (1 << 20) - (74 << 12))]);
        assert_eq!(get(b"all-hole").1.1, [(0, 5_000_000)]);
        let Keep(data, holes) = &get(b"no-end-hole").1;
        assert_eq!((&data[..], &holes[..]), (&b"12345"[..], &[(0, 65536)][..]));
        let Keep(data, holes) = &get(b"regions").1;
        assert_eq!(holes.len(), 49);
        for i in 0..50 {
            assert!(data[i * 4096..].starts_with(format!("r{i:02}").as_bytes()));
        }

        let d = [b'd'; 60];
        let deep = [&d[..], b"/", &d, b"/file"].concat();
        assert_eq!(get(&deep).1.0, b"split\n");
        let target = [&b"/"[..], &d, b"/", &d, b"/", &d].concat();
        assert_eq!(get(b"long-link").0.kind, Kind::Symlink { target });
        let long = [b'n'; 150];
        let to = rel(b"mnt/t/s/long-hard");
        assert_eq!(get(&long).0.kind, Kind::HardLink { to });
        assert_eq!(get(b"long-hard").1.0, b"long\n");
        let to = rel(b"mnt/t/s/h1");
        assert_eq!(get(b"h2").0.kind, Kind::HardLink { to });
        let to = rel(b"mnt/t/s/l1");
        assert_eq!(get(b"l2").0.kind, Kind::HardLink { to });
        assert_eq!(get(b"fifo").0.kind, Kind::Fifo);
        assert_eq!(get("café".as_bytes()).1.0, b"x\n");
        assert_eq!(get(b"bad\xffx").1.0, b"y\n");

        let mut xattrs = get(b"attrs").0.xattrs.clone();
        xattrs.sort();
        let x = |n: &[u8], v: &[u8]| (n.to_vec(), v.to_vec());
        // `a=b` with value `q` can't be told from this.
        let want = [
            x(b"user.a", b"b=q"),
            x(b"user.empty", b""),
            x(b"user.nl", b"\n\0=\n"),
        ];
        assert_eq!(xattrs, want);

        let e = &get(b"acl").0;
        assert_eq!(e.acl_access.len(), 7);
        assert_eq!(e.acl_access[1].who.as_deref(), Some(&b"daemon"[..]));
        assert_eq!((e.acl_access[1].hint, e.acl_access[1].perm), (Some(1), 7));
        assert_eq!(
            (e.acl_access[2].hint, e.acl_access[2].tag),
            (None, AclTag::User)
        );
        assert!(e.acl_default.is_empty());
        let e = &get(b"dir").0;
        assert_eq!((e.acl_access.len(), e.acl_default.len()), (0, 6));
    }

    const C_LOCALE: &[u8] = include_bytes!("../tests/fixtures/star/c-locale.star.none");
    const C_LIST: &[u8] = include_bytes!("../tests/fixtures/star/c-locale.list");

    #[test]
    fn names_the_c_locale_cut_come_back_from_the_header_or_the_list() {
        let names = lines(C_LIST);
        let listed = names.clone();
        let (got, _) = sound(plain(C_LOCALE.to_vec()).with_names(Box::new(move || Ok(listed))));
        let found: Vec<_> = got.iter().map(|(e, _)| e.path.clone()).collect();
        assert_eq!(found, names.iter().map(|n| rel(n)).collect::<Vec<_>>());
    }

    #[test]
    fn a_cut_name_without_a_list_is_said_to_be_one_where_it_shows() {
        let (got, skips, end) = walk(plain(C_LOCALE.to_vec()));
        assert!(end.is_ok());
        assert_eq!((got.len(), skips.len()), (5, 1));
        assert!(skips[0].0.starts_with("/mnt/t/s/é-nn".as_bytes()));
        assert_eq!(skips[0].1, Code::BadName);
    }

    /// A long name that star cut, with LIST to look it up in.
    fn looked_up(field: &[u8], path: &[u8], list: &[&[u8]]) -> Result<Vec<u8>, String> {
        let tar = [
            pax(&[("path", path)]),
            member(b'0', &field[..100], b"x"),
            end(),
        ];
        let list: Vec<_> = list.iter().map(|l| l.to_vec()).collect();
        let r = plain(tar.concat()).with_names(Box::new(|| Ok(list)));
        let (mut got, mut skips, end) = walk(r);
        assert!(end.is_ok());
        match got.pop() {
            Some((e, _)) => Ok(e.path.bytes().to_vec()),
            None => Err(skips.pop().unwrap().2),
        }
    }

    #[test]
    fn a_name_is_only_taken_from_the_list_when_just_one_fits() {
        let n = "/".to_owned() + &"n".repeat(120);
        let (a, b) = (format!("{n}é"), format!("{n}ü"));
        let (n, a, b) = (n.as_bytes(), a.as_bytes(), b.as_bytes());
        assert_eq!(looked_up(a, n, &[a, b"/x"]).unwrap(), a[1..]);
        assert_eq!(looked_up(a, n, &[n, b"/x"]).unwrap(), n[1..]);
        assert!(looked_up(a, n, &[a, b]).unwrap_err().contains("several"));
        assert!(looked_up(a, n, &[a, n]).unwrap_err().contains("several"));
        // Whole in the archive, whatever the list has.
        assert_eq!(looked_up(a, a, &[a, b, n]).unwrap(), a[1..]);
        assert_eq!(looked_up(a, a, &[]).unwrap(), a[1..]);
        // Cut before the header's own end.
        let early = format!("/é{}", "n".repeat(120)).into_bytes();
        assert_eq!(looked_up(&early, b"/", &[&early]).unwrap(), early[1..]);
        let other = format!("/é{}x", "n".repeat(119)).into_bytes();
        assert!(looked_up(&early, b"/", &[&early, &other]).is_err());
        assert!(looked_up(&early, b"/", &[b"/z"]).is_err());
        // Latin-1's é, made UTF-8.
        let raw = [&b"/"[..], &[b'n'; 120], b"\xe9"].concat();
        assert_eq!(looked_up(&raw, a, &[&raw]).unwrap(), raw[1..]);
    }

    #[test]
    fn a_long_target_is_doubted_where_star_cut_other_names() {
        let target = [&b"/"[..], &[b't'; 120]].concat();
        let link = |cut: bool| {
            let mut h = head(b'2', b"link", 0);
            h[157..257].copy_from_slice(&target[..100]);
            sum(&mut h);
            let name: &[u8] = if cut { b"caf" } else { "café".as_bytes() };
            let tar = [
                pax(&[("linkpath", &target)]),
                h,
                pax(&[("path", name)]),
                member(b'0', "café".as_bytes(), b""),
                end(),
            ];
            let (got, end) = sound(plain(tar.concat()));
            assert_eq!(got[1].0.path, rel("café".as_bytes()));
            end.notes.len()
        };
        assert_eq!((link(true), link(false)), (1, 0));
    }

    #[test]
    fn an_archive_cut_anywhere_is_damaged_and_gives_what_came_before() {
        let whole = sound(plain(
            [
                member(b'0', b"a", b"12345"),
                member(b'0', b"b", b"6"),
                end(),
            ]
            .concat(),
        ))
        .0;
        let tar = [
            member(b'0', b"a", b"12345"),
            member(b'0', b"b", b"6"),
            end(),
        ]
        .concat();
        for n in 0..tar.len() {
            let (got, _, end) = walk(plain(tar[..n].to_vec()));
            // One zero block is an end.
            assert_eq!(end.is_ok(), n >= 5 * BLOCK, "{n}");
            for (g, w) in got.iter().zip(&whole) {
                assert!(g.0 == w.0 && w.1.0.starts_with(&g.1.0));
            }
        }
        // star's own, with every kind of record.
        let ends = 1 + C_LOCALE.iter().rposition(|&b| b != 0).unwrap();
        for n in (0..ends).step_by(13) {
            assert!(walk(plain(C_LOCALE[..n].to_vec())).2.is_err(), "{n}");
        }
    }

    #[test]
    fn no_flipped_bit_makes_it_panic() {
        for i in (0..C_LOCALE.len()).step_by(3) {
            let mut t = C_LOCALE.to_vec();
            t[i] ^= 1 << (i % 8);
            let (got, ..) = walk(plain(t));
            assert!(got.len() <= 6);
        }
    }

    #[test]
    fn a_damaged_compressed_set_does_not_end_well() {
        let tar = [member(b'0', b"a", b"12345"), end()].concat();
        let read = |packed: Vec<u8>| {
            let g = Gunzip::new(io::Cursor::new(packed), 1 << 20);
            walk(Reader::new(Input::Packed(Box::new(g))))
        };
        let mut packed = crate::gzip::tests::pack(&tar);
        assert!(read(packed.clone()).2.is_ok());
        // Its CRC is only known to be wrong after every member.
        let at = packed.len() - 7;
        packed[at] ^= 1;
        let (got, _, end) = read(packed.clone());
        assert_eq!(got.len(), 1);
        assert!(end.unwrap_err().text.contains("CRC"));
        packed.truncate(600);
        assert!(read(packed).2.unwrap_err().text.contains("too soon"));
    }

    #[test]
    fn numbers_are_read_in_every_form_star_writes() {
        assert_eq!(number(b"0000644 "), Some(0o644));
        assert_eq!(number(b"  12\0\0\0\0"), Some(0o12));
        assert_eq!(number(&[0; 8]), Some(0));
        assert_eq!(number(b"0008 "), None);
        assert_eq!(number(b"12 3"), None);
        assert_eq!(number(b"-1 "), None);
        assert_eq!(number(b"\x80\0\0\0\xff\xff\xff\xff"), Some(0xffff_ffff));
        assert_eq!(
            number(b"\x80\0\0\0\xff\xff\xff\xff\xff\xff\xff\xfe"),
            Some(-2)
        );
        assert_eq!(number(&[&[0xff; 11][..], &[0xfe]].concat()), Some(-2));
        assert_eq!(number(b"\x80\0\0\0\0\0\0\x02\0\0\0\0"), Some(2 << 32));
        assert_eq!(number(b"\x80\x01\0\0\0\0\0\0\0\0\0\0"), None);
    }

    #[test]
    fn times_are_the_kernels_two_numbers() {
        let t = |s: &str| time(s.as_bytes()).map(|t| (t.sec, t.nsec));
        assert_eq!(t("12"), Some((12, 0)));
        assert_eq!(t("12.5"), Some((12, 500_000_000)));
        assert_eq!(t("-2.500000000"), Some((-2, 500_000_000)));
        assert_eq!(t("1.0000000019"), Some((1, 1)));
        for bad in ["", "-", "+1", "1.x", "1 ", "99999999999999999999"] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn records_win_over_the_header_and_only_for_one_member() {
        let acl = b"user::rw-,user:web1:r--:3000,group::r--,mask::r--,other::r--";
        let records = pax(&[
            ("uid", b"3000000"),
            ("mtime", b"5.25"),
            ("atime", b""),
            ("path", b"/long/name"),
            ("SCHILY.xattr.user.x", b"1\n=2\0"),
            ("SCHILY.acl.access", acl),
            ("SCHILY.fflags", b"immutable"),
        ]);
        let tar = [
            records,
            member(b'0', b"short", b"1"),
            member(b'0', b"b", b""),
            end(),
        ];
        let (got, end) = sound(plain(tar.concat()));
        let e = &got[0].0;
        assert_eq!((e.uid, e.gid), (3_000_000, 2));
        assert_eq!((e.path.bytes(), e.atime), (&b"long/name"[..], None));
        assert_eq!((e.mtime.sec, e.mtime.nsec), (5, 250_000_000));
        assert_eq!(e.xattrs, [(b"user.x".to_vec(), b"1\n=2\0".to_vec())]);
        assert_eq!(e.acl_access.len(), 5);
        let e = &got[1].0;
        assert_eq!((e.uid, e.mtime.sec, e.xattrs.len()), (1, 10, 0));
        assert_eq!(end.notes.len(), 1);
        assert!(end.notes[0].contains("SCHILY.fflags"));
    }

    #[test]
    fn records_that_make_no_sense_are_damage() {
        for bad in [
            &b"5 a=b\n"[..],
            b"7 a=b\n",
            b"99999999999999999999999 a=b\n",
            b"6 a=bx",
            b"5 ab\n",
            b"0 a=b\n",
            b" a=b\n",
            b"x",
            b"8 uid=x\n",
            b"14 uid=4294967296\n",
            b"10 size=-1\n",
            b"11 mtime=1.x\n",
        ] {
            let tar = [member(b'x', b"p", bad), member(b'0', b"a", b""), end()].concat();
            assert!(walk(plain(tar)).2.is_err(), "{}", show(bad));
        }
        let huge = [
            head(b'x', b"p", usize::try_from(PAX_MAX).unwrap() + 1),
            end(),
        ]
        .concat();
        assert!(
            walk(plain(huge))
                .2
                .unwrap_err()
                .text
                .contains("for one file")
        );
        // Nor can many of them add up.
        let one = pax(&[("SCHILY.xattr.user.x", &vec![b'x'; 6 << 20])]);
        let tar = [&one[..], &one, &one, &member(b'0', b"a", b"")].concat();
        assert!(walk(plain(tar)).2.unwrap_err().text.contains("too many"));
    }

    #[test]
    fn an_acl_that_cannot_be_read_is_reported_and_the_file_still_comes() {
        let tar = [
            pax(&[
                ("SCHILY.acl.access", b"user::rw-,what"),
                ("SCHILY.acl.ace", b"x"),
            ]),
            member(b'0', b"a", b"1"),
            end(),
        ];
        let (got, skips, _) = walk(plain(tar.concat()));
        assert_eq!(got[0].1.0, b"1");
        let codes: Vec<_> = skips.iter().map(|s| (&s.0[..], s.1)).collect();
        assert_eq!(codes, [(&b"a"[..], Code::Acl), (b"a", Code::Acl)]);
    }

    /// A sparse file as star writes it.
    fn sparse(map: &[(u64, u64)], real: u64, data: &[u8]) -> Vec<u8> {
        let mut blocks = Vec::new();
        let mut parts = map.chunks(21).peekable();
        while let Some(p) = parts.next() {
            let mut b = Vec::new();
            for (off, len) in p {
                b.extend(format!("{off:011o} {len:011o} ").bytes());
            }
            b.resize(BLOCK, 0);
            if parts.peek().is_some() {
                b[504] = b'1';
            }
            blocks.extend(b);
        }
        blocks.extend(data);
        let mut m = member(b'S', b"s", &blocks);
        m[452..464].copy_from_slice(format!("{real:011o} ").as_bytes());
        sum(&mut m[..BLOCK]);
        m
    }

    #[test]
    fn a_sparse_map_that_does_not_fit_costs_only_its_file() {
        let after = || [member(b'0', b"after", b"x"), end()].concat();
        let good = sparse(&[(0, 3), (10, 2), (20, 0)], 20, b"abcde");
        let (got, _) = sound(plain([good, after()].concat()));
        assert_eq!(got[0].1.0, b"abcde");
        assert_eq!(got[0].1.1, [(3, 7), (5, 8)]);
        for (map, real, data) in [
            // Backwards, overlapping, past the end, more or less than there is.
            (&[(10, 2), (0, 3)][..], 20, &b"abcde"[..]),
            (&[(0, 3), (2, 2)], 20, b"abcde"),
            (&[(0, 3), (19, 2)], 20, b"abcde"),
            (&[(0, 3), (0o77_777_777_777, 2)], 20, b"abcde"),
            (&[(0, 600)], 600, b"abcde"),
            (&[(0, 3)], 20, &[b'x'; 600]),
        ] {
            let tar = [sparse(map, real, data), after()].concat();
            let (got, skips, end) = walk(plain(tar));
            assert_eq!(skips[0].1, Code::DataDamaged, "{map:?}");
            assert_eq!(got[0].0.path, rel(b"after"));
            assert!(end.is_ok());
        }
        // The map goes on past the member's own size.
        let mut endless = sparse(&[(0, 0); 21], 20, b"");
        endless[BLOCK + 504] = b'1';
        let (got, skips, _) = walk(plain([endless, after()].concat()));
        assert_eq!((got.len(), skips.len()), (1, 1));
        // GNU's form.
        let mut gnu = sparse(&[(0, 3)], 20, b"abc");
        gnu[257..265].copy_from_slice(b"ustar  \0");
        sum(&mut gnu[..BLOCK]);
        assert!(walk(plain(gnu)).2.is_err());
    }

    #[test]
    fn the_prefix_ends_before_stars_times() {
        let mut h = head(b'0', b"name", 0);
        h[345..475].fill(b'p');
        h[476..500].copy_from_slice(b"13614104262 13614104262 ");
        sum(&mut h);
        let (got, _) = sound(plain([h, end()].concat()));
        assert_eq!(got[0].0.path.bytes(), [&[b'p'; 130][..], b"/name"].concat());
    }

    /// Whether two names are one file only star's own link says, not the numbers it
    /// stores: a file in a snapshot of btrfs has the inode number of the one it is of.
    #[test]
    fn two_files_with_one_inode_number_are_two() {
        let of = |dev: &[u8]| {
            let numbers = [("SCHILY.dev", dev), ("SCHILY.ino", b"300")];
            pax(&[numbers[0], numbers[1], ("SCHILY.nlink", b"2")])
        };
        let tar = [
            of(b"45"),
            member(b'0', b"usr/a", b"data"),
            of(b"49"),
            member(b'0', b"snap/usr/a", b"data"),
            end(),
        ];
        let (got, _) = sound(plain(tar.concat()));
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|g| g.0.kind == Kind::File));
    }

    #[test]
    fn members_that_give_no_file_are_named_and_passed_over() {
        let tar = [
            member(b'g', b"g", b"14 comment=hi\n"),
            member(b'V', b"volume", b""),
            member(b'M', b"other", b"part of a file"),
            member(b'I', b"inode", b""),
            member(b'0', b"../up", b"data"),
            member(b'2', b"link-to-nothing", b""),
            pax(&[("GNU.sparse.major", b"1")]),
            member(b'0', b"gnu", b"data"),
            member(b'L', b"././@LongLink", &[&[b'l'; 200][..], b"\0"].concat()),
            member(b'0', &[b'l'; 100], b"long"),
            // A link's size is real only for a hard one.
            head(b'5', b"dir", 5000),
            end(),
        ];
        let (got, skips, end) = walk(plain(tar.concat()));
        let codes: Vec<_> = skips.iter().map(|s| (&s.0[..], s.1)).collect();
        assert_eq!(
            codes,
            [
                (&b"other"[..], Code::Unsupported),
                (b"inode", Code::Unsupported),
                (b"../up", Code::BadName),
                (b"link-to-nothing", Code::BadName),
                (b"gnu", Code::Unsupported),
            ]
        );
        assert_eq!(got[0].0.path.bytes(), [b'l'; 200]);
        assert_eq!(got[1].0.kind, Kind::Dir);
        assert!(end.is_ok());
    }

    /// Of a real set of Rocky Linux 10.
    #[test]
    fn star_stores_the_root_as_a_directory_with_a_name() {
        let set = include_bytes!("../tests/fixtures/star/root.star.none");
        let (got, _) = sound(plain(set.to_vec()));
        let e = &got[0].0;
        assert!(e.path.is_root() && e.kind == Kind::Dir && got.len() == 2);
        assert_eq!((e.uid, e.gid, e.mode), (0, 0, 0o555));
        assert_eq!((e.mtime.sec, e.mtime.nsec), (1_793_957_231, 8_579_949));
        let label = b"system_u:object_r:root_t:s0\0".to_vec();
        assert_eq!(e.xattrs, [(b"security.selinux".to_vec(), label)]);
        // It has a slash there always; without one it is nothing star made.
        for kind in *b"05" {
            let (got, skips, _) = walk(plain([member(kind, b"", b""), end()].concat()));
            assert_eq!((got.len(), skips[0].1), (0, Code::BadName));
        }
    }

    /// What was left of the first try in two real sets.
    const LEFT_OVER: [&[u8]; 2] = [
        include_bytes!("../tests/fixtures/star/left-over.64"),
        include_bytes!("../tests/fixtures/star/left-over.95"),
    ];

    fn no_bzip2() -> bool {
        let none = Tools::find(&TOOL_DIRS.map(Path::new)).bzip2.is_none();
        if none {
            eprintln!("skipped: bzip2 isn't installed");
        }
        none
    }

    fn pack(tar: &[u8]) -> Vec<u8> {
        let bzip2 = Tools::find(&TOOL_DIRS.map(Path::new)).bzip2.unwrap();
        let input = Range::whole(Arc::new(tar.to_vec()));
        let mut c = crate::child::Child::start(&bzip2, &["-c"], input, 1 << 30).unwrap();
        let mut out = Vec::new();
        c.read_to_end(&mut out).unwrap();
        out
    }

    /// A set with the file list NAMES.
    fn read_with(
        set: &[u8],
        names: Result<Vec<Vec<u8>>, String>,
    ) -> (Got, Skips, Result<SetEnd, SetDamage>) {
        let tools = Tools::find(&TOOL_DIRS.map(Path::new));
        match open(Arc::new(set.to_vec()), &tools) {
            Ok(r) => walk(r.with_names(Box::new(|| names))),
            Err(e) => (Vec::new(), Vec::new(), Err(e)),
        }
    }

    fn read(set: &[u8]) -> (Got, Skips, Result<SetEnd, SetDamage>) {
        read_with(set, Ok(vec![b"/x".to_vec()]))
    }

    fn loud(set: &[u8], what: &str) {
        let (_, _, end) = read(set);
        let text = end.expect_err(what).text;
        assert!(text.contains(FOLLOW), "{what}: {text}");
    }

    /// The members of a tar without its end, and a whole one that has more.
    fn two_tries() -> (Vec<u8>, Vec<u8>) {
        let tar = [member(b'0', b"a", b"12345"), member(b'0', b"b", b"6")].concat();
        let old = [&tar[..], &member(b'0', b"c", b"7"), &end()].concat();
        (tar, old)
    }

    #[test]
    fn what_a_first_try_left_behind_a_whole_set_is_no_damage() {
        if no_bzip2() {
            return;
        }
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        let whole = read(set).0;
        let same = |got: &Got| {
            let mut both = got.iter().zip(&whole);
            got.len() == whole.len() && both.all(|(g, w)| g.0 == w.0 && g.1.0 == w.1.0)
        };
        let zeros = &[0; 9][..];
        for tail in LEFT_OVER
            .iter()
            .copied()
            .chain([&LEFT_OVER.concat().repeat(2000)[..]])
        {
            for tail in [tail, &[tail, zeros].concat()] {
                let (got, skips, end) = read(&[set, tail].concat());
                assert!(skips.is_empty() && same(&got));
                let notes = end.unwrap().notes;
                let note = notes.last().unwrap();
                assert!(note.starts_with("the set is whole; ") && notes.len() < 3);
                assert!(
                    note.contains(&format!("the {} bytes after", tail.len())),
                    "{note}"
                );
            }
        }

        // Everything else is as bad as it was.
        let tail = LEFT_OVER[1];
        let (tar, old) = two_tries();
        // The stream is sound, the archive in it isn't at its end.
        for n in [0, 100, BLOCK, BLOCK + 3, 2 * BLOCK, 3 * BLOCK, tar.len()] {
            loud(&[&pack(&tar[..n]), tail].concat(), &n.to_string());
        }
        let ends = pack(&[&tar[..], &end()].concat());
        assert!(read(&[&ends[..], tail].concat()).2.is_ok());
        // Another archive, of any kind, right behind the rubbish or after it.
        let gzip = crate::gzip::tests::pack(&old);
        let afio = include_bytes!("../tests/fixtures/afio/tree.afio.none");
        let lzma = b"\x5d\0\0\x80\0\xff\xff\xff\xff\xff\xff\xff\xff\0";
        for other in [
            &pack(&old)[..],
            &gzip,
            &old,
            afio,
            lzma,
            b"\xfd7zXZ\0\0",
            b"\x89LZO\0\r\n\x1a\n",
            BZIP2_EMPTY,
        ] {
            for n in [1, 100, (64 << 10) - 300, 70_000] {
                let rubbish = vec![b'r'; n];
                loud(&[&ends[..], &rubbish, other].concat(), "another archive");
            }
        }
        // More in the archive's own stream, and what was behind it.
        let both = [&ends[..], &pack(&old)].concat();
        assert!(read(&both).2.unwrap().notes[0].contains("weren't read"));
        loud(&[&both[..], tail].concat(), "two archives");
        // A sum that is wrong, or a stream cut off.
        for i in 4..set.len() {
            let mut bad = set.to_vec();
            bad[i] ^= 0x10;
            let (got, _, end) = read(&[&bad[..], tail].concat());
            assert!(end.is_err() || same(&got), "{i}");
        }
        for n in (0..set.len()).step_by(41) {
            assert!(read(&[&set[..n], tail].concat()).2.is_err(), "{n}");
        }
    }

    #[test]
    fn a_damaged_archive_behind_a_set_is_not_taken_for_old_bytes() {
        if no_bzip2() {
            return;
        }
        let (tar, old) = two_tries();
        let ends = pack(&[&tar[..], &end()].concat());
        let (bzip2, gzip) = (pack(&old), crate::gzip::tests::pack(&old));
        // Any of the bytes it is told by.
        for i in 0..60 {
            for (good, bit) in [(&bzip2, 0), (&bzip2, 6), (&gzip, 0), (&gzip, 6)] {
                let mut bad = good.clone();
                bad[i] ^= 1 << bit;
                let (_, _, end) = read(&[&ends[..], &bad].concat());
                // Where bzip2 still takes it for one of its own, it has been
                // read, and the note is another.
                let fine = end.is_ok_and(|e| !e.notes[0].contains("weren't read"));
                assert!(!fine, "byte {i}, bit {bit}");
            }
        }
        let afio = include_bytes!("../tests/fixtures/afio/tree.afio.none");
        for (plain, at) in [(&old[..], 260), (afio, 2)] {
            let mut bad = plain.to_vec();
            bad[at] ^= 1;
            loud(&[&ends[..], &bad].concat(), "not packed");
        }
        // Three in a row, and rubbish at the end.
        let mut level = bzip2.clone();
        level[3] ^= 0x40;
        loud(&[&ends[..], &level, &bzip2].concat(), "three");
        loud(&[&ends[..], &level, b"junkjunk"].concat(), "a level");
        // Short, sound, and with rubbish on both sides of it.
        let short = crate::gzip::tests::pack(&b"300 bytes".repeat(33));
        loud(&[&ends[..], b"junk", &short, b"junk"].concat(), "short");
    }

    #[test]
    fn old_bytes_are_harmless_only_where_a_list_shows_what_is_missing() {
        if no_bzip2() {
            return;
        }
        let (tar, _) = two_tries();
        let set = [&pack(&[&tar[..], &end()].concat())[..], LEFT_OVER[1]].concat();
        assert!(read(&set).2.is_ok());
        for names in [Err("none".into()), Ok(Vec::new())] {
            let (got, _, end) = read_with(&set, names);
            let text = end.unwrap_err().text;
            assert!(got.len() == 2 && text.contains(FOLLOW), "{text}");
            assert!(text.contains("no file list"), "{text}");
        }
    }

    const BZIP2_EMPTY: &[u8] = b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0";

    #[test]
    fn what_follows_the_end_is_noted() {
        let mut tar = [end(), member(b'0', b"a", b"")].concat();
        assert_eq!(sound(plain(tar.clone())).1.notes.len(), 1);
        tar.truncate(2 * BLOCK);
        assert!(sound(plain(tar)).1.notes.is_empty());
        assert!(walk(plain(b"not a tar at all".repeat(64))).2.is_err());
    }
}
