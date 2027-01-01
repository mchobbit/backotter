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
    use crate::codec::Codec;
    use crate::entry::Kind;
    use crate::media::Place;
    use crate::sys::testing::assert_linear;
    use crate::target::testing::rel;
    use std::cell::RefCell;
    use std::io;
    use std::path::PathBuf;

    // ---- Names

    /// No two fields alike, and none 0, so that a mixed up or lost one shows.
    fn marks(sec: i64) -> Marks {
        Marks {
            mode: 0o644,
            uid: 1,
            gid: 2,
            mtime: Time { sec, nsec: 3 },
        }
    }

    /// What PATH is a name of.  A link from a path to itself changes nothing.
    fn at(n: &mut NamesByPath, path: &str, marks: Marks) -> Result<u64, String> {
        n.link(rel(path), &rel(path), marks)
    }

    const LOST: &str = "which can't be made";
    const SEVERAL: &str = "and the set has several files of that name with its owner, mode and \
                           time: it can't be told which";
    const TOO_MANY: &str = "and the set has too many names to remember them all";
    const NONE: &str =
        "and the set has no file of that name before it with its owner, mode and time";

    /// The whole error of a link to TO, as it is shown.
    fn no_link(to: &str, why: &str) -> Result<u64, String> {
        Err(format!("a hard link to /{to}, {why}"))
    }

    #[test]
    fn members_are_counted_from_1_and_nothing_else_is() {
        // autorewritten
        let mut n = NamesByPath::default();
        assert_eq!(n.member(rel("a"), marks(5)), 1);
        assert_eq!(n.member(rel("b"), marks(5)), 2);
        n.skipped(rel("c"), marks(5));
        assert_eq!(n.link(rel("l"), &rel("a"), marks(5)), Ok(1));
        assert_eq!(n.link(rel("m"), &rel("c"), marks(5)), no_link("c", LOST));
        // Another of the same path and marks has a number of its own.
        assert_eq!(n.member(rel("a"), marks(5)), 3);
        assert_eq!(n.member(rel("d"), marks(5)), 4);
        for (path, file) in [("b", 2), ("l", 1), ("d", 4)] {
            assert_eq!(at(&mut n, path, marks(5)), Ok(file), "{path}");
        }
    }

    #[test]
    fn a_link_is_one_more_name_of_the_file_and_can_be_linked_to() {
        // autorewritten
        let mut n = NamesByPath::default();
        n.member(rel("x"), marks(5));
        n.member(rel("y"), marks(6));
        assert_eq!(n.link(rel("l"), &rel("y"), marks(6)), Ok(2));
        assert_eq!(n.link(rel("m"), &rel("l"), marks(6)), Ok(2));
        assert_eq!(at(&mut n, "m", marks(6)), Ok(2));
        // It has the marks of its file, and those only.
        assert_eq!(at(&mut n, "m", marks(5)), no_link("m", NONE));
        // The path is another file for a while, and then the first again.
        assert_eq!(n.link(rel("x"), &rel("y"), marks(6)), Ok(2));
        assert_eq!(at(&mut n, "x", marks(5)), Ok(1));
        assert_eq!(at(&mut n, "x", marks(6)), Ok(2));
        assert_eq!(n.files.len(), 5);
    }

    #[test]
    fn a_link_that_cannot_be_made_is_no_name() {
        // autorewritten
        let mut n = NamesByPath::default();
        n.skipped(rel("lost"), marks(5));
        n.member(rel("two"), marks(5));
        n.member(rel("two"), marks(5));
        for (to, why) in [("lost", LOST), ("two", SEVERAL), ("none", NONE)] {
            assert_eq!(n.link(rel("l"), &rel(to), marks(5)), no_link(to, why));
            assert_eq!(at(&mut n, "l", marks(5)), no_link("l", NONE));
        }
        assert_eq!(n.files.len(), 2);
    }

    /// One candidate is no proof: star goes by the inode number alone.
    #[test]
    fn each_of_the_marks_tells_files_of_one_path_apart() {
        // autorewritten
        let with = |change: fn(&mut Marks)| {
            let mut marks = marks(5);
            change(&mut marks);
            marks
        };
        let all = [
            with(|_| {}),
            with(|m| m.mode = 0o600),
            with(|m| m.uid = 2),
            with(|m| m.gid = 1),
            with(|m| m.mtime.sec = 6),
            with(|m| m.mtime.sec = -5),
            with(|m| m.mtime.nsec = 0),
            // As the first but for two that have changed places.
            with(|m| (m.uid, m.gid) = (2, 1)),
        ];
        let mut n = NamesByPath::default();
        for (i, &marks) in all.iter().enumerate() {
            assert_eq!(at(&mut n, "x", marks), no_link("x", NONE), "{marks:?}");
            assert_eq!(n.member(rel("x"), marks), i as u64 + 1);
        }
        for (marks, file) in all.into_iter().zip(1..) {
            assert_eq!(at(&mut n, "x", marks), Ok(file), "{marks:?}");
        }
    }

    #[test]
    fn where_two_have_one_path_and_marks_no_link_goes() {
        // autorewritten
        type Add = fn(&mut NamesByPath);
        let file: Add = |n| {
            n.member(rel("x"), marks(5));
        };
        let lost: Add = |n| n.skipped(rel("x"), marks(5));
        // File 1 is "y": see below.
        let link: Add = |n| {
            n.link(rel("x"), &rel("y"), marks(5)).unwrap();
        };
        let several = no_link("x", SEVERAL);
        for (adds, want) in [
            (&[file][..], &Ok(2)),
            (&[lost], &no_link("x", LOST)),
            (&[link], &Ok(1)),
            // The same once more is no second one.
            (&[lost, lost], &no_link("x", LOST)),
            (&[link, link], &Ok(1)),
            (&[file, file], &several),
            (&[file, lost], &several),
            (&[lost, file], &several),
            (&[file, link], &several),
            (&[link, file], &several),
            (&[lost, link], &several),
            (&[link, lost], &several),
            // Nor does a third settle it.
            (&[file, file, file], &several),
            (&[file, file, lost], &several),
            (&[file, file, link], &several),
        ] {
            let mut n = NamesByPath::default();
            n.member(rel("y"), marks(5));
            for add in adds {
                add(&mut n);
            }
            assert_eq!(at(&mut n, "x", marks(5)), *want);
            assert_eq!(at(&mut n, "y", marks(5)), Ok(1));
            assert_eq!(n.files.len(), 2);
        }
    }

    #[test]
    fn the_path_a_link_goes_to_is_shown_safely() {
        let mut n = NamesByPath::default();
        let got = n.link(rel("l"), &rel("a dir/b\n\\"), marks(5));
        assert_eq!(got, no_link(r"a dir/b\012\\", NONE));
    }

    // ---- The limit

    /// The most that names may take, and what each takes besides its bytes.
    const MOST: usize = 256 << 20;
    const EACH: usize = 192;

    /// With room for LEFT bytes more.
    fn with_room(left: usize) -> NamesByPath {
        NamesByPath {
            cost: MOST - left,
            ..NamesByPath::default()
        }
    }

    /// How many names there are, and what a link to the root gets, once the
    /// root has been added with room for LEFT bytes more: as a file (number
    /// 2), as one that can't be made, and as a link to file 1.
    fn root_added(left: usize) -> [(usize, Result<u64, String>); 3] {
        // autorewritten
        let adds: [fn(&mut NamesByPath); 3] = [
            // It has its number even if its name isn't kept.
            |n| assert_eq!(n.member(RelPath::default(), marks(5)), 2),
            |n| n.skipped(RelPath::default(), marks(5)),
            |n| assert_eq!(n.link(RelPath::default(), &rel("abc"), marks(5)), Ok(1)),
        ];
        adds.map(|add| {
            let mut n = with_room(EACH + 3 + left);
            n.member(rel("abc"), marks(5));
            add(&mut n);
            let got = n.link(rel("l"), &RelPath::default(), marks(5));
            (n.files.len(), got)
        })
    }

    #[test]
    fn a_name_is_kept_if_it_fits_to_the_byte() {
        for got in [root_added(0), root_added(EACH - 1)].concat() {
            assert_eq!(got, (1, no_link("", TOO_MANY)));
        }
        // The link that asks has no room itself, and is told all the same.
        let kept = [(2, Ok(2)), (2, no_link("", LOST)), (2, Ok(1))];
        assert_eq!(root_added(EACH), kept);
    }

    #[test]
    fn each_byte_of_a_name_counts() {
        for name in ["x", "a/b", &"long".repeat(60)] {
            let cost = EACH + name.len();
            for (left, len, want) in [(cost - 1, 0, no_link(name, TOO_MANY)), (cost, 1, Ok(1))] {
                let mut n = with_room(left);
                n.member(rel(name), marks(5));
                assert_eq!((at(&mut n, name, marks(5)), n.files.len()), (want, len));
            }
        }
    }

    #[test]
    fn what_was_there_before_the_limit_stays_and_costs_once() {
        // autorewritten
        // Room for three names of one letter, and for a fourth without its last byte.
        let mut n = with_room(4 * EACH + 3);
        let start = n.cost;
        n.member(rel("a"), marks(5));
        assert_eq!(n.cost, start + 193);
        n.skipped(rel("b"), marks(5));
        n.skipped(rel("b"), marks(5));
        assert_eq!(n.link(rel("a"), &rel("a"), marks(5)), Ok(1));
        assert_eq!(n.cost, start + 2 * 193);
        n.link(rel("c"), &rel("a"), marks(5)).unwrap();
        assert_eq!((n.cost, n.files.len()), (start + 3 * 193, 3));
        // Nothing has been left out so far.
        assert_eq!(at(&mut n, "d", marks(5)), no_link("d", NONE));

        assert_eq!(n.member(rel("d"), marks(5)), 2);
        assert_eq!((n.cost, n.files.len()), (start + 3 * 193, 3));
        // From now on a name that isn't there may be one that didn't fit.
        for name in ["d", "e"] {
            assert_eq!(at(&mut n, name, marks(5)), no_link(name, TOO_MANY));
        }
        for (name, want) in [("a", Ok(1)), ("b", no_link("b", LOST)), ("c", Ok(1))] {
            assert_eq!(at(&mut n, name, marks(5)), want);
        }
        // What didn't fit took no room, so a shorter one still can.
        n.skipped(RelPath::default(), marks(5));
        assert_eq!((n.cost, n.files.len()), (MOST, 4));
        assert_eq!(at(&mut n, "d", marks(5)), no_link("d", TOO_MANY));
        assert_eq!(n.member(rel("a"), marks(5)), 3);
        assert_eq!(at(&mut n, "a", marks(5)), no_link("a", SEVERAL));
    }

    #[test]
    fn a_second_file_of_a_known_name_needs_no_room() {
        // autorewritten
        let mut n = with_room(2 * (EACH + 1));
        n.member(rel("x"), marks(5));
        n.member(rel("y"), marks(5));
        assert_eq!(n.cost, MOST);
        n.member(rel("x"), marks(5));
        assert_eq!(at(&mut n, "x", marks(5)), no_link("x", SEVERAL));
        assert_eq!(at(&mut n, "y", marks(5)), Ok(2));
        assert_eq!(n.cost, MOST);
        // All names are still known, so this one wasn't there.
        assert_eq!(at(&mut n, "z", marks(5)), no_link("z", NONE));
    }

    /// Links to a path the set has over and over took a search each.
    #[test]
    fn a_path_with_very_many_files_costs_no_more_than_many_paths() {
        // autoreviewed: original kept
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

    // ---- Data

    /// Gives what it is told to, and notes each call.
    struct Given<'a> {
        gives: std::vec::IntoIter<io::Result<&'a str>>,
        calls: &'a RefCell<Vec<String>>,
    }

    impl Read for Given<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.calls.borrow_mut().push(format!("read {}", buf.len()));
            let bytes = self.gives.next().expect("a read after the last one")?;
            buf[..bytes.len()].copy_from_slice(bytes.as_bytes());
            Ok(bytes.len())
        }
    }

    /// Notes each call, and fails when it is given "big" or "full".
    struct Noted<'a>(&'a RefCell<Vec<String>>);

    impl DataSink for Noted<'_> {
        fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
            let text = String::from_utf8_lossy(buf);
            self.0.borrow_mut().push(format!("data {text}"));
            match &*text {
                "big" => Err(SinkError::File("too big".into())),
                "full" => Err(SinkError::Stop("no space".into())),
                _ => Ok(()),
            }
        }
        fn hole(&mut self, len: u64) -> Result<(), SinkError> {
            self.0.borrow_mut().push(format!("hole {len}"));
            Ok(())
        }
    }

    /// How `push` ends, and the calls it made.
    fn pushed(gives: Vec<io::Result<&str>>) -> (Result<u64, DataError>, Vec<String>) {
        let calls = RefCell::default();
        let mut from = Given {
            gives: gives.into_iter(),
            calls: &calls,
        };
        let end = push(&mut from, &mut Noted(&calls));
        (end, calls.into_inner())
    }

    /// A read of the buffer's 64 KiB.
    const READ: &str = "read 65536";

    #[test]
    fn data_go_on_as_they_come_until_nothing_does() {
        // autorewritten
        for (gives, bytes, calls) in [
            (&[""][..], 0, &[READ][..]),
            // The second has less, and none of the first is left in it.
            (
                &["abc", "d", ""],
                4,
                &[READ, "data abc", READ, "data d", READ],
            ),
            // Only the archive's map makes holes.
            (&["\0\0", ""], 2, &[READ, "data \0\0", READ]),
        ] {
            let (end, made) = pushed(gives.iter().map(|&bytes| Ok(bytes)).collect());
            assert_eq!(end, Ok(bytes));
            assert_eq!(made, calls);
        }
    }

    #[test]
    fn an_interrupted_read_is_made_again() {
        let again = || Err(io::Error::new(ErrorKind::Interrupted, "a signal"));
        let (end, calls) = pushed(vec![again(), again(), Ok("abc"), again(), Ok("")]);
        assert_eq!(end, Ok(3));
        assert_eq!(calls, [READ, READ, READ, "data abc", READ, READ]);
    }

    #[test]
    fn a_read_that_fails_ends_it_with_the_reader_s_words() {
        // autorewritten
        for kind in [
            ErrorKind::Other,
            ErrorKind::UnexpectedEof,
            ErrorKind::WouldBlock,
            ErrorKind::TimedOut,
        ] {
            let bad = Err(io::Error::new(kind, "a bad place"));
            let (end, calls) = pushed(vec![Ok("abc"), bad]);
            assert_eq!(end, Err(DataError::Bad("a bad place".into())));
            // What came before it is in the sink.
            assert_eq!(calls, [READ, "data abc", READ]);
        }
    }

    #[test]
    fn a_sink_that_fails_ends_it_with_its_own_error() {
        for (last, error) in [
            ("big", SinkError::File("too big".into())),
            ("full", SinkError::Stop("no space".into())),
        ] {
            let (end, calls) = pushed(vec![Ok("abc"), Ok(last), Ok("d")]);
            assert_eq!(end, Err(DataError::Sink(error)));
            assert_eq!(calls, [READ, "data abc", READ, &format!("data {last}")]);
        }
    }

    #[test]
    fn a_full_buffer_is_handed_on_whole() {
        // autorewritten
        #[derive(Default)]
        struct Keep(Vec<u8>);
        impl DataSink for Keep {
            fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
                self.0.extend_from_slice(buf);
                Ok(())
            }
            fn hole(&mut self, _: u64) -> Result<(), SinkError> {
                panic!("a hole");
            }
        }
        let data: Vec<u8> = (0..150_001u32).map(|i| (i % 251) as u8).collect();
        let mut keep = Keep::default();
        assert_eq!(push(&mut &data[..], &mut keep), Ok(150_001));
        assert!(keep.0 == data);
    }

    #[test]
    fn more_than_4_gib_are_counted_right() {
        // autorewritten
        /// So many bytes, whatever they are.
        struct Left(u64);
        impl Read for Left {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = usize::try_from(self.0).unwrap().min(buf.len());
                self.0 -= n as u64;
                Ok(n)
            }
        }
        let long = (4 << 30) + 7;
        let mut sink = NullSink::default();
        assert_eq!(push(&mut Left(long), &mut sink), Ok(long));
        assert_eq!(sink.bytes, long);
    }

    #[test]
    fn the_null_sink_counts_data_and_holes_and_stops_at_the_most() {
        // autorewritten
        let mut sink = NullSink::default();
        assert_eq!(sink.bytes, 0);
        assert_eq!(sink.data(b"abc"), Ok(()));
        assert_eq!(sink.bytes, 3);
        assert_eq!(sink.hole(5 << 32), Ok(()));
        assert_eq!(sink.bytes, (5 << 32) + 3);
        assert_eq!(sink.data(b""), Ok(()));
        assert_eq!(sink.data(b"de"), Ok(()));
        assert_eq!(sink.bytes, (5 << 32) + 5);

        for add in [
            (|s| s.data(b"abc")) as fn(&mut NullSink) -> Result<(), SinkError>,
            |s| s.hole(3),
            |s| s.hole(u64::MAX),
        ] {
            let mut sink = NullSink {
                bytes: u64::MAX - 2,
            };
            assert_eq!(add(&mut sink), Ok(()));
            assert_eq!(sink.bytes, u64::MAX);
        }
    }

    // ---- Opening a set

    /// afio's set with the file "a.z", which has DATA.
    fn afio_set(data: &str) -> Vec<u8> {
        // autorewritten
        // Magic, dev, ino, mode, uid, gid, nlink, rdev, mtime, name, size.
        let member = |mode: &str, name: &str, data: &str| {
            let (name_len, len) = (name.len() + 1, data.len());
            format!(
                "070707000001000002{mode}000000000000000001000000{:011o}{name_len:06o}{len:011o}\
                 {name}\0{data}",
                1000
            )
        };
        (member("100644", "a.z", data) + &member("000000", "TRAILER!!!", "")).into_bytes()
    }

    /// star's, not compressed, with the file "s", which has "tar".
    fn star_set() -> Vec<u8> {
        // autorewritten
        let mut set = vec![0; 4 * 512];
        // Mode, owner, group, size, time, blanks for the sum, and the type.
        let numbers = "0000644 0000000 0000000 00000000003 00000000012         0";
        for (at, field) in [(0, "s"), (100, numbers), (257, "ustar\x0000"), (512, "tar")] {
            set[at..at + field.len()].copy_from_slice(field.as_bytes());
        }
        let sum: u32 = set[..512].iter().map(|&b| u32::from(b)).sum();
        set[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        set
    }

    /// Programs that aren't there, by names that show in the error.
    fn nowhere() -> Tools {
        let program = |name: &str| Some(PathBuf::from(format!("/nowhere/{name}")));
        Tools {
            bzip2: program("my-bzip2"),
            lzop: program("my-lzop"),
            xz: program("my-xz"),
        }
    }

    const NO_BZIP2: &str = "my-bzip2 can't be started: No such file or directory (os error 2)";

    /// The files that a set gives, each with its data; or which call failed,
    /// `open` or `step`, and how.
    type Files = Result<Vec<String>, (&'static str, SetDamage)>;

    /// CALL failed at the set's start.
    fn damaged(call: &'static str, text: &str) -> Files {
        let text = text.into();
        Err((call, SetDamage { offset: 0, text }))
    }

    /// What a set gives whose bytes are SRC.
    fn given(
        format: Format,
        codec: Option<Codec>,
        tools: &Tools,
        src: impl Source + 'static,
    ) -> Files {
        // autorewritten
        let size = src.size();
        let set = SetFile {
            number: 0,
            format,
            codec,
            place: Place {
                medium: 0,
                rel: "a set".into(),
            },
            size,
            filelist: None,
            xattrs: None,
            acls: None,
        };
        let mut reader = open(Arc::new(src), &set, tools).map_err(|e| ("open", e))?;
        let mut files = Vec::new();
        loop {
            match reader.step().map_err(|e| ("step", e))? {
                Step::Entry(e) => {
                    assert_eq!(e.kind, Kind::File);
                    let calls = RefCell::default();
                    let end = match reader.data(&mut Noted(&calls)) {
                        Ok(end) => format!("{} bytes", end.bytes),
                        Err(e) => format!("{e:?}"),
                    };
                    let data = calls.into_inner().concat();
                    files.push(format!("{}: {data}, {end}", e.path.show()));
                }
                Step::Skipped { text, .. } => files.push(text),
                Step::End(end) => {
                    assert_eq!(end, SetEnd::default());
                    assert_eq!(reader.offset(), size);
                    return Ok(files);
                }
            }
        }
    }

    #[test]
    fn an_afio_set_is_read_with_the_codec_of_its_name_and_the_tools() {
        // autorewritten
        let none = &Tools::default();
        let bad = |why: &str| format!("/a: , Bad({why:?})");
        let unlike = &bad("it should be compressed, and doesn't start like that");
        let bzip2 = Some(Codec::Bzip2);
        for (codec, tools, data, want) in [
            // Without one, the end of the member's name is its own.
            (None, none, "abc", "/a.z: data abc, 3 bytes"),
            (None, &nowhere(), "BZh9", "/a.z: data BZh9, 4 bytes"),
            (Some(Codec::Gzip), none, "abc", unlike),
            (Some(Codec::Xz), none, "abc", unlike),
            // Only this one has no magic number, so its name counts.
            (Some(Codec::Lzma), none, "abc", &bad("xz isn't installed")),
            (bzip2, none, "BZh9", &bad("bzip2 isn't installed")),
            (bzip2, &nowhere(), "BZh9", &bad(NO_BZIP2)),
        ] {
            let got = given(Format::Afio, codec, tools, afio_set(data));
            assert_eq!(got, Ok(vec![want.to_owned()]), "{codec:?} {data}");
        }
    }

    #[test]
    fn a_star_set_is_opened_by_its_first_bytes_and_with_the_tools() {
        // autorewritten
        // The name says nothing here.
        for codec in [None, Some(Codec::Bzip2), Some(Codec::Lzma)] {
            let got = given(Format::Star, codec, &Tools::default(), star_set());
            assert_eq!(got, Ok(vec!["/s: data tar, 3 bytes".into()]), "{codec:?}");
            for (tools, text) in [
                (Tools::default(), "bzip2 isn't installed"),
                (nowhere(), NO_BZIP2),
            ] {
                let got = given(Format::Star, codec, &tools, b"BZh9".to_vec());
                assert_eq!(got, damaged("open", text));
            }
        }
    }

    #[test]
    fn the_reader_is_the_format_s_whatever_the_bytes_are() {
        let none = Tools::default();
        for (format, bytes, text) in [
            (Format::Afio, star_set(), "not an afio header"),
            (Format::Star, afio_set(&"x".repeat(512)), "not a tar header"),
        ] {
            assert_eq!(given(format, None, &none, bytes), damaged("step", text));
        }
    }

    #[test]
    fn only_star_reads_the_set_when_it_is_opened() {
        // autorewritten
        struct Scratched;
        impl Source for Scratched {
            fn read_at(&self, _: &mut [u8], _: u64) -> io::Result<usize> {
                Err(io::Error::other("a scratch"))
            }
            fn size(&self) -> u64 {
                1024
            }
        }
        for (format, want) in [
            (Format::Star, damaged("open", "a scratch")),
            (Format::Afio, damaged("step", "can't be read: a scratch")),
        ] {
            assert_eq!(given(format, None, &Tools::default(), Scratched), want);
        }
    }
}
