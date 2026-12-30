//! Makes the objects of the tree, each one's data and own metadata in one
//! go, and decides about holes.  docs/design/mondo-unpack.md, "Holes" and
//! "Things in the way".

use crate::acl;
use crate::entry::{Entry, Kind, RelPath, Time, show};
use crate::links::Acls;
use crate::media::Format;
use crate::meta::Later;
use crate::report::{Code, Counts, Item, Report};
use crate::set::{DataEnd, DataError, DataSink, SinkError, push};
use crate::slices::BigFile;
use crate::sys;
use crate::target::Target;
use std::fmt::Display;
use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt as _};
use std::rc::Rc;

/// Mondo's limit between a set's files and big files, in bytes on disk.  A
/// file in a set that is longer than this had holes, or it would have been
/// a big file.
pub const MONDO_BIG: u64 = 64 << 20;

/// Zero blocks of this size become holes in a file known to have had some:
/// the smallest usual block, so it never takes more room than the source.
pub const HOLE: usize = 4096;

/// What is known of a file's holes before its data come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holes {
    /// Nothing (afio): none up to `MONDO_BIG`, zero blocks after all if it
    /// turns out longer.
    Unknown,
    /// It had some (`Slice0::had_holes`).
    Had,
    /// None but the ones the archive names (star's map; a big file with all
    /// its blocks).
    AsGiven,
}

impl Holes {
    /// Of the files in a set.
    pub(crate) fn of(format: Format) -> Self {
        match format {
            Format::Afio => Self::Unknown,
            Format::Star => Self::AsGiven,
        }
    }

    /// Of a big file.
    pub(crate) fn of_big(b: &BigFile) -> Self {
        if b.had_holes {
            Self::Had
        } else {
            Self::AsGiven
        }
    }
}

/// What stops the whole run: no space, or a target that no longer works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped(pub String);

/// Gives a file's data to the sink it's handed: a closure over
/// `SetReader::data` or `slices::copy`.
pub type Fill<'a> = dyn FnMut(&mut dyn DataSink) -> Result<DataEnd, DataError> + 'a;

/// Whether E means that nothing more can be written.
fn is_fatal(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(sys::ENOSPC | sys::EDQUOT | sys::EROFS | sys::EIO)
    )
}

/// `Stopped` for E while doing WHAT to PATH, or E back where the run can go
/// on.
///
/// # Errors
///
/// The run can't go on.
pub(crate) fn unless_fatal(
    target: &Target,
    path: &RelPath,
    what: &str,
    e: io::Error,
) -> Result<io::Error, Stopped> {
    // autorewritten
    if is_fatal(&e) {
        Err(stopped(target, path, &format_args!("{what}: {e}")))
    } else {
        Ok(e)
    }
}

/// WHY, with the file system PATH is on: it is the one to look at.
fn stopped(target: &Target, path: &RelPath, why: &dyn Display) -> Stopped {
    let on = &target.mounts[target.mount_of(path)];
    Stopped(format!(
        "{}: {why} (the {} file system mounted at {} in the target)",
        path.show(),
        on.fstype,
        on.at.show()
    ))
}

/// As `unless_fatal`, for an attribute: a full file system and a value too
/// long for the object give the same error (ext4, btrfs).
///
/// # Errors
///
/// The run can't go on.
pub(crate) fn unless_full(
    target: &Target,
    path: &RelPath,
    what: &str,
    e: io::Error,
) -> Result<io::Error, Stopped> {
    // autorewritten
    /// With so much free it was the value.
    const ROOM: u64 = 1 << 20;
    let on = &target.mounts[target.mount_of(path)];
    if e.raw_os_error() == Some(sys::ENOSPC) && sys::free_bytes(&on.dir).is_ok_and(|n| n >= ROOM) {
        Ok(e)
    } else {
        unless_fatal(target, path, what, e)
    }
}

/// The root is a directory or nothing, in both commands.
pub(crate) fn root_no_dir() -> Item {
    let text = "the backup has something other than a directory as the root";
    Item::about(Code::TypeConflict, b"", text)
}

/// One object being made.
struct Job<'a> {
    target: &'a mut Target,
    later: &'a mut Later,
    report: &'a mut Report,
    e: &'a Entry,
    dir: Rc<File>,
    name: &'a [u8],
    earlier: Earlier,
}

/// Makes E below TARGET with its data (from FILL, for `Kind::File` only),
/// owner, mode, star's xattrs and times, in that order.  What can't be set
/// yet goes to LATER; what fails, to REPORT.  True if the object is there.
///
/// # Errors
///
/// The run can't go on.
pub fn put(
    target: &mut Target,
    e: &Entry,
    holes: Holes,
    fill: &mut Fill<'_>,
    later: &mut Later,
    report: &mut Report,
) -> Result<bool, Stopped> {
    // autorewritten
    if e.path.is_root() && e.kind != Kind::Dir {
        report.incomplete(root_no_dir());
        return Ok(false);
    }
    let Some((dir, name)) = way_in(target, &e.path, later, report)? else {
        return Ok(false);
    };
    let before = report.incomplete_list().items().len();
    let mut job = Job {
        target,
        later,
        report,
        e,
        dir,
        name,
        earlier: Earlier::None,
    };
    let made = match &e.kind {
        Kind::File => job.file(holes, fill)?,
        Kind::Dir => job.directory()?,
        Kind::HardLink { to } => job.hard_link(to, holes, fill)?,
        Kind::Symlink { target: to } => {
            let call = |dir: &File, name: &[u8]| sys::make_symlink(dir, name, to);
            job.counted(|c| &mut c.symlinks, &call)?
        }
        Kind::Char { major, minor } => {
            job.counted(|c| &mut c.devices, &node(0o020_000, *major, *minor))?
        }
        Kind::Block { major, minor } => {
            job.counted(|c| &mut c.devices, &node(0o060_000, *major, *minor))?
        }
        Kind::Fifo => job.counted(|c| &mut c.specials, &node(0o010_000, 0, 0))?,
        Kind::Socket => job.counted(|c| &mut c.specials, &node(0o140_000, 0, 0))?,
    };
    // Its other names, if there are any, are the same file.
    if made && e.kind != Kind::Dir {
        let mut codes = report.codes_since(before);
        codes.retain(|&c| c != Code::TypeConflict); // about the path alone
        if !codes.is_empty() {
            later.links_mut().faulty(&e.path, codes);
        }
    }
    Ok(made)
}

/// Makes a device, FIFO or socket, as the KIND bits of a mode say.  Nobody
/// else can open it before it has its own mode.
fn node(kind: u32, major: u32, minor: u32) -> impl Fn(&File, &[u8]) -> io::Result<()> {
    move |dir, name| sys::make_node(dir, name, kind | 0o600, major, minor)
}

/// A directory and a name in it.
type Place<'p> = (Rc<File>, &'p [u8]);

/// The directory PATH goes into, made if the backup doesn't have it, and its
/// name there.  `None`: there's no way, and it's on the report.
fn way_in<'p>(
    target: &mut Target,
    path: &'p RelPath,
    later: &mut Later,
    report: &mut Report,
) -> Result<Option<Place<'p>>, Stopped> {
    // autorewritten
    let place = match target.parent(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            make_parents(target, path, later).and_then(|()| target.parent(path))
        }
        place => place,
    };
    let e = match place {
        Ok(place) => return Ok(Some(place)),
        Err(e) => unless_fatal(target, path, "opening its directory", e)?,
    };
    let text = match e.raw_os_error() {
        Some(sys::ELOOP | sys::ENOTDIR) => {
            "a directory on its way is a symbolic link or no directory".into()
        }
        _ => format!("its directory: {e}"),
    };
    report.incomplete(Item::about(Code::NotCreated, path.bytes(), text));
    Ok(None)
}

/// Makes the directories above PATH that aren't there, from the top down.
/// They are root's until the backup turns out to have them.
fn make_parents(target: &mut Target, path: &RelPath, later: &mut Later) -> io::Result<()> {
    // autorewritten
    let path = path.bytes();
    for end in (0..path.len()).filter(|&i| path[i] == b'/') {
        let Ok(one) = RelPath::clean(&path[..end]) else {
            continue; // a part of a clean path is one
        };
        let (up, name) = target.parent(&one)?;
        match sys::make_dir(&up, name) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            made => made?,
        }
        sys::chown(&up, name, 0, 0)?;
        sys::chmod(&up, name, 0o755)?;
        later.parent_made(one);
    }
    Ok(())
}

/// What is in an object's place.
enum Room {
    Free,
    /// The same directory, or a mount point.
    Dir,
    /// Something that stays.
    Taken,
    /// An earlier copy, which goes.
    Old(Old),
}

#[derive(Clone, Copy)]
struct Old {
    is_dir: bool,
}

/// What became of the earlier copy, should making the new one fail.
#[derive(Clone, Copy)]
enum Earlier {
    None,
    Stays,
    Gone,
}

/// A new object's name until the one in its place is gone.
const BESIDE: &[u8] = b".bko-mondo-new";

impl Job<'_> {
    fn incomplete(&mut self, code: Code, text: impl Into<String>) {
        let item = Item::about(code, self.e.path.bytes(), text);
        self.report.incomplete(item);
    }

    fn note(&mut self, code: Code, text: impl Into<String>) {
        let item = Item::about(code, self.e.path.bytes(), text);
        self.report.note(item);
    }

    /// E is why it wasn't made.
    fn not_made(&mut self, e: io::Error) -> Result<bool, Stopped> {
        let e = unless_fatal(self.target, &self.e.path, "making it", e)?;
        self.not_there(&e.to_string());
        Ok(false)
    }

    fn not_there(&mut self, why: &str) {
        let earlier = match self.earlier {
            Earlier::None => "",
            Earlier::Stays => "; an earlier copy of the backup's is there instead",
            Earlier::Gone => "; an earlier copy of the backup's was removed for it",
        };
        self.incomplete(Code::NotCreated, format!("{why}{earlier}"));
    }

    /// Looks at the place, and says why if nothing can be made there.
    fn look(&mut self) -> Result<Room, Stopped> {
        // autorewritten
        let old = sys::open_path(&self.dir, self.name).and_then(|f| f.metadata());
        let is_dir = match old {
            Ok(m) => m.is_dir(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Room::Free),
            Err(e) => {
                self.not_made(e)?;
                return Ok(Room::Taken);
            }
        };
        if is_dir && self.e.kind == Kind::Dir {
            return Ok(Room::Dir);
        }
        if is_dir && self.target.is_mount(&self.e.path) {
            let text = "a file system is mounted in its place, so it wasn't made";
            self.incomplete(Code::TypeConflict, text);
            return Ok(Room::Taken);
        }
        Ok(Room::Old(Old { is_dir }))
    }

    /// Removes the earlier copy: the later one wins, as in afio, star and
    /// Mondo.  False: it stays, and the report says why.
    fn clear(&mut self, old: Old) -> Result<bool, Stopped> {
        // autorewritten
        self.earlier = Earlier::Stays;
        if let Err(e) = sys::remove(&self.dir, self.name, old.is_dir) {
            let in_use = matches!(
                e.raw_os_error(),
                Some(sys::ENOTEMPTY | sys::EEXIST | sys::EBUSY)
            );
            if old.is_dir && in_use {
                let text = "the backup also has a directory of that name with files in it, so it \
                            wasn't made";
                self.incomplete(Code::TypeConflict, text);
            } else {
                self.not_made(e)?;
            }
            return Ok(false);
        }
        self.earlier = Earlier::Gone;
        self.target.forget();
        // What waits for the end was the earlier copy's; not before now, or
        // a directory that stays would lose its times.
        self.later.forget(&self.e.path);
        if !self.later.replaced(&self.e.path, self.report.set) {
            let text = "too many repeated paths: it may have attributes of an earlier copy";
            self.incomplete(Code::Xattr, text);
        }
        Ok(true)
    }

    /// The new object is there, and OLD isn't.
    fn replaced(&mut self, old: Option<Old>) {
        // autorewritten
        let Some(old) = old else { return };
        let (was, now) = if old.is_dir {
            ("a directory", "something else")
        } else if self.e.kind == Kind::Dir {
            ("something else", "a directory")
        } else {
            let text = "the backup has it more than once; the last one is there";
            self.note(Code::Repeated, text);
            return;
        };
        let text = format!("the backup has it as {was} and later as {now}; the later one is there");
        self.incomplete(Code::TypeConflict, text);
    }

    /// Makes the object with CALL.  One that is to replace another is made
    /// beside it first: where it can't be made at all, the earlier copy is
    /// better than none.  False: something else stays there, which is on
    /// the report.  The inner error is CALL's, or the renaming's.
    fn place(
        &mut self,
        old: Option<Old>,
        call: &dyn Fn(&File, &[u8]) -> io::Result<()>,
    ) -> Result<io::Result<bool>, Stopped> {
        // autorewritten
        let Some(gone) = old else {
            return Ok(call(&self.dir, self.name).map(|()| true));
        };
        self.earlier = Earlier::Stays;
        let is_beside = match call(&self.dir, BESIDE) {
            Ok(()) => true,
            // The backup has that very name: the plain way then.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => return Ok(Err(e)),
        };
        let made = if !self.clear(gone)? {
            Ok(false)
        } else if is_beside {
            sys::rename(&self.dir, BESIDE, self.name).map(|()| true)
        } else {
            call(&self.dir, self.name).map(|()| true)
        };
        if matches!(made, Ok(true)) {
            self.replaced(old);
        } else if is_beside {
            self.remove_beside()?;
        }
        Ok(made)
    }

    /// The new object didn't get its name, and goes.
    fn remove_beside(&mut self) -> Result<(), Stopped> {
        let is_dir = self.e.kind == Kind::Dir;
        if let Err(e) = sys::remove(&self.dir, BESIDE, is_dir) {
            let e = unless_fatal(self.target, &self.e.path, "removing it", e)?;
            let text = format!("{} was left beside it: {e}", show(BESIDE));
            self.incomplete(Code::NotCreated, text);
        }
        Ok(())
    }

    /// Makes the object with CALL and dresses it.
    fn make(&mut self, call: &dyn Fn(&File, &[u8]) -> io::Result<()>) -> Result<bool, Stopped> {
        // autorewritten
        let old = match self.look()? {
            Room::Free => None,
            Room::Old(old) => Some(old),
            Room::Dir | Room::Taken => return Ok(false),
        };
        match self.place(old, call)? {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(e) => return self.not_made(e),
        }
        if self.e.kind != Kind::Dir {
            self.later.is_now(&self.e.path, self.e.file);
        }
        self.dress()?;
        Ok(true)
    }

    /// As `make`, and adds it to its COUNT.
    fn counted(
        &mut self,
        count: fn(&mut Counts) -> &mut u64,
        call: &dyn Fn(&File, &[u8]) -> io::Result<()>,
    ) -> Result<bool, Stopped> {
        let made = self.make(call)?;
        *count(&mut self.report.counts) += u64::from(made);
        Ok(made)
    }

    fn directory(&mut self) -> Result<bool, Stopped> {
        // autorewritten
        let is_there = match self.look()? {
            Room::Taken => false,
            Room::Dir => {
                // It takes this entry's metadata, the waiting ones too.
                self.later.forget(&self.e.path);
                self.dress()?;
                true
            }
            Room::Free | Room::Old(_) => self.make(&sys::make_dir)?,
        };
        self.report.counts.dirs += u64::from(is_there);
        Ok(is_there)
    }
}

/// What came of making a name a link.
enum Linked {
    /// Whether it's there; if not, that is on the report.
    Done(bool),
    /// The file is on the target, and no link to it can be made: this is a
    /// name of it, and what is wrong with that.
    Refused(RelPath, Vec<Code>),
    /// No name of the file is known to be there.
    Nowhere,
}

/// NAME in DIR: what it is, and its data if it's a file.
fn open_as_it_is(dir: &File, name: &[u8]) -> io::Result<(Metadata, Kind, Option<File>)> {
    // autorewritten
    let there = sys::open_path(dir, name)?;
    let m = there.metadata()?;
    let (major, minor) = sys::device_numbers(m.rdev());
    let kind = match m.mode() & 0o170_000 {
        0o100_000 => {
            let data = sys::open_read(dir, name)?;
            return Ok((m, Kind::File, Some(data)));
        }
        0o120_000 => Kind::Symlink {
            target: sys::read_symlink(dir, name)?,
        },
        0o020_000 => Kind::Char { major, minor },
        0o060_000 => Kind::Block { major, minor },
        0o010_000 => Kind::Fifo,
        0o140_000 => Kind::Socket,
        _ => return Err(io::Error::other("the first name is of an unknown type")),
    };
    Ok((m, kind, None))
}

impl Job<'_> {
    /// TO is only what the report calls the file.  What the target has of it
    /// is LATER's to say: TO can be another file by now, or one an earlier
    /// set left there.
    fn hard_link(
        &mut self,
        to: &RelPath,
        holes: Holes,
        fill: &mut Fill<'_>,
    ) -> Result<bool, Stopped> {
        // autorewritten
        if self.later.links().is_name(&self.e.path, self.e.file) {
            return Ok(true); // removing it to make room would lose it
        }
        match self.link_to_any(to)? {
            Linked::Done(made) => return Ok(made),
            Linked::Refused(one, faults) => return self.copy(&one, &faults),
            Linked::Nowhere => {}
        }
        // Then another name may be there after all.  Asked before this one is
        // made, which may be one too many itself.
        let lacks = self.later.links().lacks_some();
        if !self.e.has_data {
            if lacks {
                let text = format!(
                    "a hard link to {}, and the set has too many names to remember where that file is",
                    to.show()
                );
                self.incomplete(Code::LinkTarget, text);
            } else {
                self.no_target(to)?;
            }
            return Ok(false);
        }
        let made = self.file(holes, fill)?;
        if made && lacks {
            let text = format!(
                "a hard link to {}, and the set has too many names to remember them all: it may \
                 be a separate file where it should be one with others",
                to.show()
            );
            self.incomplete(Code::LinkTarget, text);
        }
        Ok(made)
    }

    /// The object as one more name of the first of its file's inodes that
    /// takes one: there is one a file system, where links couldn't be made
    /// between them.
    fn link_to_any(&mut self, to: &RelPath) -> Result<Linked, Stopped> {
        // autorewritten
        let mut refused = None;
        let mut n = 0;
        while let Some((one, dir)) = self.name_of_nth(n)? {
            let e = match self.link(&one, &dir)? {
                Ok(made) => {
                    if made && self.later.links().is_copy(&one) {
                        let text = format!(
                            "a hard link to {}, which had to become more than one file on this \
                             target: it is one to {}, a separate file with the same contents",
                            to.show(),
                            one.show()
                        );
                        self.note(Code::SplitLink, text);
                    }
                    return Ok(Linked::Done(made));
                }
                Err(e) => e,
            };
            let links = self.later.links_mut();
            // Now: what isn't linkable is forgotten, and they with it.
            let faults = links.faults(&one).to_vec();
            match e.raw_os_error() {
                Some(sys::EXDEV) => n += 1,
                // There are no links on that file system (FAT), or no more
                // to this inode.
                Some(sys::EPERM | sys::EMLINK | sys::EOPNOTSUPP) => links.not_linkable(&one),
                _ => return self.not_made(e).map(Linked::Done),
            }
            refused.get_or_insert(Linked::Refused(one, faults));
        }
        Ok(refused.unwrap_or(Linked::Nowhere))
    }

    /// A name of the file's Nth inode on the target, and the directory it's
    /// in.  A name that isn't there any more is forgotten: then the Nth is
    /// another inode, or the same by another name.
    fn name_of_nth(&mut self, n: usize) -> Result<Option<(RelPath, Rc<File>)>, Stopped> {
        // autorewritten
        while let Some(one) = self.later.links().name(self.e.file, n).cloned() {
            let there = self.target.parent(&one).and_then(|(dir, name)| {
                sys::open_path(&dir, name)?;
                Ok(dir)
            });
            match there {
                Ok(dir) => return Ok(Some((one, dir))),
                Err(e) => unless_fatal(self.target, &one, "opening it", e)?,
            };
            self.later.links_mut().not_there(&one);
        }
        Ok(None)
    }

    /// Nothing on the target is the file this is a name of.
    fn no_target(&mut self, to: &RelPath) -> Result<(), Stopped> {
        // autoreviewed: original kept
        let there = self
            .target
            .parent(to)
            .and_then(|(dir, name)| sys::open_path(&dir, name)?.metadata());
        let why = match there {
            Ok(m) if m.is_dir() => "which is a directory".into(),
            Ok(_) => "and what is there now is another file".into(),
            Err(e) => {
                let e = unless_fatal(self.target, to, "opening it", e)?;
                format!("which isn't there: {e}")
            }
        };
        let text = format!("a hard link to {}, {why}", to.show());
        self.incomplete(Code::LinkTarget, text);
        Ok(())
    }

    /// The object as another name of TO, which is in DIR.  The inner result
    /// is as `place`'s.
    fn link(&mut self, to: &RelPath, dir: &File) -> Result<io::Result<bool>, Stopped> {
        // autorewritten
        let old = match self.look()? {
            Room::Free => None,
            Room::Old(old) => Some(old),
            Room::Dir | Room::Taken => return Ok(Ok(false)),
        };
        let (_, name) = to.split().unwrap_or_default();
        let made = self.place(old, &|at, new| sys::make_link(dir, name, at, new))?;
        if !matches!(made, Ok(true)) {
            return Ok(made);
        }
        // The owner, mode and times are that name's, and so is what is wrong.
        self.report.counts.hard_links += 1;
        for &code in self.later.links().faults(to) {
            let item = Item::same_file(code, &self.e.path, to);
            self.report.incomplete(item);
        }
        if !self.later.linked(&self.e.path, to) {
            let text = "too many names to remember this one until its ACL is set: it may lack it";
            self.incomplete(Code::Acl, text);
        }
        Ok(made)
    }

    /// The object as one of its own, where it can't be linked to the file's
    /// other names: the target can be laid out otherwise than the source was,
    /// and have other file systems.  The data come from TO, one of those
    /// names, which has FAULTS.
    fn copy(&mut self, to: &RelPath, faults: &[Code]) -> Result<bool, Stopped> {
        // autorewritten
        let (dir, name) = match self.target.parent(to) {
            Ok(p) => p,
            Err(e) => return self.not_made(e),
        };
        let (m, kind, mut data) = match open_as_it_is(&dir, name) {
            Ok(first) => first,
            Err(e) => return self.not_made(e),
        };
        let holes = if m.blocks().saturating_mul(512) < m.len() {
            Holes::Had
        } else {
            Holes::AsGiven
        };
        // Its own header has the rest: owner, mode, times, star's xattrs.
        let e = Entry {
            kind,
            size: data.is_some().then_some(m.len()),
            ..self.e.clone()
        };
        let mut fill = |out: &mut dyn DataSink| {
            let from = data
                .as_mut()
                .ok_or_else(|| DataError::Bad("no data".into()))?;
            let bytes = push(from, out)?;
            Ok(DataEnd {
                bytes,
                ..DataEnd::default()
            })
        };
        if !put(self.target, &e, holes, &mut fill, self.later, self.report)? {
            return Ok(false);
        }
        self.later.links_mut().copied(&self.e.path);
        // Of the faults only this one came along with the data.
        if faults.contains(&Code::DataDamaged) {
            let item = Item::same_file(Code::DataDamaged, &self.e.path, to);
            self.report.incomplete(item);
        }
        let text = format!(
            "a hard link to {}, which can't be made on this target: it is a separate file with \
             the same contents",
            to.show()
        );
        self.note(Code::SplitLink, text);
        Ok(true)
    }
}

/// What of an object's metadata couldn't be set, and is on the report.
#[derive(Clone, Copy, Default)]
struct Said {
    owner: bool,
    mode: bool,
    times: bool,
}

impl Job<'_> {
    fn file(&mut self, holes: Holes, fill: &mut Fill<'_>) -> Result<bool, Stopped> {
        // autorewritten
        let old = match self.look()? {
            Room::Free => None,
            Room::Old(old) => Some(old),
            Room::Dir | Room::Taken => return Ok(false),
        };
        // Not beside it: there may be no room for the two.
        if let Some(old) = old
            && !self.clear(old)?
        {
            return Ok(false);
        }
        let file = match sys::create_file(&self.dir, self.name) {
            Ok(f) => f,
            Err(e) => return self.not_made(e),
        };
        let Some((len, unsummed)) = self.data(file, holes, fill)? else {
            return Ok(false);
        };
        self.replaced(old);
        self.later.is_now(&self.e.path, self.e.file);
        self.dress()?;
        self.report.counts.files += 1;
        self.report.counts.data(len, unsummed);
        Ok(true)
    }

    /// The data from FILL into FILE, which is new.  How many bytes they are,
    /// and whether they had no checksum; `None`: they can't be written, and
    /// the file is gone again.
    fn data(
        &mut self,
        file: File,
        holes: Holes,
        fill: &mut Fill<'_>,
    ) -> Result<Option<(u64, bool)>, Stopped> {
        // autorewritten
        let mut sink = FileSink::new(&file, holes);
        let mut end = fill(&mut sink);
        if !matches!(end, Err(DataError::Sink(_))) {
            // Also after damage: what came before it is kept.
            if let Err(e) = sink.finish() {
                end = Err(e.into());
            }
        }
        // The sink's own word, should the reader have lost it.
        if let Some(e) = sink.failed.take() {
            end = Err(e.into());
        }
        let (len, sparse, swap) = (sink.pos, sink.sparse, sink.swap);
        drop(file);
        let unsummed = match end {
            Ok(end) => {
                if let Some(want) = self.e.size.filter(|&n| n != len) {
                    let text = format!("{len} bytes instead of {want}");
                    self.incomplete(Code::DataDamaged, text);
                }
                if end.zero_tail {
                    let text = "it changed while the backup was made; it is as Mondo caught it";
                    self.note(Code::ChangedInBackup, text);
                }
                end.unsummed
            }
            Err(DataError::Bad(text)) => {
                let text = format!("{text}; the first {len} bytes are there");
                self.incomplete(Code::DataDamaged, text);
                false
            }
            Err(DataError::Sink(SinkError::File(text))) => {
                // Half of it is no use where the backup has it whole.
                let text = match sys::remove(&self.dir, self.name, false) {
                    Ok(()) => text,
                    Err(e) => format!("{text}; and the part written can't be removed: {e}"),
                };
                self.not_there(&text);
                return Ok(None);
            }
            Err(DataError::Sink(SinkError::Stop(text))) => {
                return Err(stopped(self.target, &self.e.path, &text));
            }
        };
        if swap {
            let text = "it has a swap signature, so it was written without holes";
            self.note(Code::SwapFile, text);
        } else if sparse && holes != Holes::AsGiven {
            let text = "it took less room on the source than a full file of its length, so its \
                        blocks of zeros weren't written: they are holes, where the file system \
                        can have any";
            self.note(Code::MadeSparse, text);
        }
        Ok(Some((len, unsummed)))
    }

    /// Why a call that did WHAT failed.  `None`: it didn't.
    fn why_not(&self, what: &str, did: io::Result<()>) -> Result<Option<io::Error>, Stopped> {
        did.err()
            .map(|e| unless_fatal(self.target, &self.e.path, what, e))
            .transpose()
    }

    /// Owner, mode, xattrs, times, then a look at what the file system made
    /// of them.  A change of owner clears setuid and capabilities, so it
    /// comes first.  What FAT can't do is no failure of one object.
    fn dress(&mut self) -> Result<(), Stopped> {
        // autorewritten
        let e = self.e;
        let is_dir = e.kind == Kind::Dir;
        let fat = self.target.mounts[self.target.mount_of(&e.path)].fat;
        let mut said = Said::default();

        let owned = sys::chown(&self.dir, self.name, e.uid, e.gid);
        let failure = self.why_not("setting its owner", owned)?;
        if let Some(err) = failure.filter(|_| !fat) {
            said.owner = true;
            self.owner_failed(&err.to_string(), false);
        }
        // Setuid for an owner it isn't meant for would be a hole.
        let mode = if said.owner && !is_dir {
            e.mode & 0o1777
        } else {
            e.mode & 0o7777
        };
        if !matches!(e.kind, Kind::Symlink { .. }) {
            let set = sys::chmod(&self.dir, self.name, mode);
            let failure = self.why_not("setting its mode", set)?;
            if let Some(err) = failure.filter(|_| !fat) {
                said.mode = true;
                self.incomplete(Code::Mode, format!("can't be set to {mode:04o}: {err}"));
            }
        }
        self.xattrs()?;
        let atime = e.atime.unwrap_or(e.mtime);
        if is_dir {
            // What is made in it later changes them.
            if !self.later.dir(e.path.clone(), atime, e.mtime) {
                self.incomplete(Code::Times, "too many directories to remember its times");
            }
        } else {
            let set = sys::set_times(&self.dir, self.name, atime, e.mtime);
            if let Some(err) = self.why_not("setting its times", set)? {
                said.times = true;
                self.incomplete(Code::Times, format!("can't be set: {err}"));
            }
        }

        let got = match sys::open_path(&self.dir, self.name).and_then(|f| f.metadata()) {
            Ok(m) => m,
            Err(err) => {
                let err = unless_fatal(self.target, &e.path, "looking at it", err)?;
                self.incomplete(Code::Mode, format!("can't be looked at: {err}"));
                return Ok(());
            }
        };
        self.compare(&got, mode, fat, said)
    }

    /// Reports where GOT isn't as the entry has it, but for what was SAID.
    /// MODE is the one that was asked for.
    fn compare(&mut self, got: &Metadata, mode: u32, fat: bool, said: Said) -> Result<(), Stopped> {
        // autorewritten
        let e = self.e;
        let is_dir = e.kind == Kind::Dir;
        let is_link = matches!(e.kind, Kind::Symlink { .. });
        let got_mode = got.mode() & 0o7777;
        let other_owner = (got.uid(), got.gid()) != (e.uid, e.gid);
        let other_mode = !is_link && got_mode != mode;
        if fat {
            if other_owner || other_mode {
                limited(self.target, &e.path, FAT_LIMIT, self.report);
            }
        } else {
            if other_owner && !said.owner {
                let set = if !is_dir && !is_link && mode & 0o6000 != 0 {
                    // As in `dress`; it's 1777 or nothing now.
                    sys::chmod(&self.dir, self.name, mode & 0o1777)
                } else {
                    Ok(())
                };
                // They may never have been on, as the first try failed too.
                let still_on = set.as_ref().err().filter(|_| got_mode & 0o6000 != 0);
                let (uid, gid) = (got.uid(), got.gid());
                let why = format!("the file system made it {uid}:{gid}");
                self.owner_failed(&why, still_on.is_some());
                if let Some(err) = still_on {
                    let text = format!(
                        "it is still {got_mode:04o}, as its setuid and setgid bits can't be \
                         taken off again: {err}"
                    );
                    self.incomplete(Code::Mode, text);
                }
                self.why_not("setting its mode", set)?;
            }
            if other_mode && !said.mode {
                let text = format!("the file system made it {got_mode:04o} instead of {mode:04o}");
                self.incomplete(Code::Mode, text);
            }
        }
        if !is_dir && !said.times {
            times_kept(self.target, &e.path, e.mtime, got, self.report);
        }
        Ok(())
    }

    /// WHY says what went wrong; `still_on`: its setuid and setgid bits couldn't be taken off.
    fn owner_failed(&mut self, why: &str, still_on: bool) {
        let e = self.e;
        let bits = if e.kind != Kind::Dir && e.mode & 0o6000 != 0 && !still_on {
            "; its setuid and setgid bits are left off"
        } else {
            ""
        };
        let text = format!("can't be given to {}:{}: {why}{bits}", e.uid, e.gid);
        self.incomplete(Code::Owner, text);
    }

    /// star's own.  ACLs wait: a default one would go to whatever is made
    /// in the directory later.
    fn xattrs(&mut self) -> Result<(), Stopped> {
        // autorewritten
        /// So many failures are told one by one, the others counted.
        const TOLD: usize = 8;
        let e = self.e;
        let waits = [acl::ACCESS, acl::DEFAULT, acl::XFS[0], acl::XFS[1]];
        let mut values = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        let mut more = 0;
        for (attr, value) in &e.xattrs {
            if waits.contains(&attr.as_slice()) {
                values.push((attr.clone(), value.clone()));
                continue;
            }
            let Err(err) = sys::set_xattr(&self.dir, self.name, attr, value) else {
                self.report.counts.xattrs += 1;
                continue;
            };
            let err = unless_full(self.target, &e.path, "setting an attribute", err)?;
            if failed.len() < TOLD {
                failed.push(format!("{}: {err}", show(attr)));
            } else {
                more += 1;
            }
        }
        if more > 0 {
            failed.push(format!("and {more} more"));
        }
        if !failed.is_empty() {
            self.incomplete(Code::Xattr, failed.join("; "));
        }
        let acls = Acls {
            access: e.acl_access.clone(),
            default: e.acl_default.clone(),
            values,
        };
        if !self.later.acls(&e.path, acls) {
            self.incomplete(Code::Acl, "too many ACLs to remember its own");
        }
        Ok(())
    }
}

const FAT_LIMIT: &str = "keeps no owner and no mode, and times to two seconds only";

/// One note for a file system that can't hold what a source's had, not one
/// a file.
fn limited(target: &mut Target, path: &RelPath, what: &str, report: &mut Report) {
    let i = target.mount_of(path);
    let on = &mut target.mounts[i];
    if on.noted {
        return;
    }
    on.noted = true;
    let text = format!("the {} file system mounted here {what}", on.fstype);
    report.note(Item::about(Code::FileSystemLimit, on.at.bytes(), text));
}

/// Reports a modification time that isn't the one asked for.
pub(crate) fn times_kept(
    target: &mut Target,
    path: &RelPath,
    want: Time,
    got: &Metadata,
    report: &mut Report,
) {
    // autorewritten
    let (sec, nsec) = (got.mtime(), got.mtime_nsec());
    let want_nsec = i64::from(want.nsec);
    if (sec, nsec) == (want.sec, want_nsec) {
        return;
    }
    if target.mounts[target.mount_of(path)].fat && sec.abs_diff(want.sec) <= 2 {
        limited(target, path, FAT_LIMIT, report);
    } else if sec == want.sec && nsec < want_nsec {
        limited(target, path, "doesn't keep whole nanoseconds", report);
    } else {
        let text = format!(
            "the file system made it {sec}.{nsec:09} instead of {}.{want_nsec:09}",
            want.sec
        );
        report.incomplete(Item::about(Code::Times, path.bytes(), text));
    }
}

/// As far into a file as a swap signature can be: a 64 KiB page's end.
const HEAD: usize = 64 << 10;

/// Whether HEAD has swap's magic.  It ends the first page, whose size is the
/// source's: every one there is gets tried.
fn has_swap_signature(head: &[u8]) -> bool {
    [4 << 10, 8 << 10, 16 << 10, 64 << 10].iter().any(|&page| {
        head.get(..page)
            .is_some_and(|p| p.ends_with(b"SWAPSPACE2") || p.ends_with(b"SWAP-SPACE"))
    })
}

/// N, or MOST if that is less.
fn at_most(most: usize, n: u64) -> usize {
    usize::try_from(n).map_or(most, |n| n.min(most))
}

/// Where a `FileSink` puts what it doesn't make a hole.
pub(crate) trait Out {
    /// # Errors
    ///
    /// Not all of it is there.
    fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()>;
    /// # Errors
    ///
    /// The file is as long as it was.
    fn set_len(&self, len: u64) -> io::Result<()>;
    /// Writes LEN zeros at AT.
    ///
    /// # Errors
    ///
    /// Not all of them are there.
    fn zeros(&self, mut at: u64, mut len: u64) -> io::Result<()> {
        static ZEROS: [u8; HEAD] = [0; HEAD];
        while len > 0 {
            let n = at_most(HEAD, len);
            self.write_all_at(&ZEROS[..n], at)?;
            at += n as u64;
            len -= n as u64;
        }
        Ok(())
    }
    /// Only whole ones of this many bytes can be given back.
    fn block(&self) -> u64;
    /// Gives back the room of LEN bytes at AT, to which nothing was written.
    ///
    /// # Errors
    ///
    /// They have what they had.
    fn punch(&self, at: u64, len: u64) -> io::Result<()>;
}

impl Out for File {
    fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
        FileExt::write_all_at(self, buf, at)
    }
    fn set_len(&self, len: u64) -> io::Result<()> {
        Self::set_len(self, len)
    }
    fn block(&self) -> u64 {
        // Network file systems name what they send at once, up to 1 MiB.
        sys::block_size(self).map_or(4096, |n| n.clamp(1, HEAD as u64))
    }
    fn punch(&self, at: u64, len: u64) -> io::Result<()> {
        sys::punch_hole(self, at, len)
    }
}

/// So many ranges are remembered before their room goes back, 16 bytes each.
const PUNCHES: usize = 8192;

/// Writes a file's data and decides about its holes.  The first `HEAD` bytes
/// are held back until the swap signature is known.
pub(crate) struct FileSink<'a> {
    file: &'a dyn Out,
    holes: Holes,
    /// `None` once it's written.
    head: Option<Vec<u8>>,
    /// The holes the archive names within the head: start and length.
    head_holes: Vec<(usize, usize)>,
    swap: bool,
    /// Where the next byte goes: `part`'s are counted.
    pos: u64,
    /// The start of a block that isn't whole yet.
    part: Vec<u8>,
    /// The end of what was written.
    written: u64,
    /// Zero blocks passed over in a file that may turn out to have had no
    /// holes: at most every other one of `MONDO_BIG`'s blocks.
    passed: Vec<(u64, u64)>,
    /// What is a hole for sure, and may have got room all the same: at most
    /// `PUNCHES`.
    skipped: Vec<(u64, u64)>,
    /// Whether the file system has holes, as far as it has said.
    punches: bool,
    sparse: bool,
    failed: Option<SinkError>,
}

impl DataSink for FileSink<'_> {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        // autorewritten
        self.guard(|s| {
            let Some(head) = &mut s.head else {
                return s.emit(buf);
            };
            let (now, rest) = buf.split_at(buf.len().min(HEAD - head.len()));
            head.extend_from_slice(now);
            if head.len() < HEAD {
                return Ok(());
            }
            s.settle()?;
            s.emit(rest)
        })
    }

    fn hole(&mut self, len: u64) -> Result<(), SinkError> {
        // autorewritten
        self.guard(|s| {
            let Some(head) = &mut s.head else {
                return s.pass(len);
            };
            let now = at_most(HEAD - head.len(), len);
            s.head_holes.push((head.len(), now));
            head.resize(head.len() + now, 0);
            if head.len() < HEAD {
                return Ok(());
            }
            s.settle()?;
            s.pass(len - now as u64)
        })
    }
}

impl<'a> FileSink<'a> {
    pub(crate) fn new(file: &'a dyn Out, holes: Holes) -> Self {
        // autoreviewed: original kept
        Self {
            file,
            holes,
            head: Some(Vec::new()),
            head_holes: Vec::new(),
            swap: false,
            pos: 0,
            part: Vec::new(),
            written: 0,
            passed: Vec::new(),
            skipped: Vec::new(),
            punches: true,
            sparse: false,
            failed: None,
        }
    }

    /// Nothing more is written after a failure, and it's remembered.
    fn guard(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), SinkError>,
    ) -> Result<(), SinkError> {
        if self.failed.is_none() {
            self.failed = f(self).err();
        }
        self.failed.clone().map_or(Ok(()), Err)
    }

    /// The head is all there: whether holes are allowed, then the head
    /// itself.
    fn settle(&mut self) -> Result<(), SinkError> {
        // autoreviewed: original kept
        let Some(head) = self.head.take() else {
            return Ok(());
        };
        self.swap = has_swap_signature(&head);
        let mut at = 0;
        if !self.swap {
            for (start, len) in std::mem::take(&mut self.head_holes) {
                self.emit(&head[at..start])?;
                self.pass(len as u64)?;
                at = start + len;
            }
        }
        self.emit(&head[at..])
    }

    /// The position LEN further on.
    fn after(&self, len: u64) -> Result<u64, SinkError> {
        self.pos
            .checked_add(len)
            .filter(|&n| i64::try_from(n).is_ok())
            .ok_or_else(|| SinkError::File("longer than a file can be".into()))
    }

    fn write(&mut self, buf: &[u8], at: u64) -> Result<(), SinkError> {
        self.file.write_all_at(buf, at).map_err(|e| failure(&e))?;
        self.written = self.written.max(at + buf.len() as u64);
        Ok(())
    }

    fn zeros(&mut self, at: u64, len: u64) -> Result<(), SinkError> {
        self.file.zeros(at, len).map_err(|e| failure(&e))?;
        self.written = self.written.max(at + len);
        Ok(())
    }

    /// A hole the archive names.
    fn pass(&mut self, len: u64) -> Result<(), SinkError> {
        // autoreviewed: original kept
        let end = self.after(len)?;
        if self.swap {
            self.zeros(self.pos, len)?;
        } else if len > 0 {
            self.flush_part()?;
            self.skip(self.pos, len)?;
        }
        self.pos = end;
        Ok(())
    }

    fn flush_part(&mut self) -> Result<(), SinkError> {
        let part = std::mem::take(&mut self.part);
        if part.is_empty() {
            return Ok(());
        }
        self.write(&part, self.pos - part.len() as u64)
    }

    /// The next bytes, of which zeros can become holes a block at a time.
    fn emit(&mut self, mut buf: &[u8]) -> Result<(), SinkError> {
        // autorewritten
        let end = self.after(buf.len() as u64)?;
        if self.swap || self.holes == Holes::AsGiven {
            if !buf.is_empty() {
                self.write(buf, self.pos)?;
            }
            self.pos = end;
            return Ok(());
        }
        if !self.part.is_empty() {
            let (now, rest) = buf.split_at(buf.len().min(HOLE - self.part.len()));
            self.part.extend_from_slice(now);
            self.pos += now.len() as u64;
            if self.part.len() < HOLE {
                return Ok(());
            }
            let block = std::mem::take(&mut self.part);
            self.blocks(&block, self.pos - HOLE as u64)?;
            buf = rest;
        }
        let (whole, rest) = buf.split_at(buf.len() - buf.len() % HOLE);
        self.blocks(whole, self.pos)?;
        self.part.extend_from_slice(rest);
        self.pos = end;
        Ok(())
    }

    /// Whole blocks at AT: what isn't zeros in as few writes as can be.
    fn blocks(&mut self, buf: &[u8], at: u64) -> Result<(), SinkError> {
        // autorewritten
        let zero = |block: &[u8]| block.iter().all(|&b| b == 0);
        let mut blocks = buf.chunks(HOLE).map(zero).peekable();
        let mut start = 0;
        while let Some(zero) = blocks.next() {
            let mut end = start + HOLE;
            while blocks.next_if_eq(&zero).is_some() {
                end += HOLE;
            }
            let from = at + start as u64;
            if zero {
                self.zero_run(from, (end - start) as u64)?;
            } else {
                self.write(&buf[start..end], from)?;
            }
            start = end;
        }
        Ok(())
    }

    fn zero_run(&mut self, at: u64, len: u64) -> Result<(), SinkError> {
        if self.holes == Holes::Had || at + len > MONDO_BIG {
            return self.skip(at, len);
        }
        add(&mut self.passed, at, len);
        Ok(())
    }

    /// LEN bytes at AT are a hole, and nothing is written to them.  XFS has
    /// given them room all the same, if they come soon after the end of what
    /// was written: while a file grows it sets some aside behind its end.
    fn skip(&mut self, at: u64, len: u64) -> Result<(), SinkError> {
        // autorewritten
        self.sparse = true;
        if self.punches {
            add(&mut self.skipped, at, len);
        }
        if self.skipped.len() >= PUNCHES {
            // Behind the last one more can still be set aside.
            let last = self.skipped.pop();
            self.punch(None)?;
            self.skipped.extend(last);
        }
        Ok(())
    }

    /// The room of what was skipped goes back, in whole blocks.  Without that
    /// the file is as good, but larger.  END is the file's, once nothing more
    /// is written: the block a hole ends in there has nothing else in it.
    fn punch(&mut self, end: Option<u64>) -> Result<(), SinkError> {
        // autorewritten
        if self.skipped.is_empty() {
            return Ok(());
        }
        let block = self.file.block();
        let up = |n: u64| {
            let up = n.checked_next_multiple_of(block);
            up.filter(|&n| i64::try_from(n).is_ok())
        };
        for (at, len) in std::mem::take(&mut self.skipped) {
            let stop = at + len;
            let to = if end == Some(stop) {
                up(stop).unwrap_or(stop)
            } else {
                stop - stop % block
            };
            let Some(at) = up(at).filter(|&at| at < to) else {
                continue;
            };
            let Err(e) = self.file.punch(at, to - at) else {
                continue;
            };
            // The rest of the disk isn't in order either.
            if matches!(e.raw_os_error(), Some(sys::EIO | sys::EROFS)) {
                return Err(failure(&e));
            }
            self.punches = false;
            break;
        }
        Ok(())
    }

    /// The end of the file, or of what could be read of it.
    pub(crate) fn finish(&mut self) -> Result<(), SinkError> {
        // autorewritten
        self.guard(|s| {
            if let Some(head) = s.head.take_if(|_| s.holes == Holes::Unknown) {
                // Too short for holes: one write.
                s.swap = has_swap_signature(&head);
                s.write(&head, 0)?;
                s.pos = head.len() as u64;
            }
            s.settle()?;
            s.flush_part()?;
            let passed = std::mem::take(&mut s.passed);
            if s.pos <= MONDO_BIG {
                for (at, len) in passed {
                    s.zeros(at, len)?;
                }
            } else if !passed.is_empty() {
                s.sparse = true;
                if s.punches {
                    // They come before what is known to be a hole.
                    let after = std::mem::replace(&mut s.skipped, passed);
                    for (at, len) in after {
                        add(&mut s.skipped, at, len);
                    }
                }
            }
            if s.written < s.pos {
                s.file.set_len(s.pos).map_err(|e| failure(&e))?;
            }
            s.punch(Some(s.pos))
        })
    }
}

/// LEN bytes at AT to ALL, together with the last if they come right after it.
fn add(all: &mut Vec<(u64, u64)>, at: u64, len: u64) {
    match all.last_mut() {
        Some((start, n)) if *start + *n == at => *n += len,
        _ => all.push((at, len)),
    }
}

fn failure(e: &io::Error) -> SinkError {
    if is_fatal(e) {
        SinkError::Stop(e.to_string())
    } else {
        SinkError::File(format!("can't be written: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md5::Md5;
    use crate::media::Medium;
    use crate::meta::{Names, finish};
    use crate::room::Volume;
    use crate::target::testing::{Tmp, as_root, mount_tmpfs, rel, run, target, unchecked};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// The directory of `as_root` for the test this stands in; the first copy of the test
    /// ends here.
    macro_rules! inside {
        () => {{
            fn here() {}
            let name = std::any::type_name_of_val(&here);
            let name = name.strip_suffix("::here").unwrap();
            let Some(tmp) = as_root(name.split_once("::").unwrap().1) else {
                return;
            };
            tmp
        }};
    }

    const THEN: i64 = 1_000_000_000;

    fn entry(path: &str, kind: Kind) -> Entry {
        // autorewritten
        Entry {
            path: rel(path),
            kind,
            file: None,
            has_data: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            mtime: Time { sec: THEN, nsec: 0 },
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None,
        }
    }

    fn file(path: &str) -> Entry {
        entry(path, Kind::File)
    }

    fn dir(path: &str) -> Entry {
        entry(path, Kind::Dir)
    }

    fn link(path: &str, to: &str) -> Entry {
        entry(path, Kind::HardLink { to: rel(to) })
    }

    fn symlink(path: &str, to: &[u8]) -> Entry {
        let target = to.to_vec();
        entry(path, Kind::Symlink { target })
    }

    /// A device that no kernel can make, whoever asks.
    fn impossible(path: &str) -> Entry {
        let (major, minor) = (1 << 12, 0);
        entry(path, Kind::Char { major, minor })
    }

    /// An ACL with a user that the restored system doesn't have.
    fn stranger() -> Vec<crate::entry::AclEntry> {
        acl::tests::acl("u::6,u:nobody-has-it:4,g::4,m::4,o::4")
    }

    /// What the system says about error E.
    fn os(e: i32) -> String {
        io::Error::from_raw_os_error(e).to_string()
    }

    /// Makes what is at PATH immutable.  Only the real root can, and not everywhere.
    fn fix(path: &Path) -> bool {
        let done = Command::new("chattr").arg("+i").arg(path).output();
        let fixed = done.is_ok_and(|o| o.status.success());
        if !fixed {
            eprintln!("not tried: `chattr +i` doesn't work here");
        }
        fixed
    }

    /// For `Fill`: something puts a link to TO in the new file's place, PATH.
    fn swapped(
        path: PathBuf,
        to: &str,
    ) -> impl FnMut(&mut dyn DataSink) -> Result<DataEnd, DataError> {
        move |_| {
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(to, &path).unwrap();
            Ok(DataEnd::default())
        }
    }

    const ENOENT: i32 = 2;
    const EACCES: i32 = 13;
    const EISDIR: i32 = 21;
    const EFBIG: i32 = 27;

    struct World {
        target: Target,
        later: Later,
        report: Report,
        holes: Holes,
        /// `Entry::file` of the last member of each path.
        files: BTreeMap<RelPath, u64>,
    }

    impl World {
        /// On one tmpfs of 16 MiB.
        fn new(t: &Tmp) -> Self {
            Self::on(target(t))
        }

        fn on(target: Target) -> Self {
            Self {
                target,
                later: Later::default(),
                report: Report::default(),
                holes: Holes::Unknown,
                files: BTreeMap::new(),
            }
        }

        /// On a tmpfs of 16 MiB at each of AT, the first of them the target's own.
        fn across(t: &Tmp, at: &[&str]) -> Self {
            Self::across_sized(t, at, "size=16m,mode=755")
        }

        fn across_sized(t: &Tmp, at: &[&str], options: &str) -> Self {
            let top = t.0.join("t");
            for at in at {
                mount_tmpfs(&top.join(at), options);
            }
            Self::on(Target::open(&top, &[]).unwrap())
        }

        fn at(&self, p: &str) -> PathBuf {
            self.target.path.join(p)
        }

        fn meta(&self, p: &str) -> Metadata {
            self.at(p).symlink_metadata().unwrap()
        }

        fn ino(&self, p: &str) -> u64 {
            self.meta(p).ino()
        }

        fn mode(&self, p: &str) -> u32 {
            self.meta(p).mode() & 0o7777
        }

        fn read(&self, p: &str) -> Vec<u8> {
            fs::read(self.at(p)).unwrap()
        }

        /// How many things are in the directory P.
        fn count(&self, p: &str) -> usize {
            fs::read_dir(self.at(p)).unwrap().count()
        }

        fn xattr(&self, name: &[u8], attr: &[u8]) -> Option<Vec<u8>> {
            sys::get_xattr(self.target.root(), name, attr).unwrap()
        }

        /// E as it is.
        fn just_put(&mut self, e: &Entry, fill: &mut Fill<'_>) -> Result<bool, Stopped> {
            let (later, report) = (&mut self.later, &mut self.report);
            put(&mut self.target, e, self.holes, fill, later, report)
        }

        /// E with the number that a reader gives it.
        fn fill(&mut self, e: &Entry, fill: &mut Fill<'_>) -> Result<bool, Stopped> {
            let file = e.file.or_else(|| match &e.kind {
                Kind::HardLink { to } => self.files.get(to).copied(),
                _ => Some(self.files.values().max().map_or(0, |n| n + 1)),
            });
            if let Some(file) = file {
                self.files.insert(e.path.clone(), file);
            }
            self.just_put(&Entry { file, ..e.clone() }, fill)
        }

        fn try_put(&mut self, e: &Entry) -> Result<bool, Stopped> {
            self.fill(e, &mut |out| {
                out.data(b"data")?;
                Ok(DataEnd {
                    bytes: 4,
                    ..DataEnd::default()
                })
            })
        }

        fn put(&mut self, e: &Entry) -> bool {
            self.try_put(e).unwrap()
        }

        /// E, of whose data only these come.
        fn put_damaged(&mut self, e: &Entry, data: &[u8]) -> bool {
            let made = self.fill(e, &mut |out| {
                out.data(data)?;
                Err(DataError::Bad("a wrong CRC".into()))
            });
            made.unwrap()
        }

        /// F with the job for E in DIR, whatever that is.
        fn job<T>(&mut self, dir: Rc<File>, e: &Entry, f: impl FnOnce(&mut Job<'_>) -> T) -> T {
            // autorewritten
            f(&mut Job {
                target: &mut self.target,
                later: &mut self.later,
                report: &mut self.report,
                e,
                dir,
                name: e.path.bytes(),
                earlier: Earlier::None,
            })
        }

        fn finish(&mut self) {
            let mut names = Names::default();
            finish(&mut self.target, &self.later, &mut names, &mut self.report).unwrap();
        }

        fn codes(&self) -> Vec<Code> {
            let l = self.report.incomplete_list().items();
            l.iter().map(|i| i.code).collect()
        }

        fn notes(&self) -> Vec<Code> {
            let l = self.report.note_list().items();
            l.iter().map(|i| i.code).collect()
        }

        /// The lines from the Nth on, and all the notes.
        fn said(&self, n: usize) -> Vec<String> {
            lines(&self.report.incomplete_list().items()[n..])
        }

        fn noted(&self) -> Vec<String> {
            lines(self.report.note_list().items())
        }
    }

    fn lines(items: &[Item]) -> Vec<String> {
        let line = |i: &Item| {
            let path = i.path.as_deref().unwrap();
            format!("{} {}: {}", i.code.name(), path.escape_ascii(), i.text)
        };
        items.iter().map(line).collect()
    }

    const TWICE: &str = "the backup has it more than once; the last one is there";
    const STAYS: &str = "; an earlier copy of the backup's is there instead";
    const GONE: &str = "; an earlier copy of the backup's was removed for it";

    /// xorshift, so that each run is the same.
    struct Dice(u64);

    impl Dice {
        fn new() -> Self {
            Self(0x9e37_79b9_7f4a_7c15)
        }

        /// Less than N.
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        fn one_of<T: Copy>(&mut self, all: &[T]) -> T {
            all[usize::try_from(self.next(all.len() as u64)).unwrap()]
        }
    }

    // What becomes of an entry.

    #[test]
    fn every_kind_comes_back_with_its_owner_mode_and_times() {
        // autorewritten
        let mut w = World::new(&inside!());
        let mut f = file("f");
        (f.uid, f.gid, f.mode) = (1000, 65534, 0o6755);
        (f.mtime.sec, f.mtime.nsec) = (-5, 250_000_001);
        f.atime = Some(Time { sec: 7, nsec: 8 });
        f.xattrs = vec![
            (b"user.a".to_vec(), b"\0v".to_vec()),
            // cap_net_raw=ep, as in the real backup.
            (
                b"security.capability".to_vec(),
                b"\x01\0\0\x02\0\x20\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
            ),
        ];
        // Its other name's own header changes nothing.
        assert!(w.put(&f) && w.put(&link("h", "f")));
        assert_eq!(w.ino("h"), w.ino("f"));
        let m = w.meta("f");
        assert_eq!((m.uid(), m.gid(), m.mode()), (1000, 65534, 0o106_755));
        assert_eq!((m.mtime(), m.mtime_nsec()), (-5, 250_000_001));
        assert_eq!((m.atime(), m.atime_nsec()), (7, 8));
        for (a, v) in &f.xattrs {
            assert_eq!(w.xattr(b"f", a).as_ref(), Some(v), "{}", show(a));
        }

        let to = b"/a\xff/../x";
        let mut sym = symlink("l", to);
        (sym.uid, sym.gid, sym.mode) = (5, 6, 0o777);
        assert!(w.put(&sym));
        let m = w.meta("l");
        assert_eq!((m.uid(), m.gid()), (5, 6));
        // Without an atime of its own it gets the other.
        assert_eq!((m.atime(), m.mtime()), (THEN, THEN));
        let got = fs::read_link(w.at("l")).unwrap();
        assert_eq!(got.as_os_str().as_bytes(), to);

        for (n, kind, mode) in [("p", Kind::Fifo, 0o010_640), ("s", Kind::Socket, 0o140_640)] {
            let mut e = entry(n, kind);
            (e.mode, e.uid) = (0o640, 3);
            assert!(w.put(&e));
            let m = w.meta(n);
            assert_eq!((m.mode(), m.uid(), m.mtime()), (mode, 3, THEN));
        }
        assert!(w.put(&dir("d")) && w.put(&dir("d")));
        assert_eq!(w.codes(), []);
        assert_eq!(w.notes(), []);

        // A device needs the real root; without it, it's on the report.
        let devices = [
            ("null", Kind::Char { major: 1, minor: 3 }, 0o020_644, 0x103),
            ("loop", Kind::Block { major: 7, minor: 0 }, 0o060_644, 0x700),
        ];
        let mut made = 0;
        for (n, kind, mode, number) in devices {
            if w.put(&entry(n, kind)) {
                made += 1;
                assert_eq!((w.meta(n).mode(), w.meta(n).rdev()), (mode, number));
            } else {
                assert_eq!(w.codes().last(), Some(&Code::NotCreated));
                assert!(!w.at(n).exists());
            }
        }
        assert_eq!(w.codes().len(), 2 - made);
        let n = w.report.counts;
        assert_eq!((n.files, n.dirs, n.symlinks, n.hard_links), (1, 2, 1, 1));
        assert_eq!((n.specials, n.devices, n.xattrs), (2, made as u64, 2));
        assert_eq!((n.bytes, n.unsummed, n.unsummed_bytes), (4, 0, 0));
    }

    #[test]
    fn an_owner_that_cannot_be_set_takes_setuid_with_it() {
        // autorewritten
        let mut w = World::new(&inside!());
        // -1 is "leave it" to the kernel, which then says that it worked.
        let no = u32::MAX;
        for (n, kind, uid, gid, mode, left) in [
            ("a", Kind::File, no, 7, 0o4755, 0o755),
            ("b", Kind::File, 5, no, 0o7711, 0o1711),
            ("g", Kind::File, 5, no, 0o2711, 0o711),
            ("h", Kind::File, no, 0, 0o6000, 0),
            ("c", Kind::Fifo, no, no, 0o640, 0o640),
            // Of a directory these bits give nobody any rights.
            ("d", Kind::Dir, no, 0, 0o2755, 0o2755),
        ] {
            let bits = match (&kind, mode & 0o6000) {
                (Kind::Dir, _) | (_, 0) => "",
                _ => "; its setuid and setgid bits are left off",
            };
            let e = Entry {
                uid,
                gid,
                mode,
                ..entry(n, kind)
            };
            let before = w.codes().len();
            assert!(w.put(&e));
            let or_0 = |id| if id == no { 0 } else { id };
            let got = format!("{}:{}", or_0(uid), or_0(gid));
            let why = format!("the file system made it {got}{bits}");
            let want = format!("owner {n}: can't be given to {uid}:{gid}: {why}");
            assert_eq!(w.said(before), [want]);
            assert_eq!(w.mode(n), left, "{n}");
        }
        // A link has no mode to take them from.
        let mut l = symlink("l", b"a");
        (l.uid, l.mode) = (no, 0o6777);
        assert!(w.put(&l));
        assert_eq!(w.codes(), [Code::Owner; 7]);
        assert_eq!(w.mode("a"), 0o755);

        let mut e = file("e");
        (e.uid, e.mode) = (4_000_000_000, 0o4755);
        assert!(w.put(&e));
        if w.meta("e").uid() == 0 {
            // The real root can.
            let said = format!(
                "owner e: can't be given to 4000000000:0: {}; its setuid and setgid bits are left off",
                os(sys::EINVAL)
            );
            assert_eq!(w.said(7), [said]);
            assert_eq!(w.mode("e"), 0o755);
        }
    }

    /// The file system took the owner and gave another, and then the bits can't be taken
    /// off again, as the file went meanwhile.
    #[test]
    fn setuid_that_stays_for_another_owner_is_told() {
        let t = Tmp::new("write-setuid-that-stays");
        let mut w = World::on(unchecked(&t.0));
        let off = "; its setuid and setgid bits are left off";
        let still = |mode| {
            let why = "as its setuid and setgid bits can't be taken off again";
            Some(format!("it is still {mode}, {why}: {}", os(ENOENT)))
        };
        // What was asked for, what the first try gave, and whether it was told that it failed.
        for (n, mode, gave, failed, end, more) in [
            ("a", 0o4755, 0o4755, false, "", still("4755")),
            ("b", 0o2711, 0o2711, false, "", still("2711")),
            ("c", 0o6755, 0o600, true, off, None),
            ("d", 0o755, 0o755, false, "", None),
        ] {
            let path = w.at(n);
            fs::write(&path, "").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(gave)).unwrap();
            let got = fs::metadata(&path).unwrap();
            fs::remove_file(&path).unwrap();
            assert_eq!(got.mode() & 0o7777, gave);
            let (uid, gid) = (got.uid(), got.gid());
            let e = Entry {
                uid: uid + 1,
                gid,
                mode,
                ..file(n)
            };
            let said = Said {
                mode: failed,
                times: true,
                ..Said::default()
            };
            let (before, top) = (w.codes().len(), w.target.root().clone());
            w.job(top, &e, |job| job.compare(&got, mode, false, said).unwrap());
            let why = format!("the file system made it {uid}:{gid}{end}");
            let owner = format!("owner {n}: can't be given to {}:{gid}: {why}", uid + 1);
            let more = more.map(|m| format!("mode {n}: {m}"));
            let want: Vec<_> = [owner].into_iter().chain(more).collect();
            assert_eq!(w.said(before), want);
        }
    }

    /// Each of the calls that dress a file fails, as it went meanwhile: that is told in
    /// the order in which they come, and none keeps back the next.
    #[test]
    fn whatever_cannot_be_set_is_told_and_the_rest_goes_on() {
        // autorewritten
        let t = inside!();
        let mut w = World::new(&t);
        let mut e = file("f");
        (e.uid, e.gid, e.mode) = (5, 6, 0o7755);
        e.xattrs = vec![(b"user.a".to_vec(), b"v".to_vec())];
        let path = w.at("f");
        let mut vanish = |out: &mut dyn DataSink| {
            out.data(b"abc")?;
            fs::remove_file(&path).unwrap();
            Ok(DataEnd::default())
        };
        assert!(w.fill(&e, &mut vanish).unwrap());
        let no = os(ENOENT);
        let want = [
            format!(
                "owner f: can't be given to 5:6: {no}; its setuid and setgid bits are left off"
            ),
            format!("mode f: can't be set to 1755: {no}"),
            format!("xattr f: user.a: {no}"),
            format!("times f: can't be set: {no}"),
            format!("mode f: can't be looked at: {no}"),
        ];
        assert_eq!(w.said(0), want);
        // FAT has neither of the first two.
        w.target.mounts[0].fat = true;
        assert!(w.fill(&e, &mut vanish).unwrap());
        assert_eq!(w.said(5), want[2..]);
        assert_eq!(w.notes(), []);
        assert_eq!((w.report.counts.files, w.report.counts.xattrs), (2, 0));

        // A directory keeps its bits, whoever owns it.
        let mut w = World::new(&t);
        let mut e = dir("d");
        (e.uid, e.mode) = (5, 0o2755);
        let top = w.target.root().clone();
        w.job(top, &e, |job| job.dress().unwrap());
        let want = [
            format!("owner d: can't be given to 5:0: {no}"),
            format!("mode d: can't be set to 2755: {no}"),
            format!("mode d: can't be looked at: {no}"),
        ];
        assert_eq!(w.said(0), want);

        // One that is there and takes nothing: what it has instead is no more news.  Only
        // the real root can have one.
        let path = w.at("i");
        let mut fixed = false;
        e.path = rel("i");
        e.kind = Kind::File;
        e.xattrs = vec![(b"user.a".to_vec(), b"v".to_vec())];
        let made = w.fill(&e, &mut |_| {
            fixed = fix(&path);
            Ok(DataEnd::default())
        });
        assert!(made.unwrap());
        if fixed {
            let no = os(sys::EPERM);
            let want = [
                format!(
                    "owner i: can't be given to 5:0: {no}; its setuid and setgid bits are left off"
                ),
                format!("mode i: can't be set to 0755: {no}"),
                format!("xattr i: user.a: {no}"),
                format!("times i: can't be set: {no}"),
            ];
            assert_eq!(w.said(3), want);
        }

        // A time that no file can have is told once.
        let mut e = file("g");
        e.mtime.nsec = 1_000_000_000;
        let before = w.codes().len();
        assert!(w.put(&e));
        let why = os(sys::EINVAL);
        assert_eq!(w.said(before), [format!("times g: can't be set: {why}")]);
    }

    /// The mode goes where the link leads, and the look at the end finds the link's own.
    #[test]
    fn what_has_another_mode_in_the_end_is_told() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("other")));
        let mut e = file("f");
        // All but the first bit is as it should be.
        e.mode = 0o4777;
        let path = w.at("f");
        assert!(w.fill(&e, &mut swapped(path, "other")).unwrap());
        let want = "mode f: the file system made it 0777 instead of 4777";
        assert_eq!(w.said(0), [want]);
        assert_eq!(w.mode("other"), 0o4777);
    }

    #[test]
    fn eight_attributes_that_cannot_be_set_are_told_by_name() {
        // autorewritten
        let mut w = World::new(&inside!());
        for (n, bad) in [("a", 7), ("b", 8), ("c", 9), ("d", 11)] {
            let mut e = file(n);
            let name = |i: usize| format!("bogus.{i}").into_bytes();
            e.xattrs = (0..bad).map(|i| (name(i), Vec::new())).collect();
            e.xattrs.insert(3, (b"user.good".to_vec(), b"v".to_vec()));
            assert!(w.put(&e));
            let one = |i| format!("bogus.{i}: {}", os(sys::EOPNOTSUPP));
            let mut all: Vec<_> = (0..bad.min(8)).map(one).collect();
            if bad > 8 {
                all.push(format!("and {} more", bad - 8));
            }
            let want = format!("xattr {n}: {}", all.join("; "));
            assert_eq!(w.said(w.codes().len() - 1), [want]);
            assert_eq!(w.xattr(n.as_bytes(), b"user.good").unwrap(), b"v");
        }
        assert_eq!((w.codes().len(), w.report.counts.xattrs), (4, 4));
    }

    #[test]
    fn an_attribute_without_room_stops_the_run_only_on_a_full_file_system() {
        // autorewritten
        let t = inside!();
        let w = World::across(&t, &["", "boot"]);
        let full = |path, code| {
            let e = io::Error::from_raw_os_error(code);
            unless_full(&w.target, &rel(path), "x", e)
        };
        // The value was too long for the file.
        assert!(full("boot/a", sys::ENOSPC).is_ok());
        assert!(full("boot/a", sys::EIO).is_err() && full("boot/a", sys::EDQUOT).is_err());
        let most = vec![1; (16 << 20) - (512 << 10)];
        fs::write(w.at("boot/a"), &most).unwrap();
        assert!(full("boot/a", sys::ENOSPC).is_err());
        assert!(full("boot/a", sys::EPERM).is_ok());
        // The other one has room.
        assert!(full("a", sys::ENOSPC).is_ok());

        // The same of a real one: this tmpfs has no more than 20 KiB for attributes.
        let top = t.0.join("small");
        mount_tmpfs(&top, "size=16m,nr_inodes=20");
        let mut w = World::on(Target::open(&top, &[]).unwrap());
        let mut e = file("a");
        e.xattrs = vec![(b"user.big".to_vec(), vec![1; 60_000])];
        assert!(w.put(&e));
        let no = os(sys::ENOSPC);
        assert_eq!(w.said(0), [format!("xattr a: user.big: {no}")]);
        let end = w.fill(&e, &mut |out| {
            out.data(&most)?;
            Ok(DataEnd::default())
        });
        let Stopped(why) = end.unwrap_err();
        let want = format!("/a: setting an attribute: {no} (the tmpfs file system mounted at ");
        assert_eq!(why, want + "/ in the target)");
    }

    // What is there already.

    #[test]
    fn what_is_in_the_way_goes_or_stays_as_the_design_says() {
        // autorewritten
        let mut w = World::new(&inside!());
        // A link and then a file of its name: the link's target is left be.
        assert!(w.put(&file("victim")));
        assert!(w.put(&symlink("x", b"victim")));
        assert!(w.put(&file("x")));
        assert!(w.meta("x").is_file());
        assert_ne!(w.ino("x"), w.ino("victim"));
        assert_eq!(w.codes(), []);
        assert_eq!(w.noted(), [format!("repeated x: {TWICE}")]);

        // Two times the same directory: nothing to say.
        let mut d = dir("d");
        d.mode = 0o1777;
        assert!(w.put(&dir("d")) && w.put(&d));
        assert_eq!(w.mode("d"), 0o1777);
        assert_eq!(w.notes().len(), 1);

        // A directory with something in it stays, and keeps its times; an
        // empty one goes.
        assert!(w.put(&file("d/f")));
        assert!(!w.put(&symlink("d", b"/")));
        assert!(!w.put(&file("d")));
        assert!(!w.put(&link("d", "victim")));
        assert!(w.at("d/f").exists());
        assert_eq!((w.count("d"), w.count("")), (1, 3));
        let full =
            "the backup also has a directory of that name with files in it, so it wasn't made";
        assert_eq!(w.said(0), vec![format!("type_conflict d: {full}"); 3]);
        assert!(w.put(&dir("e")));
        assert!(w.put(&file("e")));
        // That is about the path, not the file.
        assert!(w.put(&link("e2", "e")));
        assert!(w.put(&dir("e")));
        assert!(w.meta("e").is_dir());
        assert_eq!(
            w.said(3),
            [
                "type_conflict e: the backup has it as a directory and later as something else; \
                 the later one is there",
                "type_conflict e: the backup has it as something else and later as a directory; \
                 the later one is there",
            ]
        );
        assert_eq!(w.notes().len(), 1);

        // The root is a directory or nothing.
        assert!(!w.put(&symlink(".", b"/etc")) && !w.put(&file(".")));
        assert!(w.put(&dir(".")));
        let root = "the backup has something other than a directory as the root";
        assert_eq!(w.said(5), vec![format!("type_conflict : {root}"); 2]);
        w.finish();
        assert_eq!(w.meta("d").mtime(), THEN);
    }

    #[test]
    fn a_link_to_nothing_says_what_is_there_instead() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("x")) && w.put(&dir("d")));
        // A link to its own name, which afio loses.
        let was = w.ino("x");
        assert!(w.put(&link("x", "x")));
        assert_eq!((w.ino("x"), w.read("x")), (was, b"data".to_vec()));
        assert_eq!(w.report.counts.hard_links, 0);

        assert!(!w.put(&link("y", "gone")));
        assert!(!w.put(&link("y", "d")));
        let mut other = link("y", "x");
        other.file = Some(99);
        assert!(!w.put(&other));
        let gone = os(ENOENT);
        assert_eq!(
            w.said(0),
            [
                &format!("link_target y: a hard link to /gone, which isn't there: {gone}"),
                "link_target y: a hard link to /d, which is a directory",
                "link_target y: a hard link to /x, and what is there now is another file",
            ]
        );
        // With data it is a file, and nothing is missing.
        other.has_data = true;
        w.holes = Holes::Had;
        let made = w.fill(&other, &mut |out| {
            out.data(&[0; 8192])?;
            Ok(DataEnd::default())
        });
        assert!(made.unwrap());
        assert_eq!((w.codes().len(), w.read("y")), (3, vec![0; 8192]));
        assert_eq!(
            (w.meta("y").blocks(), w.notes()),
            (0, vec![Code::MadeSparse])
        );

        // One of the names is no longer there: the other one is as good.
        assert!(w.put(&file("m")) && w.put(&link("n", "m")));
        fs::remove_file(w.at("m")).unwrap();
        assert!(w.put(&link("o", "m")));
        assert_eq!(w.ino("o"), w.ino("n"));
        assert_eq!((w.codes().len(), w.notes().len()), (3, 1));

        // Something else has its only name.
        assert!(w.put(&file("p")));
        fs::remove_file(w.at("p")).unwrap();
        fs::create_dir(w.at("p")).unwrap();
        assert!(!w.put(&link("q", "p")));
        // Nothing has it: what still waited for the file is a loss too.
        let mut r = file("r");
        r.acl_access = stranger();
        assert!(w.put(&r));
        fs::remove_file(w.at("r")).unwrap();
        assert!(!w.put(&link("s", "r")));
        w.finish();
        let lost = "the backup has attributes for it, but it wasn't restored";
        let want = [
            "not_created q: the first name is of an unknown type".into(),
            format!("link_target s: a hard link to /r, which isn't there: {gone}"),
            format!("no_such_path r: {lost}: {gone}"),
        ];
        assert_eq!(w.said(3), want);
    }

    #[test]
    fn an_earlier_copy_goes_only_when_the_later_one_is_there() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("a")) && w.put(&link("a2", "a")));
        assert!(!w.put(&impossible("new")) && !w.put(&impossible("a")));
        assert_eq!(w.read("a"), b"data");
        assert!(w.put(&dir("d")));
        assert!(!w.put(&impossible("d")));
        assert!(w.meta("d").is_dir());
        let no = "no such device number: 4096:0";
        let want = [
            format!("not_created new: {no}"),
            format!("not_created a: {no}{STAYS}"),
            format!("not_created d: {no}{STAYS}"),
        ];
        assert_eq!(w.said(0), want);
        // Nothing is wrong with the one that stays.
        assert!(w.put(&link("a3", "a2")));
        assert_eq!((w.ino("a3"), w.codes().len()), (w.ino("a"), 3));

        // A file's room is needed first, and then nothing is left.
        let made = w.fill(&file("a"), &mut |out| {
            out.hole(u64::MAX)?;
            Ok(DataEnd::default())
        });
        assert!(!made.unwrap() && !w.at("a").exists());
        let long = "longer than a file can be";
        assert_eq!(w.said(3), [format!("not_created a: {long}{GONE}")]);
        assert_eq!(w.notes(), []);
        // The old one's other name isn't the backup's later file.
        assert_eq!(w.read("a2"), b"data");

        // What comes next goes into the directory that is there now.
        assert!(w.put(&dir("e")) && !w.put(&impossible("e/x")));
        assert!(w.put(&file("e")) && w.put(&dir("e")) && w.put(&file("e/x")));
        assert_eq!(w.read("e/x"), b"data");

        // The name it is made under can be the backup's own.
        let beside = ".bko-mondo-new";
        assert!(w.put(&file(beside)));
        assert!(!w.put(&entry("e", Kind::Fifo)) && w.meta("e").is_dir());
        let before = w.codes().len();
        for _ in 0..2 {
            assert!(w.put(&entry("p", Kind::Fifo)));
        }
        assert_eq!(w.read(beside), b"data");
        assert_eq!(w.notes(), [Code::Repeated]);
        // Then the old one goes first here too.
        sys::LINKS_MAX.set(Some((1, sys::EEXIST)));
        assert!(!w.put(&link("p", "a2")));
        sys::LINKS_MAX.set(None);
        assert!(!w.at("p").exists());
        let there = os(sys::EEXIST);
        assert_eq!(w.said(before), [format!("not_created p: {there}{GONE}")]);
        w.finish();
        assert_eq!(w.meta("d").mtime(), THEN);
        assert_eq!(w.count(""), 5);
    }

    /// What is made beside the old one, and gone by the time that is out of the way.
    #[test]
    fn a_renaming_that_fails_is_told_and_so_is_what_it_leaves() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("a")));
        let top = w.target.root().clone();
        let names = RefCell::new(Vec::new());
        let call = |_: &File, name: &[u8]| {
            names.borrow_mut().push(name.to_vec());
            Ok(())
        };
        let old = Some(Old { is_dir: false });
        let e = entry("a", Kind::Fifo);
        let made = w.job(top, &e, |job| job.place(old, &call)).unwrap();
        let gone = os(ENOENT);
        assert_eq!(made.unwrap_err().to_string(), gone);
        assert_eq!(names.take(), [b".bko-mondo-new"]);
        let want = format!("not_created a: .bko-mondo-new was left beside it: {gone}");
        assert_eq!(w.said(0), [want]);
        assert_eq!((w.count(""), w.notes()), (0, vec![]));
    }

    /// What waits for the end was the earlier copy's, and so are the lists of its set.
    #[test]
    fn nothing_of_an_earlier_copy_comes_to_the_later_one() {
        // autorewritten
        let t = inside!();
        let mut w = World::new(&t);
        for (n, first, last) in [
            ("a", Kind::File, Kind::File),
            ("d", Kind::Dir, Kind::Dir),
            ("e", Kind::Dir, Kind::File),
        ] {
            let mut e = entry(n, first);
            e.acl_access = stranger();
            e.mtime.sec = 5;
            w.report.set = Some(6);
            assert!(w.put(&e));
            w.report.set = Some(7);
            assert!(w.put(&entry(n, last)));
        }
        w.finish();
        assert_eq!(w.codes(), [Code::TypeConflict]); // that of `e`
        assert!(["a", "d", "e"].iter().all(|n| w.meta(n).mtime() == THEN));

        let list = b"# file: a\nuser.a=\"v\"\n\n";
        fs::write(t.0.join("list"), crate::gzip::tests::pack(list)).unwrap();
        let mut media = crate::render::tests::no_media();
        let dir = t.0.clone();
        media.discs.push(Medium { number: 1, dir });
        let place = crate::media::Place {
            medium: 0,
            rel: "list".into(),
        };
        for (set, want) in [(6, None), (7, Some(b"v".to_vec()))] {
            w.report.set = Some(set);
            let (names, r) = (&mut Names::default(), &mut w.report);
            crate::meta::lists(
                &mut w.target,
                &media,
                Some(&place),
                None,
                &w.later,
                names,
                r,
            )
            .unwrap();
            assert_eq!(w.xattr(b"a", b"user.a"), want, "{set}");
        }
        assert_eq!(w.codes().len(), 1);
    }

    #[test]
    fn where_nothing_can_be_looked_at_nothing_is_made() {
        let mut w = World::new(&inside!());
        assert!(w.put(&file("f")));
        let no_dir = Rc::new(File::open(w.at("f")).unwrap());
        let e = entry("p", Kind::Fifo);
        let made = w.job(no_dir, &e, |job| job.make(&|_, _| panic!("it isn't free")));
        assert!(!made.unwrap());
        let want = format!("not_created p: {}", os(sys::ENOTDIR));
        assert_eq!(w.said(0), [want]);
    }

    /// The mounts of the target when the run began are known; these came later.
    #[test]
    fn what_cannot_be_removed_stays_and_nothing_is_left_beside_it() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("f")));
        let f = w.at("f");
        let f = f.to_str().unwrap();
        run("mount", &["--bind", f, f]);
        mount_tmpfs(&w.at("m"), "size=1m");
        assert!(!w.put(&dir("f")));
        for n in ["f", "m"] {
            for e in [entry(n, Kind::Fifo), file(n), symlink(n, b"x")] {
                assert!(!w.put(&e));
                assert_eq!(w.count(""), 2);
            }
        }
        let busy = os(sys::EBUSY);
        assert_eq!(
            w.said(0)[..4],
            vec![format!("not_created f: {busy}{STAYS}"); 4]
        );
        assert_eq!(w.codes()[4..], [Code::TypeConflict; 3]);
        // Only what is there is counted.
        let c = w.report.counts;
        assert_eq!((c.files, c.dirs, c.symlinks, c.specials), (1, 0, 0, 0));
        assert_eq!((w.read("f"), w.notes()), (b"data".to_vec(), vec![]));
        assert!(w.meta("m").is_dir());

        // An empty directory that can't go isn't one with files in it.
        assert!(w.put(&dir("i")));
        if fix(&w.at("i")) {
            assert!(!w.put(&entry("i", Kind::Fifo)));
            let no = os(sys::EPERM);
            assert_eq!(w.said(7), [format!("not_created i: {no}{STAYS}")]);
        }
    }

    #[test]
    fn a_mount_point_is_never_replaced_and_mounts_are_crossed() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot"]);
        assert!(w.put(&dir("boot")) && w.put(&file("f")));
        for e in [file("boot"), entry("boot", Kind::Fifo), link("boot", "f")] {
            assert!(!w.put(&e));
        }
        let text = "a file system is mounted in its place, so it wasn't made";
        assert_eq!(w.said(0), vec![format!("type_conflict boot: {text}"); 3]);
        assert!(w.put(&file("boot/vmlinuz")));
        assert_ne!(w.meta("boot/vmlinuz").dev(), w.meta("").dev());
        w.finish();
        assert_eq!(w.meta("boot").mtime(), THEN);
    }

    // The way to it.

    #[test]
    fn nothing_goes_through_a_link_on_the_way() {
        // autorewritten
        let t = inside!();
        let out = t.0.join("outside");
        fs::create_dir(&out).unwrap();
        let mut w = World::new(&t);
        assert!(w.put(&symlink("l", out.as_os_str().as_bytes())));
        assert!(w.put(&file("f")));
        let on_way = "its way is a symbolic link or no directory";
        for e in [file("l/f"), dir("l/a/b"), link("l/h", "l"), file("f/x/y")] {
            assert!(!w.put(&e));
            let want = format!(
                "not_created {}: a directory on {on_way}",
                &e.path.show()[1..]
            );
            assert_eq!(w.said(w.codes().len() - 1), [want]);
        }
        // A link's own target isn't reached through one either.
        fs::write(out.join("secret"), b"x").unwrap();
        assert!(!w.put(&link("h", "l/secret")));
        assert_eq!((w.codes().len(), w.codes()[4]), (5, Code::LinkTarget));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }

    #[test]
    fn a_parent_the_backup_lacks_is_made_and_noted_at_the_end() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put(&file("a/b/f")));
        // Its own entry comes later: no longer missing.
        let mut a = dir("a");
        (a.uid, a.gid, a.mode) = (9, 8, 0o2700);
        a.atime = Some(Time { sec: 5, nsec: 0 });
        assert!(w.put(&a));
        // This one would get the group and the bit of the one it is in.
        assert!(w.put(&file("a/cc/d/f")));
        for n in ["a/b", "a/cc", "a/cc/d"] {
            let m = w.meta(n);
            assert_eq!((m.uid(), m.gid(), w.mode(n)), (0, 0, 0o755), "{n}");
        }
        // One that can't be made, as the directory it goes into is held open and gone.
        assert!(w.put(&file("q/f")));
        fs::remove_dir_all(w.at("q")).unwrap();
        assert!(!w.put(&file("q/n/f")));
        let why = format!("its directory: {}", os(ENOENT));
        assert_eq!(w.said(0), [format!("not_created q/n/f: {why}")]);
        assert_eq!((w.count("q"), w.mode("q")), (0, 0o755));
        w.finish();
        assert_eq!(w.codes().len(), 1);
        assert_eq!(w.notes(), [Code::ParentMade; 4]);
        let notes = w.report.note_list().items();
        let paths = notes.iter().map(|i| i.path.as_deref().unwrap());
        let want: [&[u8]; 4] = [b"a/b", b"a/cc", b"a/cc/d", b"q"];
        assert_eq!(paths.collect::<Vec<_>>(), want);
        let m = w.meta("a");
        assert_eq!((m.uid(), w.mode("a")), (9, 0o2700));
        assert_eq!((m.atime(), m.mtime()), (5, THEN));
    }

    #[test]
    fn a_target_that_takes_nothing_stops_the_run_and_says_what_it_was_doing() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot"]);
        assert!(w.put(&dir("boot/d")) && w.put(&file("boot/f")));
        let boot = w.at("boot");
        run("mount", &["-o", "remount,bind,ro", boot.to_str().unwrap()]);
        let why = os(sys::EROFS);
        for (e, doing) in [
            (file("boot/n"), "making it"),
            (entry("boot/n", Kind::Fifo), "making it"),
            (dir("boot/n"), "making it"),
            (link("boot/n", "boot/f"), "making it"),
            // Something is in its place.
            (file("boot/f"), "making it"),
            (symlink("boot/f", b"x"), "making it"),
            (file("boot/no/n"), "opening its directory"),
            (dir("boot/d"), "setting its owner"),
        ] {
            let Stopped(got) = w.try_put(&e).unwrap_err();
            let at = "(the tmpfs file system mounted at /boot in the target)";
            assert_eq!(got, format!("{}: {doing}: {why} {at}", e.path.show()));
        }
        assert_eq!(w.codes(), []);
        assert_eq!((w.count("boot"), w.report.counts.files), (2, 1));
        // The other one is in order.
        assert!(w.put(&file("n")));
        // Unless a link leads out of it by the time the mode is set.
        let path = w.at("l");
        let end = w.fill(&file("l"), &mut swapped(path, "boot/f"));
        let Stopped(got) = end.unwrap_err();
        let at = "(the tmpfs file system mounted at / in the target)";
        assert_eq!(got, format!("/l: setting its mode: {why} {at}"));
    }

    #[test]
    fn what_no_more_can_be_written_after_stops_the_run() {
        // autorewritten
        let fatal = [sys::ENOSPC, sys::EDQUOT, sys::EROFS, sys::EIO];
        assert!(
            fatal
                .iter()
                .all(|&e| is_fatal(&io::Error::from_raw_os_error(e)))
        );
        let other = [sys::EPERM, EACCES, sys::EINVAL, EFBIG, sys::EXDEV];
        assert!(
            !other
                .iter()
                .any(|&e| is_fatal(&io::Error::from_raw_os_error(e)))
        );
        assert!(!is_fatal(&io::Error::other("x")));
    }

    // Links.

    #[test]
    fn what_is_wrong_with_a_file_is_told_under_each_of_its_names() {
        // autorewritten
        let t = inside!();
        let mut w = World::new(&t);
        let mut bad = file("a");
        bad.uid = u32::MAX;
        bad.xattrs = vec![(b"bogus".to_vec(), Vec::new())];
        assert!(w.put_damaged(&bad, b""));
        assert_eq!(w.codes(), [Code::DataDamaged, Code::Xattr, Code::Owner]);
        // The same name again is nothing new, and nothing is forgotten for it.
        assert!(w.put(&link("b", "a")) && w.put(&link("b", "a")) && w.put(&link("c", "b")));
        let same = "it is the same file as /a, which has this on the report";
        let want = ["b", "c"]
            .map(|n| ["data_damaged", "owner", "xattr"].map(|code| format!("{code} {n}: {same}")));
        assert_eq!(w.said(3), want.concat());
        // Another file of that name has nothing wrong.
        assert!(w.put(&file("a")) && w.put(&link("d", "a")));
        assert_eq!(w.codes().len(), 9);

        // An ACL that waits, and can't be set in the end.
        let mut e = file("e");
        e.acl_access = stranger();
        assert!(w.put(&e) && w.put(&link("f", "e")) && w.put(&link("g", "e")));
        assert!(w.put(&file("g")));
        w.finish();
        let of = |w: &World, from: usize| -> Vec<_> {
            let l = &w.report.incomplete_list().items()[from..];
            let path = |i: &Item| String::from_utf8(i.path.clone().unwrap()).unwrap();
            l.iter().map(|i| (i.code, path(i))).collect()
        };
        let unknown = |n: &str| (Code::UnknownName, n.to_string());
        assert_eq!(of(&w, 9), [unknown("e"), unknown("f")]);

        // Its first name goes while the ACL waits, to a file with nothing
        // wrong; then what is said is said of the names it has left.
        let mut w = World::new(&t);
        e.file = Some(77);
        let mut late = link("j", "e");
        late.file = e.file;
        assert!(w.put(&e) && w.put(&link("h", "e")) && w.put(&link("i", "e")));
        assert!(w.put(&file("e")) && w.put(&link("k", "e")));
        assert!(w.put(&late));
        w.finish();
        assert_eq!(of(&w, 0), ["h", "i", "j"].map(unknown));
    }

    /// XFS takes a default ACL under this name as well, and hands it on to
    /// whatever is made in the directory from then on.
    #[test]
    fn an_acl_in_xfss_own_form_waits_until_all_files_are_there() {
        // autorewritten
        let mut w = World::new(&inside!());
        let mut d = dir("d");
        d.xattrs = [
            acl::XFS[0],
            acl::XFS[1],
            acl::ACCESS,
            acl::DEFAULT,
            b"user.a",
        ]
        .map(|a| (a.to_vec(), b"v".to_vec()))
        .to_vec();
        assert!(w.put(&d) && w.put(&file("d/f")));
        // A namespace's root is refused it, which would show here by now.
        assert_eq!(w.codes(), []);
        assert_eq!(w.report.counts.xattrs, 1);
        assert_eq!(w.xattr(b"d", b"user.a").unwrap(), b"v");
        let set = |w: &World| d.xattrs[..4].iter().any(|a| w.xattr(b"d", &a.0).is_some());
        assert!(!set(&w));
        // All four wait, in their order.
        let waiting: Vec<_> = w.later.links().waiting().map(|(a, _)| &a.values).collect();
        assert_eq!(waiting, [&d.xattrs[..4]]);

        d.xattrs.truncate(2);
        assert!(w.put(&d));
        w.finish();
        for (i, a) in acl::XFS.into_iter().enumerate() {
            match w.xattr(b"d", a) {
                Some(v) => assert_eq!((v, w.codes()), (b"v".to_vec(), vec![])),
                None => assert_eq!(w.codes().get(i), Some(&Code::Xattr)),
            }
        }
    }

    #[test]
    fn an_acl_by_name_is_set_in_the_end_whatever_it_is_for() {
        // autorewritten
        let mut w = World::new(&inside!());
        let (mut p, mut d) = (entry("p", Kind::Fifo), dir("d"));
        p.acl_access = acl::tests::acl("u::6,u:x:4:7,g::4,m::4,o::4");
        d.acl_default.clone_from(&p.acl_access);
        assert!(w.put(&p) && w.put(&d));
        let has = |w: &World| {
            let all = [
                (&b"p"[..], acl::ACCESS),
                (b"d", acl::ACCESS),
                (b"d", acl::DEFAULT),
            ];
            all.map(|(n, attr)| w.xattr(n, attr).is_some())
        };
        assert_eq!(has(&w), [false; 3]);
        w.finish();
        assert_eq!((has(&w), w.codes()), ([true, false, true], vec![]));
    }

    #[test]
    fn an_acl_is_set_though_its_files_first_name_went_to_another() {
        // autorewritten
        let mut w = World::new(&inside!());
        let mut x = file("x");
        x.acl_access = acl::tests::acl("u::6,u:x:4:7,g::4,m::4,o::4");
        assert!(w.put(&x) && w.put(&link("y", "x")));
        // By a file of the next set.
        w.later.links_mut().next_set();
        assert!(w.put(&file("x")));
        w.finish();
        assert_eq!(w.codes(), []);
        assert!(w.xattr(b"y", acl::ACCESS).is_some());
        assert!(w.xattr(b"x", acl::ACCESS).is_none());
    }

    #[test]
    fn a_link_to_another_file_system_is_a_copy() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot"]);
        let mut f = file("f");
        (f.uid, f.gid, f.mode) = (3, 4, 0o4711);
        f.atime = Some(Time { sec: 5, nsec: 6 });
        assert!(w.put(&f));
        // Nothing is said of a copy that can't be made.
        assert!(w.put(&dir("boot/full")) && w.put(&file("boot/full/f")));
        assert!(!w.put(&link("boot/full", "f")));
        assert_eq!((w.codes(), w.notes()), (vec![Code::TypeConflict], vec![]));

        // Its own header counts, but for the length.  star repeats these for each name;
        // afio's come from the lists.
        let mut second = link("boot/f", "f");
        (second.uid, second.gid, second.mode) = (5, 6, 0o4710);
        second.size = Some(99);
        second.xattrs = vec![(b"user.k".to_vec(), b"v".to_vec())];
        second.acl_access = acl::tests::acl("u::7,u:5:1,g::1,m::1,o::1");
        assert!(w.put(&second));
        assert!(w.later.links().has_acls(&rel("boot/f")));
        let m = w.meta("boot/f");
        assert_eq!((m.uid(), m.gid(), m.mode()), (5, 6, 0o104_710));
        assert_eq!((m.atime(), m.mtime(), m.nlink()), (THEN, THEN, 1));
        assert_eq!(w.read("boot/f"), b"data");
        let boot = File::open(w.at("boot")).unwrap();
        let got = sys::get_xattr(&boot, b"f", b"user.k").unwrap();
        assert_eq!(got.as_deref(), Some(&b"v"[..]));
        // Copying read the first one.
        let m = w.meta("f");
        assert_eq!((m.atime(), m.atime_nsec()), (5, 6));
        let text =
            "which can't be made on this target: it is a separate file with the same contents";
        let want = format!("split_link boot/f: a hard link to /f, {text}");
        assert_eq!(w.noted(), [want]);
        // Nor is a link to the copy noted that can't be made.
        assert!(!w.put(&link("boot/full", "f")));
        assert_eq!(
            (w.codes(), w.notes().len()),
            (vec![Code::TypeConflict; 2], 1)
        );

        // The other kinds, each as its first name is, whatever its own mode says.
        let to = b"/x/../y";
        assert!(w.put(&symlink("l", to)));
        second = link("boot/l", "l");
        second.mode = 0o4711;
        assert!(w.put(&second));
        let got = fs::read_link(w.at("boot/l")).unwrap();
        assert_eq!(got.as_os_str().as_bytes(), to);
        for (n, kind) in [("p", Kind::Fifo), ("s", Kind::Socket)] {
            assert!(w.put(&entry(n, kind)));
            let copy = format!("boot/{n}");
            assert!(w.put(&link(&copy, n)));
            assert_eq!(w.meta(&copy).mode(), w.meta(n).mode());
        }
        assert_eq!(w.codes().len(), 2);
        assert_eq!(w.notes(), [Code::SplitLink; 4]);
        let c = w.report.counts;
        assert_eq!((c.files, c.symlinks, c.specials), (3, 2, 4));
        assert_eq!((c.hard_links, c.bytes), (0, 12));
        // Only the real root can make these.
        let (major, minor) = (0xabc, 0x1_2345);
        for kind in [Kind::Char { major, minor }, Kind::Block { major, minor }] {
            if w.put(&entry("dev", kind)) {
                assert!(w.put(&link("boot/dev", "dev")));
                let (m, first) = (w.meta("boot/dev"), w.meta("dev"));
                assert_eq!((m.mode(), m.rdev()), (first.mode(), first.rdev()));
            }
        }
    }

    #[test]
    fn a_copy_has_its_first_names_holes_and_faults() {
        // autorewritten
        let mut w = World::across_sized(&inside!(), &["", "boot"], "size=80m,mode=755");
        // Damaged data are, there too.
        assert!(w.put_damaged(&file("bad"), b"half"));
        assert!(w.put(&link("boot/bad", "bad")));
        assert_eq!(
            w.said(0),
            [
                "data_damaged bad: a wrong CRC; the first 4 bytes are there",
                "data_damaged boot/bad: it is the same file as /bad, which has this on the report",
            ]
        );
        // Another fault is the first one's own: the copy got its owner.
        let mut e = file("owned");
        e.uid = u32::MAX;
        assert!(w.put(&e) && w.put(&link("boot/owned", "owned")));
        assert_eq!(w.codes()[2..], [Code::Owner]);

        w.holes = Holes::AsGiven;
        let zeros = vec![0; 1 << 20];
        let made = w.fill(&file("holes"), &mut |out| {
            out.data(&zeros[..8 << 12])?;
            out.hole(8 << 12)?;
            Ok(DataEnd::default())
        });
        assert!(made.unwrap() && w.put(&link("boot/holes", "holes")));
        // Past `MONDO_BIG` too, where zeros in a set's file would be holes.
        let made = w.fill(&file("full"), &mut |out| {
            (0..65).try_for_each(|_| out.data(&zeros))?;
            Ok(DataEnd::default())
        });
        assert!(made.unwrap() && w.put(&link("boot/full", "full")));
        for (n, blocks) in [("holes", 0), ("full", 65 << 8)] {
            let m = w.meta(&format!("boot/{n}"));
            assert_eq!((m.len(), m.blocks()), (w.meta(n).len(), blocks * 8), "{n}");
        }
        // The note is about the copy alone: the first one is as the archive has it.
        let (split, sparse) = (Code::SplitLink, Code::MadeSparse);
        assert_eq!(w.notes(), [split, split, sparse, split, split]);
        assert_eq!(w.codes().len(), 3);
    }

    /// The data once a file system, however many names it has there: with a
    /// copy a name a group that fits would fill it.
    #[test]
    fn names_that_share_a_file_system_stay_linked_there() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot", "var"]);
        let big = vec![7; 3 << 20];
        let whole = big.len() as u64;
        assert!(w.put_damaged(&file("a"), &big));
        for n in 0..8 {
            for at in ["boot", "var"] {
                let mut e = link(&format!("{at}/{n}"), "a");
                // On the report for each of the names that are one file.
                e.acl_access = stranger();
                assert!(w.put(&e));
            }
        }
        assert!(w.put(&link("b", "a")));
        for at in ["boot", "var"] {
            let m = w.meta(&format!("{at}/0"));
            assert_eq!((m.nlink(), m.len()), (8, whole));
            assert_eq!(w.ino(&format!("{at}/7")), m.ino());
        }
        assert_eq!(w.meta("a").nlink(), 2);
        assert_eq!(w.notes(), [Code::SplitLink; 16]);
        // The third copy is made from the first name too, not from the second one.
        let text =
            "which can't be made on this target: it is a separate file with the same contents";
        assert_eq!(
            w.noted()[1],
            format!("split_link var/0: a hard link to /a, {text}")
        );
        assert_eq!(
            w.noted()[2],
            "split_link boot/1: a hard link to /a, which had to become more than one file on this \
             target: it is one to /boot/0, a separate file with the same contents"
        );
        assert_eq!(w.codes(), [Code::DataDamaged; 18]);
        let c = w.report.counts;
        assert_eq!((c.files, c.hard_links), (3, 15));
        w.finish();
        let unknown = |c: &&Code| **c == Code::UnknownName;
        assert_eq!(w.codes().iter().filter(unknown).count(), 16);

        // The copy itself once more is the same file already.
        let was = w.ino("boot/0");
        assert!(w.put(&link("boot/0", "a")));
        assert_eq!((w.ino("boot/0"), w.ino("boot/1")), (was, was));

        // Another file has the copy's name, then the first one's: neither
        // is what a later name is linked to.
        assert!(w.put(&file("boot/0")));
        for n in 1..8 {
            fs::remove_file(w.at(&format!("boot/{n}"))).unwrap();
        }
        assert!(w.put(&link("boot/x", "a")) && w.put(&link("boot/y", "a")));
        assert_ne!(w.ino("boot/x"), w.ino("boot/0"));
        assert_eq!(w.ino("boot/x"), w.ino("boot/y"));
        assert_eq!(w.meta("boot/y").len(), whole);
        // A copy that can't be linked to, for whatever reason: a new one.
        for n in ["boot/x", "boot/y"] {
            fs::remove_file(w.at(n)).unwrap();
        }
        assert!(w.put(&link("boot/v", "a")) && w.put(&link("boot/w", "a")));
        assert_eq!(w.ino("boot/v"), w.ino("boot/w"));
        let a = w.files.get(&rel("a")).copied();
        let inodes = (0..).map_while(|n| w.later.links().name(a, n));
        assert_eq!(
            inodes.collect::<Vec<_>>(),
            [&rel("a"), &rel("var/0"), &rel("boot/v")]
        );
        // The first name's file goes, and so does its other name: what the
        // copies have is still that file's.
        let (mut u, mut c) = (link("boot/u", "a"), link("c", "a"));
        (u.file, c.file) = (a, a);
        assert!(w.put(&file("a")) && w.put(&file("b")));
        assert!(w.put(&u) && w.put(&c));
        assert_eq!(w.ino("boot/u"), w.ino("boot/v"));
        assert_eq!((w.meta("c").len(), w.meta("a").len()), (whole, 4));
        assert!(w.put(&link("boot/z", "a")));
        assert_eq!(w.read("boot/z"), b"data");
        assert_eq!(w.meta("boot/z").nlink(), 1);
    }

    /// FAT has no links, and ext4 no more than 65000 to a file.
    #[test]
    fn where_no_link_can_be_made_a_name_is_a_copy() {
        // autorewritten
        let t = inside!();
        for (most, e, inodes, notes) in [
            (1, sys::EPERM, 5, 4),
            (1, sys::EOPNOTSUPP, 5, 4),
            (2, sys::EMLINK, 3, 3),
            // As if the copy were on another file system again.
            (1, sys::EXDEV, 5, 4),
        ] {
            let mut w = World::new(&t);
            sys::LINKS_MAX.set(Some((most, e)));
            let at = |n: usize| format!("{e}-{n}");
            assert!(w.put(&file(&at(0))));
            for n in 1..5 {
                let mut e = link(&at(n), &at(0));
                // Some have data of their own in the backup, some don't.
                e.has_data = n % 2 == 1;
                assert!(w.put(&e));
            }
            sys::LINKS_MAX.set(None);
            let mut all: Vec<_> = (0..5).map(|n| w.ino(&at(n))).collect();
            all.dedup();
            assert_eq!(all.len(), inodes);
            for n in 0..5 {
                assert_eq!(w.read(&at(n)), b"data");
            }
            assert_eq!(w.codes(), []);
            // Each name that isn't one with the first.
            assert_eq!(w.notes(), vec![Code::SplitLink; notes]);
            // Only one on another file system is asked again.
            let file = w.files.get(&rel(&at(0))).copied();
            let kept = (0..).map_while(|n| w.later.links().name(file, n)).count();
            assert_eq!(kept, if e == sys::EXDEV { 5 } else { 1 });
        }

        // What is wrong with the first one's data is wrong with a copy's.
        let mut w = World::new(&t);
        assert!(w.put_damaged(&file("bad"), b"half"));
        sys::LINKS_MAX.set(Some((1, sys::EPERM)));
        assert!(w.put(&link("bad2", "bad")));
        assert_eq!(w.codes(), [Code::DataDamaged; 2]);

        // Any other reason is told, and one that means the end is the end.
        assert!(w.put(&file("old")));
        sys::LINKS_MAX.set(Some((1, EACCES)));
        assert!(!w.put(&link("new", "bad")) && !w.put(&link("old", "bad")));
        let no = os(EACCES);
        let want = [
            format!("not_created new: {no}"),
            format!("not_created old: {no}{STAYS}"),
        ];
        assert_eq!(w.said(2), want);
        assert_eq!(w.read("old"), b"data");
        sys::LINKS_MAX.set(Some((1, sys::EIO)));
        let Stopped(why) = w.try_put(&link("new", "bad")).unwrap_err();
        let want = format!("/new: making it: {} (the tmpfs", os(sys::EIO));
        assert!(why.starts_with(&want), "{why}");
        sys::LINKS_MAX.set(None);
    }

    #[test]
    fn a_link_lost_for_want_of_memory_is_reported() {
        // autorewritten
        let mut w = World::new(&inside!());
        w.later.fill_up();
        let mut b = link("b", "a");
        assert!(w.put(&file("a")) && !w.put(&b));
        b.has_data = true;
        assert!(w.put(&b));
        assert_eq!(w.read("b"), b"data");
        let many = "a hard link to /a, and the set has too many names to remember";
        let one = "it may be a separate file where it should be one with others";
        let want = [
            format!("link_target b: {many} where that file is"),
            format!("link_target b: {many} them all: {one}"),
        ];
        assert_eq!(w.said(0), want);
        // One that isn't there needs no such word.
        let made = w.fill(&b, &mut |out| {
            out.hole(u64::MAX)?;
            Ok(DataEnd::default())
        });
        assert!(!made.unwrap());
        assert_eq!(w.codes()[2..], [Code::Xattr, Code::NotCreated]);
    }

    #[test]
    fn what_cannot_be_remembered_is_reported() {
        // autorewritten
        let mut w = World::new(&inside!());
        let mut x = file("x");
        x.acl_access = stranger();
        assert!(w.put(&x));
        w.later.fill_up();
        assert!(w.put(&link("y", "x")));
        x.path = rel("z");
        assert!(w.put(&dir("d")) && w.put(&x) && w.put(&file("z")));
        assert_eq!(
            w.said(0),
            [
                "acl y: too many names to remember this one until its ACL is set: it may lack it",
                "times d: too many directories to remember its times",
                "acl z: too many ACLs to remember its own",
                "xattr z: too many repeated paths: it may have attributes of an earlier copy",
            ]
        );
    }

    // A file's data.

    #[test]
    fn damaged_data_are_kept_and_unwritable_ones_are_not() {
        // autorewritten
        let mut w = World::new(&inside!());
        assert!(w.put_damaged(&file("bad"), b"half"));
        assert_eq!(w.read("bad"), b"half");
        assert_eq!(w.meta("bad").mtime(), THEN);

        // The reader loses the sink's error, or has another; the sink doesn't.
        for end in [
            Ok(DataEnd::default()),
            Err(SinkError::Stop("no".into()).into()),
        ] {
            let mut end = Some(end);
            let made = w.fill(&file("long"), &mut |out| {
                out.data(b"x")?;
                let _ = out.hole(u64::MAX);
                end.take().unwrap()
            });
            assert!(!made.unwrap() && !w.at("long").exists());
        }
        // It says so of one that has no such error.
        let made = w.fill(&file("own"), &mut |out| {
            out.data(b"x")?;
            Err(SinkError::File("no".into()).into())
        });
        assert!(!made.unwrap() && !w.at("own").exists());

        let mut sized = file("sized");
        for size in [3, 4, 5] {
            sized.size = Some(size);
            assert!(w.put(&sized));
            assert_eq!(w.read("sized"), b"data");
        }
        let at = w.at("dir");
        let made = w.fill(&file("dir"), &mut |out| {
            fs::remove_file(&at).unwrap();
            fs::create_dir(&at).unwrap();
            out.hole(u64::MAX)?;
            Ok(DataEnd::default())
        });
        assert!(!made.unwrap());
        let is_dir = os(EISDIR);
        assert_eq!(
            w.said(0),
            [
                "data_damaged bad: a wrong CRC; the first 4 bytes are there",
                "not_created long: longer than a file can be",
                "not_created long: longer than a file can be",
                "not_created own: no",
                "data_damaged sized: 4 bytes instead of 3",
                "data_damaged sized: 4 bytes instead of 5",
                &format!(
                    "not_created dir: longer than a file can be; and the part written can't be \
                     removed: {is_dir}"
                ),
            ]
        );
        let c = w.report.counts;
        assert_eq!((c.files, c.bytes, c.unsummed), (4, 16, 0));
    }

    #[test]
    fn what_was_odd_about_the_data_is_noted() {
        // autorewritten
        let mut w = World::new(&inside!());
        let mut swap = vec![0; 1 << 17];
        swap[4086..4096].copy_from_slice(b"SWAP-SPACE");
        let zeros = vec![0; 1 << 17];
        for (n, holes, data, times) in [
            ("a", Holes::Had, &zeros, 1),
            ("b", Holes::Had, &swap, 1),
            ("c", Holes::Unknown, &zeros, 1),
            ("d", Holes::AsGiven, &zeros, 1),
            ("e", Holes::Unknown, &zeros, 513), // past `MONDO_BIG`
        ] {
            w.holes = holes;
            let made = w.fill(&file(n), &mut |out| {
                (0..times).try_for_each(|_| out.data(data))?;
                if n == "d" {
                    out.hole(5)?; // by the archive's own map: nothing to say
                }
                Ok(DataEnd {
                    zero_tail: n == "a" || n == "c",
                    unsummed: n == "b",
                    ..DataEnd::default()
                })
            });
            assert!(made.unwrap());
        }
        let changed = "it changed while the backup was made; it is as Mondo caught it";
        let sparse = "it took less room on the source than a full file of its length, so its \
                      blocks of zeros weren't written: they are holes, where the file system can \
                      have any";
        let want = [
            format!("changed_in_backup a: {changed}"),
            format!("made_sparse a: {sparse}"),
            "swap_file b: it has a swap signature, so it was written without holes".into(),
            format!("changed_in_backup c: {changed}"),
            format!("made_sparse e: {sparse}"),
        ];
        assert_eq!(w.noted(), want);
        assert_eq!(w.codes(), []);
        let c = w.report.counts;
        assert_eq!((c.files, c.bytes), (5, (517 << 17) + 5));
        assert_eq!((c.unsummed, c.unsummed_bytes), (1, 1 << 17));
        assert_eq!((w.meta("a").blocks(), w.meta("e").blocks()), (0, 0));
    }

    #[test]
    fn a_full_file_system_stops_the_run() {
        // autorewritten
        let mut w = World::new(&inside!());
        let all = vec![1; 32 << 20];
        // The last write is one that finds no room, or some room.
        for size in [1 << 20, all.len()] {
            let r = w.fill(&file("big"), &mut |out| {
                all.chunks(size).try_for_each(|b| out.data(b))?;
                Ok(DataEnd::default())
            });
            let Stopped(why) = r.unwrap_err();
            let full = os(sys::ENOSPC);
            let at = "(the tmpfs file system mounted at / in the target)";
            assert_eq!(why, format!("/big: {full} {at}"));
        }
    }

    // What the file system can't keep.

    #[test]
    fn what_fat_cannot_keep_is_one_note_for_the_file_system() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot"]);
        // No FAT can be mounted here, so a tmpfs plays it: an owner this
        // namespace doesn't have fails as any does on FAT.
        for m in &mut w.target.mounts {
            m.fat = true;
        }
        assert!(w.put(&file("fine")));
        assert_eq!(w.notes(), []);
        for n in ["a", "b", "boot/a", "boot/b"] {
            let mut e = file(n);
            (e.uid, e.mode) = (u32::MAX, 0o4755);
            assert!(w.put(&e));
        }
        assert_eq!(w.codes(), []);
        let limit = "the tmpfs file system mounted here keeps no owner and no mode, and times to \
                     two seconds only";
        let want = ["", "boot"].map(|at| format!("file_system_limit {at}: {limit}"));
        assert_eq!(w.noted(), want);
    }

    #[test]
    fn a_time_that_was_not_kept_is_a_loss_unless_no_file_can_keep_it() {
        // autorewritten
        let mut w = World::across(&inside!(), &["", "boot"]);
        let mut e = file("boot/a");
        e.mtime.nsec = 500;
        assert!(w.put(&e));
        let got = w.meta("boot/a");
        let limit = |what| {
            let on = "file_system_limit boot: the tmpfs file system mounted here";
            (vec![], vec![format!("{on} {what}")])
        };
        let whole = limit("doesn't keep whole nanoseconds");
        let two = limit("keeps no owner and no mode, and times to two seconds only");
        let loss = |want: &str| {
            let made = "times boot/a: the file system made it 1000000000.000000500";
            (vec![format!("{made} instead of {want}")], vec![])
        };
        let none = (vec![], vec![]);
        for (fat, sec, nsec, want) in [
            (false, 0, 500, none.clone()),
            (false, 0, 501, whole),
            // Later than it should be isn't cut off.
            (false, 0, 499, loss("1000000000.000000499")),
            (false, 1, 500, loss("1000000001.000000500")),
            (false, 1, 501, loss("1000000001.000000501")),
            // Two seconds are FAT's resolution; three are a wrong time.
            (true, 0, 500, none),
            (true, 0, 0, two.clone()),
            (true, 2, 0, two.clone()),
            (true, -2, 0, two),
            (true, 3, 0, loss("1000000003.000000000")),
            (true, -3, 0, loss("999999997.000000000")),
        ] {
            let i = w.target.mount_of(&e.path);
            let mount = &mut w.target.mounts[i];
            (mount.fat, mount.noted) = (fat, false);
            let sec = THEN + sec;
            let mut r = Report::default();
            times_kept(&mut w.target, &e.path, Time { sec, nsec }, &got, &mut r);
            let said = (
                lines(r.incomplete_list().items()),
                lines(r.note_list().items()),
            );
            assert_eq!(said, want, "{fat} {sec} {nsec}");
        }
    }

    /// `room` counts what is made here: whatever comes, in whatever order, on two file
    /// systems.  A tmpfs says how many inodes and pages it has given away.
    #[test]
    fn what_is_counted_before_is_what_is_made() {
        // autorewritten
        let t = inside!();
        let mut dice = Dice::new();
        for round in 0..60 {
            let top = t.0.join(round.to_string());
            mount_tmpfs(&top, "size=16m,nr_inodes=1000,mode=755");
            mount_tmpfs(&top.join("m"), "size=16m,nr_inodes=1000");
            let mut w = World::on(Target::open(&top, &[]).unwrap());
            let volumes = ["", "m"].map(|at| Volume {
                at: vec![at.into()],
                ..Volume::new("tmpfs", 4096)
            });
            let mut room = crate::room::Room::new(volumes.into());
            let dirs = ["", "m"].map(|d| File::open(top.join(d)).unwrap());
            let free = || dirs.each_ref().map(|d| sys::free(d).unwrap());
            let new = free();
            let (mut files, mut first, mut told) = (0, 0, String::new());
            for _ in 0..100 {
                let parts = (0..=dice.next(3)).map(|_| dice.one_of(&["a", "b", "c", "m"]));
                let path = parts.collect::<Vec<_>>().join("/");
                let old = first + dice.next(files - first + 1);
                let (kind, file, has_data) = match dice.next(9) {
                    0 | 1 => (Kind::Dir, None, false),
                    2 => (Kind::Symlink { target: "a".into() }, None, false),
                    3 => (Kind::Fifo, None, false),
                    4..6 => (Kind::File, Some(files), false),
                    // Of the last number there is no file yet.
                    n => (Kind::HardLink { to: rel("x") }, Some(old), n == 8),
                };
                files += u64::from(kind == Kind::File || file == Some(files));
                // As long as its number says.
                let own = vec![1; usize::try_from(file.unwrap_or(0) * 2741 % 9000).unwrap()];
                let e = Entry {
                    file,
                    has_data,
                    size: has_data.then_some(own.len() as u64),
                    ..entry(&path, kind)
                };
                told = format!("{told}\n{path} {:?} {file:?} {has_data}", e.kind);
                let fill = &mut |out: &mut dyn DataSink| {
                    out.data(&own)?;
                    Ok(DataEnd {
                        bytes: own.len() as u64,
                        ..DataEnd::default()
                    })
                };
                w.just_put(&e, fill).unwrap();
                if e.kind == Kind::File {
                    room.file(&e.path, file, Holes::Unknown, fill).unwrap();
                } else {
                    room.other(&e);
                }
                let now = free();
                for (i, need) in room.needs().enumerate() {
                    let made = (new[i].files - now[i].files, new[i].bytes - now[i].bytes);
                    assert_eq!((need.files, need.least), made, "{round} {i}:{told}");
                    assert_eq!(need.least_files, need.files);
                }
                if dice.next(40) == 0 {
                    w.later.links_mut().next_set();
                    room.next_set();
                    first = files;
                }
            }
        }
    }

    // The sink, on a real file.

    /// Data, or with `Err` a hole of so many bytes.
    type Piece<'a> = Result<&'a [u8], u64>;

    fn give(s: &mut FileSink<'_>, pieces: &[Piece<'_>]) -> Result<(), SinkError> {
        for p in pieces {
            match p {
                Ok(b) => s.data(b)?,
                Err(n) => s.hole(*n)?,
            }
        }
        s.finish()
    }

    /// What a sink makes of PIECES, and the 4 KiB blocks that takes on the disk, which are
    /// as many as `room` counts without a disk.  XFS gives a file more while it grows, so
    /// they aren't compared there.
    fn sunk(holes: Holes, pieces: &[Piece<'_>]) -> (Vec<u8>, u64, bool, bool) {
        // autorewritten
        use std::sync::atomic::{AtomicU32, Ordering};
        const XFS: u64 = 0x5846_5342;
        static N: AtomicU32 = AtomicU32::new(0);
        let t = Tmp::new(&format!("sink{}", N.fetch_add(1, Ordering::Relaxed)));
        let path = t.0.join("f");
        let f = File::create(&path).unwrap();
        let mut s = FileSink::new(&f, holes);
        give(&mut s, pieces).unwrap();
        let m = f.metadata().unwrap();
        assert_eq!(m.len(), s.pos);
        let blocks = crate::room::tests::blocks(4096, holes, pieces);
        if sys::fs_type(&f).unwrap() != XFS {
            assert_eq!(m.blocks() / 8, blocks);
        }
        (fs::read(path).unwrap(), blocks, s.sparse, s.swap)
    }

    /// Zeros but for a 1 at each of ONES.
    fn mostly_zeros(len: usize, ones: &[usize]) -> Vec<u8> {
        let mut v = vec![0; len];
        for &i in ones {
            v[i] = 1;
        }
        v
    }

    const BIG: usize = 64 << 20;

    #[test]
    fn what_is_known_of_holes_comes_from_where_the_file_is() {
        assert_eq!(Holes::of(Format::Afio), Holes::Unknown);
        assert_eq!(Holes::of(Format::Star), Holes::AsGiven);
        let mut big = crate::unpack::tests::big_file("a", 1, 1);
        for (had, want) in [(true, Holes::Had), (false, Holes::AsGiven)] {
            big.had_holes = had;
            assert_eq!(Holes::of_big(&big), want);
        }
    }

    #[test]
    fn zeros_are_holes_only_in_a_file_that_had_some() {
        // autorewritten
        let data = mostly_zeros(400_001, &[0, 200_000, 400_000]);
        for size in [1, 4095, 4096, 65_536, 65_537, 400_001] {
            let pieces: Vec<_> = data.chunks(size).map(Ok).collect();
            for (holes, want) in [
                (Holes::Had, (3, true)),
                (Holes::Unknown, (98, false)),
                (Holes::AsGiven, (98, false)),
            ] {
                let (got, blocks, sparse, _) = sunk(holes, &pieces);
                assert!(got == data, "pieces of {size}");
                assert_eq!((blocks, sparse), want, "{holes:?}, pieces of {size}");
            }
        }
    }

    #[test]
    fn a_set_file_past_mondos_limit_gets_its_holes_back() {
        assert_eq!(MONDO_BIG, BIG as u64);
        let data = mostly_zeros(BIG + 1, &[5 << 20]);
        let (got, blocks, sparse, _) = sunk(Holes::Unknown, &[Ok(&data)]);
        assert!(got == data);
        assert!(sparse && blocks <= 2, "{blocks}");
        let (got, blocks, sparse, _) = sunk(Holes::Unknown, &[Ok(&data[..BIG])]);
        assert!(got == data[..BIG]);
        assert_eq!((blocks, sparse), (MONDO_BIG / 4096, false));
    }

    #[test]
    fn the_archives_own_map_is_followed_to_the_block() {
        // autorewritten
        let ones = vec![1; 8192];
        for lead in [0, 4096, 1 << 20] {
            let pieces = [Err(lead as u64), Ok(&ones[..]), Err(1 << 20)];
            let (got, blocks, ..) = sunk(Holes::AsGiven, &pieces);
            let want = [&vec![0; lead], &ones, &vec![0; 1 << 20]];
            assert!(got == want.map(|v| &v[..]).concat(), "{lead}");
            assert_eq!(blocks, 2, "{lead}");
        }
        let (got, blocks, ..) = sunk(Holes::AsGiven, &[Err(100_000)]);
        assert_eq!((got.len(), blocks), (100_000, 0));
    }

    #[test]
    fn a_swap_file_never_gets_a_hole() {
        // autorewritten
        for page in [4096, 8192, 16_384, 65_536] {
            let mut data = vec![0; 1 << 20];
            data[page - 10..page].copy_from_slice(b"SWAPSPACE2");
            let (head, tail) = data.split_at(page);
            for holes in [Holes::Had, Holes::Unknown, Holes::AsGiven] {
                let rest = tail.len() as u64;
                let (before, name) = (Err(page as u64 - 10), Ok(&head[page - 10..]));
                for pieces in [
                    &[Ok(head), Ok(tail)][..],
                    &[Ok(head), Err(rest)],
                    // Nor is one before the signature a hole.
                    &[before, name, Err(rest)],
                ] {
                    let (got, blocks, sparse, swap) = sunk(holes, pieces);
                    assert!(got == data);
                    assert_eq!((blocks, sparse, swap), (256, false, true));
                }
            }
        }
    }

    #[test]
    fn a_swap_signature_is_at_the_end_of_a_page_or_none() {
        // autorewritten
        for name in [b"SWAPSPACE2", b"SWAP-SPACE", b"SWAPSPACE1"] {
            let known = name != b"SWAPSPACE1";
            for (len, end, want) in [
                (10, 10, false),
                (4095, 4095, false),
                (4096, 4096, known),
                (HEAD, 4096, known),
                (HEAD, 4097, false),
                (HEAD, 4095, false),
                (HEAD, 8192, known),
                (HEAD, 16_384, known),
                (HEAD, 32_768, false),
                (HEAD - 1, HEAD - 1, false),
                (HEAD, HEAD, known),
                // Too late to be looked at.
                (HEAD + 4096, HEAD + 4096, false),
            ] {
                let mut data = vec![0; len];
                data[end - 10..end].copy_from_slice(name);
                for holes in [Holes::Had, Holes::Unknown] {
                    let all = Told::new(None);
                    let mut s = FileSink::new(&all, holes);
                    give(&mut s, &[Ok(&data)]).unwrap();
                    assert_eq!(s.swap, want, "{len} {end} {holes:?}");
                }
            }
        }
    }

    /// Skipped, with a word, where the directory for temporary files is on a file system
    /// without holes.
    #[test]
    fn a_range_of_a_file_becomes_a_hole() {
        // autorewritten
        let tmp = Tmp::new("punch");
        let path = tmp.0.join("f");
        let mut f = File::options();
        let f = f.read(true).write(true).create_new(true);
        let f = f.open(&path).unwrap();
        FileExt::write_all_at(&f, &vec![7; 1 << 20], 0).unwrap();
        let before = sys::data_bytes(&f).unwrap();
        match Out::punch(&f, 1 << 18, 1 << 19) {
            Err(e) if e.raw_os_error() == Some(sys::EOPNOTSUPP) => {
                eprintln!("skipped: no holes on {}", path.display());
                return;
            }
            r => r.unwrap(),
        }
        assert_eq!(sys::data_bytes(&f).unwrap(), before - (1 << 19));
        assert_eq!(f.metadata().unwrap().len(), 1 << 20);
        let mut got = vec![1; 1 << 20];
        FileExt::read_exact_at(&f, &mut got, 0).unwrap();
        let want = [vec![7; 1 << 18], vec![0; 1 << 19], vec![7; 1 << 18]];
        assert!(got == want.concat());
    }

    #[test]
    fn a_real_file_does_what_a_sink_asks_or_says_why_not() {
        // autorewritten
        let tmp = Tmp::new("file");
        let path = tmp.0.join("f");
        fs::write(&path, vec![7; 200_000]).unwrap();
        let f = File::options().write(true).open(&path).unwrap();
        // More than are written at once.
        Out::zeros(&f, 10, 150_000).unwrap();
        Out::set_len(&f, 200_005).unwrap();
        let want = [vec![7; 10], vec![0; 150_000], vec![7; 49_990], vec![0; 5]];
        assert!(fs::read(&path).unwrap() == want.concat());
        let own = sys::block_size(&f).unwrap();
        assert_eq!(Out::block(&f), own.min(HEAD as u64));

        // One that is open to be read only.
        let f = File::open(&path).unwrap();
        for r in [
            Out::write_all_at(&f, b"x", 0),
            Out::zeros(&f, 0, 1),
            Out::set_len(&f, 0),
            Out::punch(&f, 0, 4096),
        ] {
            assert!(r.is_err());
        }
        assert!(fs::read(&path).unwrap() == want.concat());
    }

    /// Those of hugetlbfs have 2 MiB or more.  Only the real root can mount it.
    #[test]
    fn larger_blocks_than_the_head_count_as_smaller_ones() {
        // autorewritten
        let t = inside!();
        let mut mount = Command::new("mount");
        let done = mount.args(["-t", "hugetlbfs", "none"]).arg(&t.0).output();
        if !done.is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: no hugetlbfs here");
            return;
        }
        let f = File::open(&t.0).unwrap();
        assert!(sys::block_size(&f).unwrap() > HEAD as u64);
        assert_eq!(Out::block(&f), HEAD as u64);
    }

    // The sink, by what it asks of the file.

    type Call = (&'static str, u64, u64);

    /// Notes what a sink asks of it, in its order, and has blocks of 4 KiB.
    struct Told {
        all: RefCell<Vec<Call>>,
        /// The calls of this name fail with this error, from the Nth on.
        fails: Option<(&'static str, usize, i32)>,
    }

    impl Told {
        fn new(fails: Option<(&'static str, usize, i32)>) -> Self {
            let all = RefCell::default();
            Self { all, fails }
        }

        fn call(&self, what: &'static str, at: u64, len: u64) -> io::Result<()> {
            // autorewritten
            let mut all = self.all.borrow_mut();
            all.push((what, at, len));
            match self.fails {
                Some((name, n, e))
                    if name == what && all.iter().filter(|c| c.0 == what).count() > n =>
                {
                    Err(io::Error::from_raw_os_error(e))
                }
                _ => Ok(()),
            }
        }
    }

    impl Out for Told {
        fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
            self.call("write", at, buf.len() as u64)
        }
        fn set_len(&self, len: u64) -> io::Result<()> {
            self.call("length", len, 0)
        }
        fn block(&self) -> u64 {
            4096
        }
        fn punch(&self, at: u64, len: u64) -> io::Result<()> {
            self.call("punch", at, len)
        }
    }

    /// What a sink asks of a file that does it all.
    fn told(holes: Holes, pieces: &[Piece<'_>]) -> Vec<Call> {
        let out = Told::new(None);
        give(&mut FileSink::new(&out, holes), pieces).unwrap();
        out.all.into_inner()
    }

    /// The punches of a file with PIECES, by the archive's own map.
    fn given(pieces: &[Piece<'_>]) -> Vec<(u64, u64)> {
        punches(&told(Holes::AsGiven, pieces))
    }

    fn punches(all: &[Call]) -> Vec<(u64, u64)> {
        let all = all.iter().filter(|a| a.0 == "punch");
        all.map(|a| (a.1, a.2)).collect()
    }

    #[test]
    fn the_calls_for_a_file_are_these_and_no_more() {
        // autorewritten
        use Holes::{AsGiven, Had, Unknown};
        let ones = vec![1; 3 * HEAD];
        let zeros = vec![0; 3 * HEAD];
        let data = |n: usize| Ok(&ones[..n]);
        let none = |n: usize| Ok(&zeros[..n]);
        let head = HEAD as u64;
        let mut swap = vec![0; 4096];
        swap[4086..].copy_from_slice(b"SWAPSPACE2");
        let cases: &[(Holes, &[Piece<'_>], &[Call])] = &[
            // An empty file.
            (Unknown, &[], &[("write", 0, 0)]),
            (Had, &[], &[]),
            (AsGiven, &[], &[]),
            // A short one is one write, however it comes.
            (Unknown, &[data(5), none(5000)], &[("write", 0, 5005)]),
            (Unknown, &[none(HEAD - 1)], &[("write", 0, head - 1)]),
            // A full head is not short; its zeros come at the end, in as large pieces.
            (Unknown, &[none(HEAD)], &[("write", 0, head)]),
            (
                Unknown,
                &[none(3 * HEAD), data(1)],
                &[
                    ("write", 3 * head, 1),
                    ("write", 0, head),
                    ("write", head, head),
                    ("write", 2 * head, head),
                ],
            ),
            // The head by itself, then as the rest comes.
            (
                AsGiven,
                &[data(HEAD - 1), data(2), data(7)],
                &[
                    ("write", 0, head),
                    ("write", head, 1),
                    ("write", head + 1, 7),
                ],
            ),
            (
                AsGiven,
                &[data(HEAD + 1)],
                &[("write", 0, head), ("write", head, 1)],
            ),
            // The archive's holes, of which one can be empty: a block goes on after it.
            (
                Had,
                &[data(HEAD + 10), Err(0), data(4086)],
                &[("write", 0, head), ("write", head, 4096)],
            ),
            (
                AsGiven,
                &[data(10), Err(0), data(5)],
                &[("write", 0, 10), ("write", 10, 5)],
            ),
            (
                AsGiven,
                &[Err(HEAD as u64 + 4096), data(3)],
                &[("write", head + 4096, 3), ("punch", 0, head + 4096)],
            ),
            (
                AsGiven,
                &[data(4096), Err(8192), data(3), Err(HEAD as u64)],
                &[
                    ("write", 0, 4096),
                    ("write", 12_288, 3),
                    ("length", 12_291 + head, 0),
                    ("punch", 4096, 8192),
                    ("punch", 16_384, head),
                ],
            ),
            // Zero blocks count from the file's start; what is left of one is written.
            (
                Had,
                &[data(1), none(4095 + 4096 + 4095), data(1)],
                &[
                    ("write", 0, 4096),
                    ("write", 8192, 4096),
                    ("punch", 4096, 4096),
                ],
            ),
            (
                Had,
                &[none(4097)],
                &[("write", 4096, 1), ("punch", 0, 4096)],
            ),
            (Had, &[none(4095)], &[("write", 0, 4095)]),
            // What isn't zeros goes together.
            (
                Had,
                &[data(2 * HEAD)],
                &[("write", 0, head), ("write", head, head)],
            ),
            // A swap file is full, whatever the archive says.
            (
                AsGiven,
                &[Ok(&swap), Err(2 * HEAD as u64)],
                &[
                    ("write", 0, head),
                    ("write", head, head),
                    ("write", 2 * head, 4096),
                ],
            ),
        ];
        for (holes, pieces, want) in cases {
            let sizes = pieces.iter().map(|p| p.map(<[u8]>::len));
            let sizes: Vec<_> = sizes.collect();
            assert_eq!(told(*holes, pieces), *want, "{holes:?} {sizes:?}");
        }
    }

    /// Up to `MONDO_BIG` zeros are written; a byte more, and they are holes.
    #[test]
    fn mondos_limit_is_exact() {
        // autorewritten
        let zeros = vec![0; 3 * 4096];
        let start = MONDO_BIG - 8192;
        let of = |n: usize| told(Holes::Unknown, &[Err(start), Ok(&zeros[..n])]);
        let all = of(8192);
        assert_eq!(all, [("write", start, 8192), ("punch", 0, start)]);
        let all = of(8193);
        assert_eq!(all[0], ("write", MONDO_BIG, 1));
        assert_eq!(punches(&all).iter().map(|p| p.1).sum::<u64>(), MONDO_BIG);
        // A run that goes past it.
        let all = of(12_288);
        assert_eq!(all[0], ("length", MONDO_BIG + 4096, 0));
        assert_eq!(all[1..], [("punch", 0, MONDO_BIG + 4096)]);
        // Without zeros a longer one has no holes either.
        let ones = vec![1; HEAD];
        let out = Told::new(None);
        let mut s = FileSink::new(&out, Holes::Unknown);
        give(&mut s, &vec![Ok(&ones[..]); 1025]).unwrap();
        assert!(!s.sparse && out.all.borrow().iter().all(|a| a.0 == "write"));
    }

    /// XFS gives a growing file more room than was asked for.
    #[test]
    fn what_was_passed_over_is_given_back_at_the_end() {
        // autorewritten
        let one = vec![1; 65_536];
        let zeros = vec![0; 65_536];
        let pieces = [Ok(&one[..]), Ok(&zeros), Ok(&zeros), Ok(&one), Ok(&zeros)];
        let want = [
            ("write", 0, 65_536),
            ("write", 196_608, 65_536),
            ("length", 327_680, 0),
            ("punch", 65_536, 131_072),
            ("punch", 262_144, 65_536),
        ];
        assert_eq!(told(Holes::Had, &pieces), want);
        // By the archive's own map too.
        let all = told(Holes::AsGiven, &[Ok(&one), Err(8192), Ok(&zeros)]);
        assert_eq!(all.last(), Some(&("punch", 65_536, 8192)));
        // Nothing where nothing is a hole.
        for holes in [Holes::AsGiven, Holes::Unknown] {
            let all = told(holes, &pieces[..2]);
            assert!(all.iter().all(|a| a.0 == "write"), "{all:?}");
        }
    }

    /// `Told` has blocks of 4 KiB.
    #[test]
    fn only_whole_blocks_are_given_back() {
        // autoreviewed: original kept
        let one = [1; 100];
        for (lead, hole, want) in [
            (0, 4096, Some((0, 4096))),
            (0, 4095, None),
            (100, 8091, None),
            (100, 8092, Some((4096, 4096))),
            (100, 20_000, Some((4096, 12_288))),
        ] {
            let got = given(&[Ok(&one[..lead]), Err(hole), Ok(&one)]);
            assert_eq!(got, Vec::from_iter(want), "{lead} {hole}");
        }
    }

    /// Of the last block nothing but zeros is in the file, and it takes no room either.
    #[test]
    fn a_hole_at_the_end_is_given_back_with_the_block_it_ends_in() {
        // autorewritten
        let one = [1; 100];
        for (pieces, want) in [
            (vec![Ok(&one[..]), Err(5000)], vec![(4096, 4096)]),
            (vec![Ok(&one[..]), Err(8092)], vec![(4096, 4096)]),
            (vec![Ok(&one[..]), Err(8093)], vec![(4096, 8192)]),
            // It has something in it.
            (vec![Ok(&one[..]), Err(3000)], vec![]),
            (vec![Err(1)], vec![(0, 4096)]),
            // Not the ones before.
            (
                vec![Err(5000), Ok(&one), Err(9000)],
                vec![(0, 4096), (8192, 8192)],
            ),
            // One too small for a block is passed over.
            (
                vec![Ok(&one), Err(100), Ok(&one), Err(9000)],
                vec![(4096, 8192)],
            ),
        ] {
            let got = given(&pieces);
            assert_eq!(got, want, "{pieces:?}");
        }
    }

    #[test]
    fn a_file_ends_where_files_can() {
        // autorewritten
        let most = i64::MAX.unsigned_abs();
        assert_eq!(given(&[Err(most)]), [(0, most)]);
        assert_eq!(given(&[Err(most - 1), Err(1)]), [(0, most)]);
        let long = SinkError::File("longer than a file can be".into());
        for holes in [Holes::Had, Holes::Unknown, Holes::AsGiven] {
            let one: Piece<'_> = Ok(&[1]);
            for pieces in [
                vec![Err(most + 1)],
                vec![Err(u64::MAX)],
                vec![Err(most), one],
                vec![Err(most), Err(1)],
                vec![Err(most), Err(u64::MAX)],
            ] {
                let out = Told::new(None);
                let mut s = FileSink::new(&out, holes);
                assert_eq!(give(&mut s, &pieces), Err(long.clone()), "{pieces:?}");
                // It is remembered, and nothing more is done.
                assert_eq!(s.failed, Some(long.clone()));
                assert_eq!(out.all.take(), []);
            }
        }
    }

    /// More zeros at the start than can be remembered one by one, then the end.
    #[test]
    fn the_last_hole_stays_the_last() {
        // autorewritten
        let two = mostly_zeros(8192, &[0]);
        let half = BIG / two.len();
        let mut pieces = vec![Ok(&two[..]); half + 1];
        let tail = [vec![1; 4096], vec![0; 8192]].concat();
        pieces.push(Ok(&tail));
        let all = told(Holes::Unknown, &pieces);
        let length = all.iter().position(|a| a.0 == "length").unwrap();
        assert!(all[length + 1..].iter().all(|a| a.0 == "punch"));
        let size = all[length].1;
        assert_eq!(all.last(), Some(&("punch", size - 8192, 8192)));
        assert_eq!(punches(&all).len(), half + 2);
    }

    /// A set's file is known to have had holes only once it is past Mondo's limit.
    #[test]
    fn the_first_zeros_of_a_long_file_are_given_back_too() {
        let zeros = vec![0; 32 << 20];
        let one = [1; 4096];
        let pieces = [Ok(&one[..]), Ok(&zeros[..]), Ok(&one[..]), Ok(&zeros[..])];
        let n = 32 << 20;
        assert_eq!(
            punches(&told(Holes::Unknown, &pieces)),
            [(4096, n), (n + 8192, n)]
        );
    }

    /// Not one more than fit in `PUNCHES`, and each once and never where data are.
    #[test]
    fn many_holes_are_given_back_as_they_come() {
        // autorewritten
        let two = mostly_zeros(8192, &[0]);
        // As zeros, or by a map of them, with data that aren't a block yet.
        let ways: [&[Piece<'_>]; 2] = [&[Ok(&two)], &[Ok(&two[..1]), Err(8191)]];
        let counts = [PUNCHES - 1, PUNCHES, PUNCHES * 2 + 5];
        for (way, n) in ways.iter().flat_map(|w| counts.map(|n| (w, n))) {
            let all = told(Holes::Had, &way.repeat(n));
            let want: Vec<_> = (0..n as u64).map(|i| (i * 8192 + 4096, 4096)).collect();
            assert!(punches(&all) == want);
            // Something was written behind each that is given back before the end.
            let end = all.iter().position(|a| a.0 == "length").unwrap();
            let mut written = 0;
            for a in &all[..end] {
                match a.0 {
                    "write" => written = a.1 + a.2,
                    _ => assert!(a.1 + a.2 <= written, "{a:?}"),
                }
            }
            let early = punches(&all[..end]).len();
            assert_eq!(early > 0, n >= PUNCHES);
            assert!(n - early < PUNCHES);
        }
    }

    #[test]
    fn without_holes_the_file_is_as_good() {
        // autorewritten
        let one = vec![1; 65_536];
        let zeros = vec![0; 65_536];
        let pieces = [Ok(&one[..]), Ok(&zeros[..]), Ok(&one[..]), Ok(&zeros[..])];
        let ends = |holes, says, pieces: &[Piece<'_>]| {
            let out = Told::new(Some(("punch", 0, says)));
            let end = give(&mut FileSink::new(&out, holes), pieces);
            (punches(&out.all.into_inner()), end)
        };
        // More of them than are remembered, and after `MONDO_BIG` the first zeros too.
        let two = mostly_zeros(8192, &[0]);
        let mut many = vec![Ok(&zeros[..]), Err(MONDO_BIG)];
        many.extend(vec![Ok(&two[..]); 2 * PUNCHES]);
        let first = (65_536, MONDO_BIG);
        // The last of those that were remembered.
        let last = 65_536 + MONDO_BIG + (PUNCHES as u64 - 2) * 8192 + 4096;
        for says in [sys::EOPNOTSUPP, sys::ENOSYS, sys::ENOSPC] {
            // It is asked once, and about that one at the end.
            let all = vec![(65_536, 65_536)];
            assert_eq!(ends(Holes::Had, says, &pieces), (all, Ok(())), "{says}");
            let all = vec![first, (last, 4096)];
            assert_eq!(ends(Holes::Unknown, says, &many), (all, Ok(())), "{says}");
        }
        for says in [sys::EIO, sys::EROFS] {
            let stop = Err(SinkError::Stop(os(says)));
            let all = vec![(65_536, 65_536)];
            assert_eq!(ends(Holes::Had, says, &pieces), (all, stop.clone()));
            assert_eq!(ends(Holes::Unknown, says, &many), (vec![first], stop));
        }
    }

    /// Each call in its turn fails: that is the last one, and the sink's answer from then
    /// on to whatever comes.
    #[test]
    fn after_a_failure_nothing_more_is_written() {
        // autorewritten
        let one = vec![1; HEAD];
        let zeros = vec![0; HEAD];
        let pieces: &[Piece<'_>] = &[Ok(&one), Ok(&zeros), Ok(&one), Ok(&zeros)];
        for (holes, pieces, what, calls) in [
            (Holes::Had, pieces, "write", 2),
            (Holes::Had, pieces, "length", 1),
            // The last two are zeros.
            (Holes::Unknown, pieces, "write", 4),
            // A short file, a hole in the head, and a block that comes in two pieces.
            (Holes::Unknown, &[Ok(&one[..5])], "write", 1),
            (
                Holes::AsGiven,
                &[Ok(&one[..5]), Err(5), Ok(b"x")],
                "write",
                2,
            ),
            (Holes::Had, &[Ok(&one), Ok(b"x"), Ok(&one)], "write", 4),
        ] {
            let all = told(holes, pieces);
            assert_eq!(all.iter().filter(|c| c.0 == what).count(), calls);
            for n in 0..calls {
                for (e, stops) in [
                    (sys::ENOSPC, true),
                    (sys::EDQUOT, true),
                    (sys::EROFS, true),
                    (sys::EIO, true),
                    (EFBIG, false),
                    (sys::EPERM, false),
                ] {
                    let want = Err(if stops {
                        SinkError::Stop(os(e))
                    } else {
                        SinkError::File(format!("can't be written: {}", os(e)))
                    });
                    let out = Told::new(Some((what, n, e)));
                    let mut s = FileSink::new(&out, holes);
                    assert_eq!(give(&mut s, pieces), want, "{what} {n}");
                    let failed = all.iter().enumerate().filter(|(_, c)| c.0 == what);
                    let last = failed.map(|(i, _)| i).nth(n).unwrap();
                    assert_eq!(out.all.borrow()[..], all[..=last]);
                    let more = [s.data(b"x"), s.hole(1), s.hole(u64::MAX), s.finish()];
                    assert!(more.iter().all(|r| *r == want), "{more:?}");
                    assert_eq!(s.failed, want.err());
                    assert_eq!(out.all.borrow().len(), last + 1);
                }
            }
        }
    }

    /// What became of each byte of a file.
    #[derive(Clone, Copy, PartialEq)]
    enum Byte {
        Untouched,
        Written(u8),
        GivenBack,
    }

    /// A file with blocks of this size, on which nothing may be done twice.
    struct Strict(u64, RefCell<Vec<Byte>>);

    impl Strict {
        fn touch(&self, at: u64, new: impl ExactSizeIterator<Item = Byte>) {
            let all = &mut *self.1.borrow_mut();
            let at = usize::try_from(at).unwrap();
            let end = at + new.len();
            all.resize(all.len().max(end), Byte::Untouched);
            for (old, new) in all[at..end].iter_mut().zip(new) {
                assert!(*old == Byte::Untouched);
                *old = new;
            }
        }
    }

    impl Out for Strict {
        fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
            self.touch(at, buf.iter().map(|&b| Byte::Written(b)));
            Ok(())
        }
        fn set_len(&self, len: u64) -> io::Result<()> {
            let all = &mut *self.1.borrow_mut();
            let len = usize::try_from(len).unwrap();
            assert!(all.len() < len);
            all.resize(len, Byte::Untouched);
            Ok(())
        }
        fn block(&self) -> u64 {
            self.0
        }
        fn punch(&self, at: u64, len: u64) -> io::Result<()> {
            assert!(len > 0 && at % self.0 == 0 && len % self.0 == 0);
            let len = usize::try_from(len).unwrap();
            self.touch(at, vec![Byte::GivenBack; len].into_iter());
            Ok(())
        }
    }

    #[test]
    fn whatever_comes_the_file_is_what_was_given() {
        // autorewritten
        let mut dice = Dice::new();
        let sizes = [
            0, 1, 9, 4095, 4096, 4097, 8192, 12_289, 32_768, 65_535, 65_536, 65_537,
        ];
        for round in 0..600 {
            let holes = dice.one_of(&[Holes::Had, Holes::Unknown, Holes::AsGiven]);
            let block = dice.one_of(&[512, 1024, 4096, 65_536]);
            let mapped = dice.next(2) == 0;
            let out = Strict(block, RefCell::default());
            let mut s = FileSink::new(&out, holes);
            let mut want = Vec::new();
            for _ in 0..dice.next(12) {
                let n = dice.one_of(&sizes);
                let what = dice.next(3);
                let start = want.len();
                want.resize(start + n, u8::from(what == 0));
                if what == 1 && mapped {
                    s.hole(n as u64).unwrap();
                } else {
                    s.data(&want[start..]).unwrap();
                }
            }
            s.finish().unwrap();
            assert_eq!(s.pos, want.len() as u64);
            let all = out.1.borrow();
            // The last block goes back whole.
            let past = all.get(want.len()..).unwrap_or_default();
            assert!(past.len() < 65_536 && past.iter().all(|b| *b == Byte::GivenBack));
            for (i, &b) in want.iter().enumerate() {
                let ok = match all[i] {
                    Byte::Written(got) => got == b,
                    _ => b == 0,
                };
                assert!(ok, "{round}: {i} of {}", want.len());
            }
            if mapped {
                continue;
            }
            // Without a map it is each whole block of zeros, or none.
            let had = holes == Holes::Had;
            for (i, b) in want.chunks_exact(HOLE).enumerate() {
                let is_hole = had && b.iter().all(|&b| b == 0);
                let got = &all[i * HOLE..(i + 1) * HOLE];
                let written = got.iter().all(|b| matches!(b, Byte::Written(_)));
                assert_eq!(written, !is_hole, "{round}: block {i}");
                if is_hole && block <= 4096 {
                    assert!(got.iter().all(|b| *b == Byte::GivenBack));
                }
            }
            assert!(had || !s.sparse);
        }
    }

    // On a disk.

    /// The files of `on_a_real_file_system`: a name, what is known of its holes, and its
    /// pieces of 4 KiB, `0` for zeros, `1` for data and `9` for the two by turns, each so
    /// many times.
    type Runs = &'static [(u8, usize)];
    const REAL: [(&str, Holes, Runs); 9] = [
        // rpmdb.sqlite of rocky10-old: 74.5 MiB with a hole of 4 KiB.
        ("rpmdb", Holes::Had, &[(1, 9000), (0, 1), (1, 10_078)]),
        ("ends-in-a-hole", Holes::Had, &[(1, 5000), (0, 3000)]),
        ("starts-with-one", Holes::Had, &[(0, 3000), (1, 5000)]),
        ("holes-only", Holes::Had, &[(0, 5000)]),
        ("many", Holes::Had, &[(9, 6000)]),
        (
            "afio-long",
            Holes::Unknown,
            &[(1, 100), (0, 9000), (1, 9000)],
        ),
        // These two keep their room.
        ("afio-short", Holes::Unknown, &[(1, 100), (0, 9000)]),
        ("zeros-on-purpose", Holes::AsGiven, &[(1, 100), (0, 20_000)]),
        ("swap", Holes::Had, &[(0, 20_000)]),
    ];

    /// Files as star has them: bytes of data and of a hole by turns.  Their ends are within
    /// a block.
    const STARS: [(&str, &[usize]); 5] = [
        ("star-tail", &[5 << 20, 1_234_567]),
        ("star-small", &[100, 70_001]),
        ("star-two", &[10_000, 1 << 20, 10_000, 3_000_001]),
        ("star-short", &[9000, 100]),
        ("star-data-last", &[10_000, 3_000_001, 5000]),
    ];

    /// The files of `STARS` in DIR have no more room than the blocks with data in them.
    fn stars_on(dir: &Path) {
        // autorewritten
        let all: Vec<u8> = (1..=255).cycle().take(5 << 20).collect();
        for (name, runs) in STARS {
            let mut pieces: Vec<Piece<'_>> = Vec::new();
            let mut want = Vec::new();
            for (i, &n) in runs.iter().enumerate() {
                if i % 2 == 0 {
                    pieces.push(Ok(&all[..n]));
                    want.extend_from_slice(&all[..n]);
                } else {
                    pieces.push(Err(n as u64));
                    want.resize(want.len() + n, 0);
                }
            }
            let path = dir.join(name);
            let f = File::create_new(&path).unwrap();
            give(&mut FileSink::new(&f, Holes::AsGiven), &pieces).unwrap();
            f.sync_all().unwrap();
            drop(f);
            let f = File::open(&path).unwrap();
            assert!(fs::read(&path).unwrap() == want, "{name}");
            let size = sys::block_size(&f).unwrap();
            let counted = crate::room::tests::blocks(size, Holes::AsGiven, &pieces) * size;
            let has = f.metadata().unwrap().blocks() * 512;
            eprintln!(
                "{name}: {} bytes, {counted} with data, {has} in all",
                want.len()
            );
            let map = match sys::fs_type(&f).unwrap() {
                0xef53 => counted / (size / 4) + 4 * size,
                _ => 0,
            };
            assert!((counted..=counted + map).contains(&has), "{name}: {has}");
        }
    }

    /// On the empty file system mounted at `BKO_MONDO_HOLES_DIR`, once each on XFS, ext4,
    /// ext3, ext2 and btrfs with blocks of 4 KiB, and on XFS and ext4 with 1 KiB.  What it
    /// expects of the file system's own blocks holds there only: not on ext2 with 1 KiB,
    /// nor with clusters (`bigalloc`, FAT) or larger blocks, where all this is right and it
    /// fails.  Its files stay there, for a look with `filefrag -v`.
    #[test]
    #[ignore = "needs a directory on a file system of its own"]
    fn on_a_real_file_system() {
        // autorewritten
        let dir = std::env::var_os("BKO_MONDO_HOLES_DIR").expect("BKO_MONDO_HOLES_DIR");
        let dir = Path::new(&dir);
        let mut files = Vec::new();
        for (name, holes, runs) in REAL {
            let f = File::create_new(dir.join(name)).unwrap();
            let mut s = FileSink::new(&f, holes);
            let mut sum = Md5::new();
            let (mut at, mut full) = (0, 0);
            let mut block = vec![0; 4096];
            for &(what, n) in runs {
                for i in 0..n {
                    let data = what == 1 || what == 9 && i % 2 == 0;
                    block.fill(0);
                    if data {
                        block[at % 4096] = u8::try_from(at % 255).unwrap() + 1;
                    }
                    if name == "swap" && at == 0 {
                        block[4086..].copy_from_slice(b"SWAPSPACE2");
                    }
                    full += u64::from(data);
                    at += 1;
                    sum.update(&block);
                    s.data(&block).unwrap();
                }
            }
            s.finish().unwrap();
            if holes == Holes::AsGiven || matches!(name, "swap" | "afio-short") {
                full = at as u64;
            }
            f.sync_all().unwrap();
            files.push((name, at as u64, full, sum.finish()));
        }
        // Once all are there: what is set aside for a file goes when it's closed.
        for (name, blocks, full, want) in files {
            let f = File::open(dir.join(name)).unwrap();
            let m = f.metadata().unwrap();
            let mut sum = Md5::new();
            sum.update(&fs::read(dir.join(name)).unwrap());
            assert!(sum.finish() == want, "{name}: the contents");
            assert_eq!(m.len(), blocks * 4096, "{name}");
            let (has, map) = (sys::data_bytes(&f).unwrap() / 4096, m.blocks() / 8);
            eprintln!("{name}: {blocks} blocks, {full} with data; {has} of them, {map} in all");
            assert_eq!(has, full, "{name}");
            // The file system's own come on top: on ext2 its map, elsewhere those for the
            // many pieces of one file.
            let ext = sys::fs_type(&f).unwrap() == 0xef53;
            let own = match name {
                "many" => 40,
                _ if ext => blocks / 1000 + 2,
                _ => 0,
            };
            assert!((full..=full + own).contains(&map), "{name}: {map}");
        }
        stars_on(dir);
    }
}
