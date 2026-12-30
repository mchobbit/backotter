//! What a file set gives, whichever format it is in: entries one after
//! another, each file's data pushed into a sink.  `afio` and `star` are the
//! two readers.  `unpack` and `check` go through whole sets; `media` takes
//! single files out of them.

use crate::codec::Tools;
use crate::entry::{self, RelPath, Time};
use crate::media::{Format, SetFile};
use crate::report::Code;
use crate::source::Source;
use crate::{afio, star};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{ErrorKind, Read};
use std::sync::Arc;

/// Where a file's data go.
pub trait DataSink {
    /// The file's next bytes.
    ///
    /// # Errors
    ///
    /// See `SinkError`.
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError>;

    /// LEN bytes the archive itself records as a hole (star's map).
    ///
    /// # Errors
    ///
    /// See `SinkError`.
    fn hole(&mut self, len: u64) -> Result<(), SinkError>;
}

/// Why a sink takes no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SinkError {
    /// This file can't be written (too big for the file system, say); the
    /// next one may be.
    File(String),
    /// Nothing more can be written (no space, a dead disk): the run ends.
    Stop(String),
}

/// Why a file's data are not all there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataError {
    /// The backup's side: damaged, cut short, or no program to unpack it.
    /// What came before it is in the sink, or nearly all of that.
    Bad(String),
    Sink(SinkError),
}

impl From<SinkError> for DataError {
    fn from(e: SinkError) -> Self {
        Self::Sink(e)
    }
}

/// How a file's data ended, when they ended well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DataEnd {
    /// The file's length, holes and all.
    pub bytes: u64,
    /// Zeros after the compressed stream: the file changed while Mondo read
    /// it, and afio filled up the difference.
    pub zero_tail: bool,
    /// Nothing in the backup could show that they were damaged: they are
    /// stored as they are, or in .lzma, which has no checksum either.
    pub unsummed: bool,
}

/// What a set has next.
pub enum Step {
    Entry(Box<entry::Entry>),
    /// What can't be restored, or only in doubt, and why: a member that gives
    /// no file (a control file, a name with `..`, a type nobody knows), or
    /// something of the entry that comes next (an ACL that makes no sense).
    /// There are no data to ask for.
    Skipped {
        name: Vec<u8>,
        code: Code,
        text: String,
    },
    /// The set's proper end.
    End(SetEnd),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetEnd {
    /// Files with more names than the set holds: the other names are in
    /// other sets, or weren't backed up.  afio only; star records no count.
    pub split_links: Vec<SplitLink>,
    /// For the report's notes (data after the set's end, say).
    pub notes: Vec<String>,
}

/// A file with more names than the set holds: those that are in the set, and
/// how many it had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitLink {
    pub names: Vec<RelPath>,
    pub nlink: u32,
}

/// The set can't be followed past OFFSET.  Everything after it is lost: a
/// reader never searches for the next header, since a file's own data can
/// look like one.  In a star set OFFSET counts what is unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetDamage {
    pub offset: u64,
    pub text: String,
}

/// Goes through a set once, from its start.
pub trait SetReader {
    /// What comes next.  Data not asked for since the last entry are passed
    /// over.  After `End` or an error it isn't called again.
    ///
    /// # Errors
    ///
    /// The archive is damaged from here on.
    fn step(&mut self) -> Result<Step, SetDamage>;

    /// The data of the entry `step` has just given, once: a `Kind::File`, or
    /// a link that `has_data`.  After `DataError::Bad` or
    /// `SinkError::File`, `step` still works wherever the archive's own
    /// headers are readable.
    ///
    /// # Errors
    ///
    /// See `DataError`.
    fn data(&mut self, out: &mut dyn DataSink) -> Result<DataEnd, DataError>;

    /// How far into the set file it is, for the progress lines.
    fn offset(&self) -> u64;
}

/// What all names of one file have in common in their headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Marks {
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: Time,
}

/// What a link to a path, with some marks, is a name of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    File(u64),
    /// A member that gives no file.
    Skipped,
    /// Two of them or more.
    Several,
}

/// The most memory `NamesByPath` takes: more than a million usual names in
/// one set.
const NAMES_MAX: usize = 256 << 20;

/// What a name takes besides its own bytes: its place in the map, and the free
/// ones that a map has when it has just grown.
const NAME_COST: usize = 192;

/// `Entry::file` for a format whose hard links give only a path.  The path
/// alone doesn't tell which file is meant: a set can have several of that
/// path, and star goes by the inode number, which a new file can get from a
/// removed one while star runs.  The marks tell, or the link isn't made.
#[derive(Debug, Default)]
pub struct NamesByPath {
    files: HashMap<(RelPath, Marks), Known>,
    /// The last number given; the first is 1.
    count: u64,
    /// What `files` takes, at most `NAMES_MAX`.
    cost: usize,
    /// Some names didn't fit.
    lacks: bool,
}

impl NamesByPath {
    /// The number of a new file: a member of its own at PATH.
    pub fn member(&mut self, path: RelPath, marks: Marks) -> u64 {
        self.count += 1;
        self.add(path, marks, Known::File(self.count));
        self.count
    }

    /// A member at PATH that can't be made.
    pub fn skipped(&mut self, path: RelPath, marks: Marks) {
        self.add(path, marks, Known::Skipped);
    }

    /// The number of the file that a link at PATH to TO is a name of.  A later
    /// link can be to PATH.
    ///
    /// # Errors
    ///
    /// Why the link can't be made: the set hasn't had such a file, it can't be
    /// made itself, or it can't be told which it is.
    pub fn link(&mut self, path: RelPath, to: &RelPath, marks: Marks) -> Result<u64, String> {
        // autorewritten
        let why = match self.files.get(&(to.clone(), marks)) {
            Some(&Known::File(file)) => {
                self.add(path, marks, Known::File(file));
                return Ok(file);
            }
            Some(Known::Skipped) => "which can't be made",
            Some(Known::Several) => {
                "and the set has several files of that name with its owner, mode and time: it \
                 can't be told which"
            }
            None if self.lacks => "and the set has too many names to remember them all",
            None => "and the set has no file of that name before it with its owner, mode and time",
        };
        Err(format!("a hard link to {}, {why}", to.show()))
    }

    /// Remembers, if there is room, that a link to PATH with these marks means
    /// WHAT.  If it has meant something else before, it can't be told any more.
    fn add(&mut self, path: RelPath, marks: Marks, what: Known) {
        // autorewritten
        let cost = self.cost + path.bytes().len() + NAME_COST;
        match self.files.entry((path, marks)) {
            Entry::Occupied(known) if *known.get() == what => {}
            Entry::Occupied(mut known) => *known.get_mut() = Known::Several,
            Entry::Vacant(place) if cost <= NAMES_MAX => {
                place.insert(what);
                self.cost = cost;
            }
            Entry::Vacant(_) => self.lacks = true,
        }
    }
}

/// The reader for SET, whose bytes are SRC.
///
/// # Errors
///
/// Only for star, whose own bytes say how it is compressed: they can't be
/// read, or the program to unpack it can't be started.
pub fn open(
    src: Arc<dyn Source>,
    set: &SetFile,
    tools: &Tools,
) -> Result<Box<dyn SetReader>, SetDamage> {
    Ok(match set.format {
        Format::Afio => Box::new(afio::Reader::new(src, set.codec, tools.clone())),
        Format::Star => Box::new(star::open(src, tools)?),
    })
}

/// All of FROM into OUT, and how many bytes that was.  What came before an
/// error is in OUT.
pub(crate) fn push(from: &mut dyn Read, out: &mut dyn DataSink) -> Result<u64, DataError> {
    // autorewritten
    let mut buf = vec![0; 64 << 10];
    let mut bytes = 0u64;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(bytes),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(DataError::Bad(e.to_string())),
        };
        out.data(&buf[..n])?;
        bytes = bytes.saturating_add(n as u64);
    }
}

/// Drops the data and counts them, holes too.
#[derive(Debug, Default)]
pub struct NullSink {
    pub bytes: u64,
}

impl DataSink for NullSink {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        self.bytes = self.bytes.saturating_add(buf.len() as u64);
        Ok(())
    }
    fn hole(&mut self, len: u64) -> Result<(), SinkError> {
        self.bytes = self.bytes.saturating_add(len);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::testing::assert_linear;
    use crate::target::testing::rel;

    fn marks(sec: i64) -> Marks {
        Marks {
            mode: 0o644,
            uid: 0,
            gid: 0,
            mtime: Time { sec, nsec: 0 },
        }
    }

    #[test]
    fn a_link_goes_to_the_one_file_with_its_marks() {
        let mut n = NamesByPath::default();
        let to_x = |n: &mut NamesByPath, sec| n.link(rel("l"), &rel("x"), marks(sec));
        let a = n.member(rel("x"), marks(5));
        assert_eq!(to_x(&mut n, 5), Ok(a));
        // One candidate is no proof: star goes by the inode number alone.
        assert!(
            to_x(&mut n, 6)
                .unwrap_err()
                .contains("no file of that name")
        );
        let mut other = marks(5);
        other.uid = 1;
        assert!(n.link(rel("l"), &rel("x"), other).is_err());
        // The path is another file for a while, and then the first again.
        let b = n.member(rel("y"), marks(6));
        assert_eq!(n.link(rel("x"), &rel("y"), marks(6)), Ok(b));
        assert_eq!(n.link(rel("x"), &rel("x"), marks(5)), Ok(a));
        assert_eq!((to_x(&mut n, 5), to_x(&mut n, 6)), (Ok(a), Ok(b)));
        n.member(rel("x"), marks(5));
        assert!(to_x(&mut n, 5).unwrap_err().contains("several"));
        n.skipped(rel("z"), marks(5));
        let why = n.link(rel("l"), &rel("z"), marks(5)).unwrap_err();
        assert!(why.contains("can't be made"), "{why}");
    }

    #[test]
    fn past_its_memory_no_name_is_kept_and_that_is_said() {
        let mut n = NamesByPath::default();
        let long = RelPath::clean(&b"ab/".repeat(1300)).unwrap();
        let first = n.member(rel("x"), marks(5));
        for i in 0..100_000 {
            n.member(long.clone(), marks(i));
        }
        assert!(n.cost <= NAMES_MAX && n.files.len() < 70_000);
        let why = n.link(rel("l"), &long, marks(99_999)).unwrap_err();
        assert!(why.contains("too many names"), "{why}");
        assert_eq!(n.link(rel("l"), &rel("x"), marks(5)), Ok(first));
        // A second file with the marks of one that is known needs no room.
        n.member(rel("x"), marks(5));
        assert!(n.link(rel("l"), &rel("x"), marks(5)).is_err());
    }

    /// Links to a path the set has over and over took a search each.
    #[test]
    fn a_path_with_very_many_files_costs_no_more_than_many_paths() {
        assert_linear(50_000, 500, &|files| {
            let files = i64::try_from(files).unwrap();
            let mut n = NamesByPath::default();
            for i in 0..files {
                n.member(rel("x"), marks(i));
            }
            for i in 0..files {
                n.link(rel("l"), &rel("x"), marks(i)).unwrap();
            }
        });
    }
}
