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
            self.owner_failed(&err.to_string());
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
                let (uid, gid) = (got.uid(), got.gid());
                self.owner_failed(&format!("the file system made it {uid}:{gid}"));
                if !is_dir && !is_link && mode & 0o6000 != 0 {
                    // As in `dress`; it's 1777 or nothing now.
                    let set = sys::chmod(&self.dir, self.name, mode & 0o1777);
                    self.why_not("setting its mode", set)?;
                }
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

    fn owner_failed(&mut self, why: &str) {
        let e = self.e;
        let bits = if e.kind != Kind::Dir && e.mode & 0o6000 != 0 {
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

fn has_swap_signature(head: &[u8]) -> bool {
    [4 << 10, 8 << 10, 16 << 10, 64 << 10].iter().any(|&page| {
        head.get(page - 10..page)
            .is_some_and(|s| s == b"SWAPSPACE2" || s == b"SWAP-SPACE")
    })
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
            let n = usize::try_from(len).map_or(HEAD, |n| n.min(HEAD));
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
    /// What is a hole for sure, and may have got room all the same: at most `PUNCHES`.
    skipped: Vec<(u64, u64)>,
    /// Whether the file system has holes, as far as it has said.
    punches: bool,
    sparse: bool,
    failed: Option<SinkError>,
}

impl DataSink for FileSink<'_> {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        self.guard(|s| {
            let mut buf = buf;
            if let Some(head) = &mut s.head {
                let (now, rest) = buf.split_at(buf.len().min(HEAD - head.len()));
                head.extend_from_slice(now);
                buf = rest;
                if head.len() < HEAD {
                    return Ok(());
                }
                s.settle()?;
            }
            s.emit(buf)
        })
    }

    fn hole(&mut self, len: u64) -> Result<(), SinkError> {
        self.guard(|s| {
            let mut len = len;
            if let Some(head) = &mut s.head {
                let room = HEAD - head.len();
                let now = usize::try_from(len).map_or(room, |n| n.min(room));
                s.head_holes.push((head.len(), now));
                head.resize(head.len() + now, 0);
                len -= now as u64;
                if head.len() < HEAD {
                    return Ok(());
                }
                s.settle()?;
            }
            s.pass(len)
        })
    }
}

impl<'a> FileSink<'a> {
    pub(crate) fn new(file: &'a dyn Out, holes: Holes) -> Self {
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
        if let Some(e) = &self.failed {
            return Err(e.clone());
        }
        let r = f(self);
        if let Err(e) = &r {
            self.failed = Some(e.clone());
        }
        r
    }

    /// The head is all there: whether holes are allowed, then the head
    /// itself.
    fn settle(&mut self) -> Result<(), SinkError> {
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

    fn emit(&mut self, mut buf: &[u8]) -> Result<(), SinkError> {
        let end = self.after(buf.len() as u64)?;
        if buf.is_empty() {
            return Ok(());
        }
        if self.swap || self.holes == Holes::AsGiven {
            self.write(buf, self.pos)?;
            self.pos = end;
            return Ok(());
        }
        if !self.part.is_empty() {
            let (now, rest) = buf.split_at(buf.len().min(HOLE - self.part.len()));
            self.part.extend_from_slice(now);
            self.pos += now.len() as u64;
            buf = rest;
            if self.part.len() < HOLE {
                return Ok(());
            }
            let block = std::mem::take(&mut self.part);
            self.blocks(&block, self.pos - HOLE as u64)?;
        }
        let whole = buf.len() - buf.len() % HOLE;
        self.blocks(&buf[..whole], self.pos)?;
        self.part.extend_from_slice(&buf[whole..]);
        self.pos = end;
        Ok(())
    }

    /// Whole blocks at AT: what isn't zeros in as few writes as can be.
    fn blocks(&mut self, buf: &[u8], at: u64) -> Result<(), SinkError> {
        let is_zero = |b: &[u8]| b.iter().all(|&x| x == 0);
        for run in buf
            .chunks(HOLE)
            .map(|b| (is_zero(b), b.len()))
            .scan(0, |start, (zero, len)| {
                let s = *start;
                *start += len;
                Some((zero, s, s + len))
            })
            .fold(Vec::<(bool, usize, usize)>::new(), |mut runs, r| {
                match runs.last_mut() {
                    Some(last) if last.0 == r.0 => last.2 = r.2,
                    _ => runs.push(r),
                }
                runs
            })
        {
            let (zero, start, end) = run;
            let from = at + start as u64;
            if zero {
                self.zero_run(from, (end - start) as u64)?;
            } else {
                self.write(&buf[start..end], from)?;
            }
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

    /// LEN bytes at AT are a hole, and nothing is written to them.  XFS has given them
    /// room all the same, if they come soon after the end of what was written: while a
    /// file grows it sets some aside behind its end.
    fn skip(&mut self, at: u64, len: u64) -> Result<(), SinkError> {
        self.sparse = true;
        if self.punches {
            add(&mut self.skipped, at, len);
        }
        if self.skipped.len() < PUNCHES {
            return Ok(());
        }
        // Behind the last one more can still be set aside.
        let last = self.skipped.pop();
        self.punch(None)?;
        self.skipped.extend(last);
        Ok(())
    }

    /// The room of what was skipped goes back, in whole blocks.  Without that the file is
    /// as good, but larger.  END is the file's, once nothing more is written: the block a
    /// hole ends in there has nothing else in it.
    fn punch(&mut self, end: Option<u64>) -> Result<(), SinkError> {
        if self.skipped.is_empty() {
            return Ok(());
        }
        let block = self.file.block();
        for (at, len) in std::mem::take(&mut self.skipped) {
            let mut to = at + len;
            let up = to.checked_next_multiple_of(block);
            match up.filter(|&n| Some(to) == end && i64::try_from(n).is_ok()) {
                Some(up) => to = up,
                None if Some(to) == end => {}
                None => to -= to % block,
            }
            let Some(at) = at.checked_next_multiple_of(block).filter(|&at| at < to) else {
                continue;
            };
            match self.file.punch(at, to - at) {
                Ok(()) => {}
                // The rest of the disk isn't in order either.
                Err(e) if matches!(e.raw_os_error(), Some(sys::EIO | sys::EROFS)) => {
                    return Err(failure(&e));
                }
                Err(_) => {
                    self.punches = false;
                    break;
                }
            }
        }
        Ok(())
    }

    /// The end of the file, or of what could be read of it.
    pub(crate) fn finish(&mut self) -> Result<(), SinkError> {
        self.guard(|s| {
            if s.holes == Holes::Unknown {
                if let Some(head) = &s.head {
                    // Too short for holes: one write.
                    s.swap = has_swap_signature(head);
                    let head = std::mem::take(&mut s.head).unwrap_or_default();
                    s.write(&head, 0)?;
                    s.pos = head.len() as u64;
                }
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

/// So many ranges are remembered before their room goes back, 16 bytes each.
const PUNCHES: usize = 8192;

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
    use crate::meta::{Names, finish};
    use crate::room::Volume;
    use crate::target::testing::{Tmp, as_root, mount_tmpfs, rel, target};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    fn entry(path: &str, kind: Kind) -> Entry {
        Entry {
            path: rel(path),
            kind,
            file: None,
            has_data: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            mtime: Time {
                sec: 1_000_000_000,
                nsec: 0,
            },
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None,
        }
    }

    struct World {
        target: Target,
        later: Later,
        report: Report,
        /// `Entry::file` of the last member of each path.
        files: BTreeMap<RelPath, u64>,
    }

    impl World {
        fn new(t: &Tmp) -> Self {
            Self {
                target: target(t),
                later: Later::default(),
                report: Report::default(),
                files: BTreeMap::new(),
            }
        }

        fn at(&self, p: &str) -> std::path::PathBuf {
            self.target.path.join(p)
        }

        fn put(&mut self, e: &Entry) -> bool {
            self.fill(e, &mut |out| {
                out.data(b"data")?;
                Ok(DataEnd {
                    bytes: 4,
                    ..DataEnd::default()
                })
            })
            .unwrap()
        }

        fn fill(&mut self, e: &Entry, fill: &mut Fill<'_>) -> Result<bool, Stopped> {
            let file = e.file.or_else(|| match &e.kind {
                Kind::HardLink { to } => self.files.get(to).copied(),
                _ => Some(self.files.values().max().map_or(0, |n| n + 1)),
            });
            file.map(|f| self.files.insert(e.path.clone(), f));
            let e = &Entry { file, ..e.clone() };
            let (later, report) = (&mut self.later, &mut self.report);
            put(&mut self.target, e, Holes::Unknown, fill, later, report)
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
    }

    fn meta(p: &Path) -> Metadata {
        p.symlink_metadata().unwrap()
    }

    #[test]
    fn every_kind_comes_back_with_its_owner_mode_and_times() {
        let name = "write::tests::every_kind_comes_back_with_its_owner_mode_and_times";
        let Some(tmp) = as_root(name) else {
            return;
        };
        let mut world = World::new(&tmp);
        let mut f = entry("f", Kind::File);
        (f.uid, f.gid, f.mode) = (1000, 65534, 0o6755);
        f.mtime = Time {
            sec: -5,
            nsec: 250_000_001,
        };
        f.atime = Some(Time { sec: 7, nsec: 8 });
        f.xattrs = vec![
            (b"user.a".to_vec(), b"\0v".to_vec()),
            // cap_net_raw=ep, as in the real backup.
            (
                b"security.capability".to_vec(),
                b"\x01\0\0\x02\0\x20\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
            ),
        ];
        assert!(world.put(&f));
        let m = meta(&world.at("f"));
        assert_eq!((m.uid(), m.gid(), m.mode()), (1000, 65534, 0o106_755));
        assert_eq!((m.mtime(), m.mtime_nsec()), (-5, 250_000_001));
        assert_eq!((m.atime(), m.atime_nsec()), (7, 8));
        let root = world.target.root().clone();
        for (a, v) in &f.xattrs {
            let got = sys::get_xattr(&root, b"f", a).unwrap();
            assert_eq!(got.as_ref(), Some(v), "{}", show(a));
        }

        let to = b"/a\xff/../x".to_vec();
        let mut link = entry("l", Kind::Symlink { target: to.clone() });
        (link.uid, link.gid) = (5, 6);
        assert!(world.put(&link));
        let m = meta(&world.at("l"));
        assert_eq!((m.uid(), m.gid(), m.mtime()), (5, 6, 1_000_000_000));
        assert_eq!(
            fs::read_link(world.at("l")).unwrap().as_os_str().as_bytes(),
            to
        );

        assert!(world.put(&entry("h", Kind::HardLink { to: rel("f") })));
        assert_eq!(meta(&world.at("h")).ino(), meta(&world.at("f")).ino());
        for (n, kind, mode) in [("p", Kind::Fifo, 0o010_640), ("s", Kind::Socket, 0o140_640)] {
            let mut e = entry(n, kind);
            (e.mode, e.uid) = (0o640, 3);
            assert!(world.put(&e));
            let m = meta(&world.at(n));
            assert_eq!((m.mode(), m.uid(), m.mtime()), (mode, 3, 1_000_000_000));
        }
        assert_eq!(world.codes(), []);

        // A device needs the real root; without it, it's on the report.
        let null = Kind::Char { major: 1, minor: 3 };
        if world.put(&entry("null", null)) {
            assert_eq!(meta(&world.at("null")).rdev(), 0x103);
        } else {
            assert_eq!(world.codes(), [Code::NotCreated]);
            assert!(!world.at("null").exists());
        }
        let c = world.report.counts;
        assert_eq!((c.files, c.symlinks, c.hard_links), (1, 1, 1));
        assert_eq!((c.specials, c.xattrs, c.bytes), (2, 2, 4));
    }

    #[test]
    fn an_owner_that_cannot_be_set_takes_setuid_with_it() {
        let name = "write::tests::an_owner_that_cannot_be_set_takes_setuid_with_it";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        // -1 is "leave it" to the kernel, which then says that it worked.
        for (n, uid) in [("a", u32::MAX), ("b", 4_000_000_000)] {
            let mut e = entry(n, Kind::File);
            (e.uid, e.mode) = (uid, 0o4755);
            assert!(w.put(&e));
            let m = meta(&w.at(n));
            if m.uid() == uid {
                continue; // the real root can
            }
            assert_eq!(m.mode() & 0o7777, 0o755, "{n}");
            assert_eq!(w.codes().last(), Some(&Code::Owner));
        }
        assert!(!w.codes().is_empty());
    }

    #[test]
    fn what_is_in_the_way_goes_or_stays_as_the_design_says() {
        let name = "write::tests::what_is_in_the_way_goes_or_stays_as_the_design_says";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let link = |to: &str| Kind::Symlink {
            target: to.as_bytes().to_vec(),
        };
        // A link and then a file of its name: the link's target is left be.
        assert!(w.put(&entry("victim", Kind::File)));
        assert!(w.put(&entry("x", link("victim"))));
        assert!(w.put(&entry("x", Kind::File)));
        assert!(meta(&w.at("x")).is_file());
        assert_ne!(meta(&w.at("x")).ino(), meta(&w.at("victim")).ino());
        assert_eq!((w.codes(), w.notes()), (vec![], vec![Code::Repeated]));

        // Two times the same directory: nothing to say.
        let mut d = entry("d", Kind::Dir);
        d.mode = 0o1777;
        assert!(w.put(&d) && w.put(&d));
        assert_eq!(meta(&w.at("d")).mode() & 0o7777, 0o1777);
        assert_eq!(w.notes().len(), 1);

        // A directory with something in it stays, and keeps its times; an
        // empty one goes.
        assert!(w.put(&entry("d/f", Kind::File)));
        assert!(!w.put(&entry("d", link("/"))));
        assert!(!w.put(&entry("d", Kind::File)));
        assert!(w.at("d/f").exists());
        assert_eq!(fs::read_dir(w.at("d")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(w.at("")).unwrap().count(), 3);
        assert!(w.put(&entry("e", Kind::Dir)));
        assert!(w.put(&entry("e", Kind::File)));
        assert!(w.put(&entry("e", Kind::Dir)));
        assert!(meta(&w.at("e")).is_dir());
        assert_eq!(w.codes(), [Code::TypeConflict; 4]);

        // The root is a directory or nothing.
        assert!(!w.put(&entry(".", link("/etc"))));
        assert!(w.put(&entry(".", Kind::Dir)));
        assert_eq!(w.codes().len(), 5);

        // A link to its own name, which afio loses.
        assert!(w.put(&entry("x", Kind::HardLink { to: rel("x") })));
        assert_eq!(fs::read(w.at("x")).unwrap(), b"data");
        assert!(!w.put(&entry("y", Kind::HardLink { to: rel("gone") })));
        assert!(!w.put(&entry("y", Kind::HardLink { to: rel("d") })));
        assert_eq!(w.codes()[5..], [Code::LinkTarget; 2]);
        w.finish();
        assert_eq!(meta(&w.at("d")).mtime(), 1_000_000_000);
    }

    /// `room` counts what is made here: whatever comes, in whatever order, on two file
    /// systems.  A tmpfs says how many inodes and pages it has given away.
    #[test]
    fn what_is_counted_before_is_what_is_made() {
        let name = "write::tests::what_is_counted_before_is_what_is_made";
        let Some(t) = as_root(name) else {
            return;
        };
        // xorshift, so that each run is the same.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let int = |n: u64| usize::try_from(n).unwrap();
        for round in 0..60 {
            let top = t.0.join(round.to_string());
            mount_tmpfs(&top, "size=16m,nr_inodes=1000,mode=755");
            mount_tmpfs(&top.join("m"), "size=16m,nr_inodes=1000");
            let mut w = World {
                target: Target::open(&top, &[]).unwrap(),
                later: Later::default(),
                report: Report::default(),
                files: BTreeMap::new(),
            };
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
                let parts = (0..=next(3)).map(|_| ["a", "b", "c", "m"][int(next(4))]);
                let path = parts.collect::<Vec<_>>().join("/");
                // As long as its number says.
                let data = |file: u64| vec![1; int(file * 2741 % 9000)];
                let old = first + next(files - first + 1);
                let (kind, file, has_data) = match next(9) {
                    0 | 1 => (Kind::Dir, None, false),
                    2 => (Kind::Symlink { target: "a".into() }, None, false),
                    3 => (Kind::Fifo, None, false),
                    4..6 => (Kind::File, Some(files), false),
                    // Of the last number there is no file yet.
                    n => (Kind::HardLink { to: rel("x") }, Some(old), n == 8),
                };
                files += u64::from(kind == Kind::File || file == Some(files));
                let own = data(file.unwrap_or(0));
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
                let (later, report) = (&mut w.later, &mut w.report);
                put(&mut w.target, &e, Holes::Unknown, fill, later, report).unwrap();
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
                if next(40) == 0 {
                    w.later.links_mut().next_set();
                    room.next_set();
                    first = files;
                }
            }
        }
    }

    #[test]
    fn an_earlier_copy_goes_only_when_the_later_one_is_there() {
        let name = "write::tests::an_earlier_copy_goes_only_when_the_later_one_is_there";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let text = |w: &World| {
            let l = w.report.incomplete_list().items();
            l.last().unwrap().text.clone()
        };
        // No kernel has this number, whoever asks.
        let no = Kind::Char {
            major: 1 << 12,
            minor: 0,
        };
        assert!(w.put(&entry("a", Kind::File)));
        assert!(!w.put(&entry("a", no.clone())));
        assert_eq!(fs::read(w.at("a")).unwrap(), b"data");
        assert_eq!((w.codes(), w.notes()), (vec![Code::NotCreated], vec![]));
        assert!(text(&w).contains("earlier copy") && text(&w).contains("instead"));
        assert!(w.put(&entry("d", Kind::Dir)));
        assert!(!w.put(&entry("d", no)));
        assert!(meta(&w.at("d")).is_dir());

        // A file's room is needed first, and then nothing is left.
        let made = w.fill(&entry("a", Kind::File), &mut |out| {
            out.hole(u64::MAX)?;
            Ok(DataEnd::default())
        });
        assert!(!made.unwrap() && !w.at("a").exists());
        assert!(text(&w).contains("removed for it"), "{}", text(&w));
        assert_eq!(w.notes(), []);

        // The name it is made under can be the backup's own.
        let beside = std::str::from_utf8(BESIDE).unwrap();
        assert!(w.put(&entry(beside, Kind::File)));
        for _ in 0..2 {
            assert!(w.put(&entry("p", Kind::Fifo)));
        }
        assert_eq!(fs::read(w.at(beside)).unwrap(), b"data");
        assert_eq!(w.notes(), [Code::Repeated]);
        w.finish();
        assert_eq!(meta(&w.at("d")).mtime(), 1_000_000_000);
        assert_eq!(fs::read_dir(w.at("")).unwrap().count(), 3);
    }

    #[test]
    fn what_is_wrong_with_a_file_is_told_under_each_of_its_names() {
        let name = "write::tests::what_is_wrong_with_a_file_is_told_under_each_of_its_names";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let link = |n: &str, to: &str| entry(n, Kind::HardLink { to: rel(to) });
        let made = w.fill(&entry("a", Kind::File), &mut |_| {
            Err(DataError::Bad("a wrong CRC".into()))
        });
        assert!(made.unwrap());
        assert!(w.put(&link("b", "a")) && w.put(&link("c", "b")));
        assert_eq!(w.codes(), [Code::DataDamaged; 3]);
        // Another file of that name has nothing wrong.
        assert!(w.put(&entry("a", Kind::File)) && w.put(&link("d", "a")));
        assert_eq!(w.codes().len(), 3);

        // An ACL that waits, and can't be set in the end.
        let mut e = entry("e", Kind::File);
        e.acl_access = acl::tests::acl("u::6,u:nobody-has-it:4,g::4,m::4,o::4");
        assert!(w.put(&e) && w.put(&link("f", "e")) && w.put(&link("g", "e")));
        assert!(w.put(&entry("g", Kind::File)));
        w.finish();
        let of = |w: &World, from: usize| -> Vec<_> {
            let l = &w.report.incomplete_list().items()[from..];
            let path = |i: &Item| String::from_utf8(i.path.clone().unwrap()).unwrap();
            l.iter().map(|i| (i.code, path(i))).collect()
        };
        let unknown = |n: &str| (Code::UnknownName, n.to_string());
        assert_eq!(of(&w, 3), [unknown("e"), unknown("f")]);

        // Its first name goes while the ACL waits, to a file with nothing
        // wrong; then what is said is said of the names it has left.
        let mut w = World::new(&t);
        let file = Some(77);
        e.file = file;
        let mut late = link("j", "e");
        late.file = file;
        assert!(w.put(&e) && w.put(&link("h", "e")) && w.put(&link("i", "e")));
        assert!(w.put(&entry("e", Kind::File)) && w.put(&link("k", "e")));
        assert!(w.put(&late));
        w.finish();
        assert_eq!(of(&w, 0), ["h", "i", "j"].map(unknown));
    }

    /// XFS takes a default ACL under this name as well, and hands it on to
    /// whatever is made in the directory from then on.
    #[test]
    fn an_acl_in_xfss_own_form_waits_until_all_files_are_there() {
        let name = "write::tests::an_acl_in_xfss_own_form_waits_until_all_files_are_there";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let get = |w: &World, attr| sys::get_xattr(w.target.root(), b"d", attr).unwrap();
        let mut d = entry("d", Kind::Dir);
        d.xattrs = [acl::XFS[0], acl::XFS[1], b"user.a"]
            .map(|a| (a.to_vec(), b"v".to_vec()))
            .to_vec();
        assert!(w.put(&d) && w.put(&entry("d/f", Kind::File)));
        // A namespace's root is refused it, which would show here by now.
        assert_eq!(w.codes(), []);
        assert!(w.later.links().has_acls(&rel("d")));
        assert_eq!(get(&w, b"user.a").unwrap(), b"v");
        assert!(acl::XFS.iter().all(|a| get(&w, a).is_none()));
        w.finish();
        for (i, a) in acl::XFS.into_iter().enumerate() {
            match get(&w, a) {
                Some(v) => assert_eq!((v, w.codes()), (b"v".to_vec(), vec![])),
                None => assert_eq!(w.codes().get(i), Some(&Code::Xattr)),
            }
        }
    }

    #[test]
    fn an_acl_is_set_though_its_files_first_name_went_to_another() {
        let name = "write::tests::an_acl_is_set_though_its_files_first_name_went_to_another";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let mut x = entry("x", Kind::File);
        x.acl_access = acl::tests::acl("u::6,u:x:4:7,g::4,m::4,o::4");
        assert!(w.put(&x) && w.put(&entry("y", Kind::HardLink { to: rel("x") })));
        // By a file of the next set.
        w.later.links_mut().next_set();
        assert!(w.put(&entry("x", Kind::File)));
        w.finish();
        assert_eq!(w.codes(), []);
        let has = |n: &[u8]| sys::get_xattr(w.target.root(), n, acl::ACCESS).unwrap();
        assert!(has(b"y").is_some() && has(b"x").is_none());
    }

    #[test]
    fn a_link_to_another_file_system_is_a_copy() {
        let name = "write::tests::a_link_to_another_file_system_is_a_copy";
        let Some(tmp) = as_root(name) else {
            return;
        };
        let top = tmp.0.join("t");
        mount_tmpfs(&top, "size=4m");
        mount_tmpfs(&top.join("boot"), "size=4m");
        let mut w = World {
            target: Target::open(&top, &[]).unwrap(),
            later: Later::default(),
            report: Report::default(),
            files: BTreeMap::new(),
        };
        let link = |n: &str, to: &str| {
            let mut e = entry(n, Kind::HardLink { to: rel(to) });
            (e.uid, e.gid, e.mode) = (3, 4, 0o4711);
            e
        };
        let mut f = link("f", "f");
        f.kind = Kind::File;
        f.atime = Some(Time { sec: 5, nsec: 6 });
        assert!(w.put(&f));
        // star repeats these for each name; afio's come from the lists.
        let mut second = link("boot/f", "f");
        second.xattrs = vec![(b"user.k".to_vec(), b"v".to_vec())];
        second.acl_access = acl::tests::acl("u::7,u:5:1,g::1,m::1,o::1");
        assert!(w.put(&second));
        assert!(w.later.links().has_acls(&rel("boot/f")));
        let m = meta(&w.at("boot/f"));
        assert_eq!((m.uid(), m.gid(), m.mode()), (3, 4, 0o104_711));
        assert_eq!((m.mtime(), m.nlink()), (1_000_000_000, 1));
        assert_eq!(fs::read(w.at("boot/f")).unwrap(), b"data");
        let dir = File::open(w.at("boot")).unwrap();
        let got = sys::get_xattr(&dir, b"f", b"user.k").unwrap();
        assert_eq!(got.as_deref(), Some(&b"v"[..]));
        // Copying read the first one.
        let m = meta(&w.at("f"));
        assert_eq!((m.atime(), m.atime_nsec()), (5, 6));
        let to = b"/x/../y".to_vec();
        assert!(w.put(&entry("l", Kind::Symlink { target: to.clone() })));
        assert!(w.put(&link("boot/l", "l")));
        let got = fs::read_link(w.at("boot/l")).unwrap();
        assert_eq!(got.as_os_str().as_bytes(), to);
        assert_eq!((w.codes(), w.notes()), (vec![], vec![Code::SplitLink; 2]));
        let c = w.report.counts;
        assert_eq!((c.files, c.symlinks, c.hard_links), (2, 2, 0));

        // Damaged data are, there too.
        let made = w.fill(&entry("bad", Kind::File), &mut |out| {
            out.data(b"half")?;
            Err(DataError::Bad("a wrong CRC".into()))
        });
        assert!(made.unwrap() && w.put(&link("boot/bad", "bad")));
        assert_eq!(w.codes(), [Code::DataDamaged; 2]);
    }

    /// The data once a file system, however many names it has there: with a
    /// copy a name a group that fits would fill it.
    #[test]
    fn names_that_share_a_file_system_stay_linked_there() {
        let name = "write::tests::names_that_share_a_file_system_stay_linked_there";
        let Some(tmp) = as_root(name) else {
            return;
        };
        let top = tmp.0.join("t");
        for (at, size) in [("", "16m"), ("boot", "8m"), ("var", "8m")] {
            mount_tmpfs(&top.join(at), &format!("size={size}"));
        }
        let mut w = World {
            target: Target::open(&top, &[]).unwrap(),
            later: Later::default(),
            report: Report::default(),
            files: BTreeMap::new(),
        };
        let link = |n: &str, to: &str| entry(n, Kind::HardLink { to: rel(to) });
        let ino = |w: &World, n: &str| meta(&w.at(n)).ino();
        let big = vec![7; 3 << 20];
        let made = w.fill(&entry("a", Kind::File), &mut |out| {
            out.data(&big)?;
            Err(DataError::Bad("a wrong CRC".into()))
        });
        assert!(made.unwrap());
        let mut names = vec!["a".to_string()];
        for n in 0..8 {
            for at in ["boot", "var"] {
                let mut e = link(&format!("{at}/{n}"), "a");
                // On the report for each of the names that are one file.
                e.acl_access = acl::tests::acl("u::6,u:nobody-has-it:4,g::4,m::4,o::4");
                assert!(w.put(&e));
                names.push(e.path.show()[1..].to_string());
            }
        }
        assert!(w.put(&link("b", "a")));
        for at in ["boot", "var"] {
            let m = meta(&w.at(&format!("{at}/0")));
            assert_eq!((m.nlink(), m.len()), (8, 3 << 20));
            assert_eq!(ino(&w, &format!("{at}/7")), m.ino());
        }
        assert_eq!(meta(&w.at("a")).nlink(), 2);
        assert_eq!(w.notes(), [Code::SplitLink; 16]);
        assert_eq!(w.codes(), [Code::DataDamaged; 18]);
        let c = w.report.counts;
        assert_eq!((c.files, c.hard_links), (3, 15));
        w.finish();
        let unknown = |c: &&Code| **c == Code::UnknownName;
        assert_eq!(w.codes().iter().filter(unknown).count(), 16);

        // The copy itself once more is the same file already.
        let was = ino(&w, "boot/0");
        assert!(w.put(&link("boot/0", "a")));
        assert_eq!((ino(&w, "boot/0"), ino(&w, "boot/1")), (was, was));

        // Another file has the copy's name, then the first one's: neither
        // is what a later name is linked to.
        assert!(w.put(&entry("boot/0", Kind::File)));
        for n in 1..8 {
            fs::remove_file(w.at(&format!("boot/{n}"))).unwrap();
        }
        assert!(w.put(&link("boot/x", "a")) && w.put(&link("boot/y", "a")));
        assert_ne!(ino(&w, "boot/x"), ino(&w, "boot/0"));
        assert_eq!(ino(&w, "boot/x"), ino(&w, "boot/y"));
        assert_eq!(meta(&w.at("boot/y")).len(), 3 << 20);
        // A copy that can't be linked to, for whatever reason: a new one.
        for n in ["boot/x", "boot/y"] {
            fs::remove_file(w.at(n)).unwrap();
        }
        assert!(w.put(&link("boot/v", "a")) && w.put(&link("boot/w", "a")));
        assert_eq!(ino(&w, "boot/v"), ino(&w, "boot/w"));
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
        assert!(w.put(&entry("a", Kind::File)) && w.put(&entry("b", Kind::File)));
        assert!(w.put(&u) && w.put(&c));
        assert_eq!(ino(&w, "boot/u"), ino(&w, "boot/v"));
        assert_eq!(
            (meta(&w.at("c")).len(), meta(&w.at("a")).len()),
            (3 << 20, 4)
        );
        assert!(w.put(&link("boot/z", "a")));
        assert_eq!(fs::read(w.at("boot/z")).unwrap(), b"data");
        assert_eq!(meta(&w.at("boot/z")).nlink(), 1);
    }

    /// FAT has no links, and ext4 no more than 65000 to a file.
    #[test]
    fn where_no_link_can_be_made_a_name_is_a_copy() {
        let name = "write::tests::where_no_link_can_be_made_a_name_is_a_copy";
        let Some(t) = as_root(name) else {
            return;
        };
        for (most, e, inodes, notes) in [(1, sys::EPERM, 5, 4), (2, sys::EMLINK, 3, 3)] {
            let mut w = World::new(&t);
            sys::LINKS_MAX.set(Some((most, e)));
            let at = |n: usize| format!("{e}-{n}");
            assert!(w.put(&entry(&at(0), Kind::File)));
            for n in 1..5 {
                let mut e = entry(&at(n), Kind::HardLink { to: rel(&at(0)) });
                // Some have data of their own in the backup, some don't.
                e.has_data = n % 2 == 1;
                assert!(w.put(&e));
            }
            sys::LINKS_MAX.set(None);
            let mut all: Vec<_> = (0..5).map(|n| meta(&w.at(&at(n))).ino()).collect();
            all.dedup();
            assert_eq!(all.len(), inodes);
            for n in 0..5 {
                assert_eq!(fs::read(w.at(&at(n))).unwrap(), b"data");
            }
            assert_eq!(w.codes(), []);
            // Each name that isn't one with the first.
            assert_eq!(w.notes(), vec![Code::SplitLink; notes]);
        }

        // What is wrong with the first one's data is wrong with a copy's.
        let mut w = World::new(&t);
        let made = w.fill(&entry("bad", Kind::File), &mut |out| {
            out.data(b"half")?;
            Err(DataError::Bad("a wrong CRC".into()))
        });
        sys::LINKS_MAX.set(Some((1, sys::EPERM)));
        assert!(made.unwrap() && w.put(&entry("bad2", Kind::HardLink { to: rel("bad") })));
        assert_eq!(w.codes(), [Code::DataDamaged; 2]);
    }

    #[test]
    fn a_link_lost_for_want_of_memory_is_reported() {
        let name = "write::tests::a_link_lost_for_want_of_memory_is_reported";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.later.fill_up();
        let mut link = entry("b", Kind::HardLink { to: rel("a") });
        assert!(w.put(&entry("a", Kind::File)) && !w.put(&link));
        link.has_data = true;
        assert!(w.put(&link));
        assert_eq!(fs::read(w.at("b")).unwrap(), b"data");
        assert_eq!(w.codes(), [Code::LinkTarget; 2]);
        for i in w.report.incomplete_list().items() {
            assert!(i.text.contains("too many names"), "{}", i.text);
        }
    }

    #[test]
    fn an_attribute_without_room_stops_the_run_only_on_a_full_file_system() {
        let name =
            "write::tests::an_attribute_without_room_stops_the_run_only_on_a_full_file_system";
        let Some(t) = as_root(name) else {
            return;
        };
        let w = World::new(&t); // 16 MiB
        let full = |code| {
            let e = io::Error::from_raw_os_error(code);
            unless_full(&w.target, &rel("a"), "x", e)
        };
        // The value was too long for the file.
        assert!(full(sys::ENOSPC).is_ok());
        assert!(full(sys::EIO).is_err());
        fs::write(w.at("a"), vec![1; (16 << 20) - (512 << 10)]).unwrap();
        assert!(full(sys::ENOSPC).is_err());
        assert!(full(sys::EPERM).is_ok());
    }

    #[test]
    fn a_mount_point_is_never_replaced_and_mounts_are_crossed() {
        let name = "write::tests::a_mount_point_is_never_replaced_and_mounts_are_crossed";
        let Some(t) = as_root(name) else {
            return;
        };
        let top = t.0.join("t");
        mount_tmpfs(&top, "size=4m");
        mount_tmpfs(&top.join("boot"), "size=4m");
        let mut w = World {
            target: Target::open(&top, &[]).unwrap(),
            later: Later::default(),
            report: Report::default(),
            files: BTreeMap::new(),
        };
        assert!(w.put(&entry("boot", Kind::Dir)));
        assert!(!w.put(&entry("boot", Kind::File)));
        assert_eq!(w.codes(), [Code::TypeConflict]);
        assert!(w.put(&entry("boot/vmlinuz", Kind::File)));
        assert_ne!(meta(&w.at("boot/vmlinuz")).dev(), meta(&top).dev());
        w.finish();
        assert_eq!(meta(&w.at("boot")).mtime(), 1_000_000_000);
    }

    #[test]
    fn nothing_goes_through_a_link_on_the_way() {
        let name = "write::tests::nothing_goes_through_a_link_on_the_way";
        let Some(t) = as_root(name) else {
            return;
        };
        let out = t.0.join("outside");
        fs::create_dir(&out).unwrap();
        let mut w = World::new(&t);
        let to = out.as_os_str().as_bytes().to_vec();
        assert!(w.put(&entry("l", Kind::Symlink { target: to })));
        for (p, kind) in [
            ("l/f", Kind::File),
            ("l/a/b", Kind::Dir),
            ("l/h", Kind::HardLink { to: rel("l") }),
        ] {
            assert!(!w.put(&entry(p, kind)));
        }
        // A link's own target isn't reached through one either.
        fs::write(out.join("secret"), b"x").unwrap();
        let to = rel("l/secret");
        assert!(!w.put(&entry("h", Kind::HardLink { to })));
        let want = [
            Code::NotCreated,
            Code::NotCreated,
            Code::NotCreated,
            Code::LinkTarget,
        ];
        assert_eq!(w.codes(), want);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }

    #[test]
    fn a_parent_the_backup_lacks_is_made_and_noted_at_the_end() {
        let name = "write::tests::a_parent_the_backup_lacks_is_made_and_noted_at_the_end";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        assert!(w.put(&entry("a/b/f", Kind::File)));
        // Its own entry comes later: no longer missing.
        let mut a = entry("a", Kind::Dir);
        (a.uid, a.mode) = (9, 0o700);
        assert!(w.put(&a));
        assert_eq!(meta(&w.at("a/b")).mode() & 0o7777, 0o755);
        w.finish();
        let notes = w.report.note_list().items();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].code, Code::ParentMade);
        assert_eq!(notes[0].path.as_deref(), Some(&b"a/b"[..]));
        let m = meta(&w.at("a"));
        assert_eq!((m.uid(), m.mode() & 0o7777), (9, 0o700));
        assert_eq!(m.mtime(), 1_000_000_000);
    }

    #[test]
    fn damaged_data_are_kept_and_unwritable_ones_are_not() {
        let name = "write::tests::damaged_data_are_kept_and_unwritable_ones_are_not";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let e = entry("bad", Kind::File);
        let made = w.fill(&e, &mut |out| {
            out.data(b"half")?;
            Err(DataError::Bad("a wrong CRC".into()))
        });
        assert!(made.unwrap());
        assert_eq!(fs::read(w.at("bad")).unwrap(), b"half");
        assert_eq!(meta(&w.at("bad")).mtime(), 1_000_000_000);

        // The reader loses the sink's error; the sink doesn't.
        let made = w.fill(&entry("long", Kind::File), &mut |out| {
            out.data(b"x")?;
            let _ = out.hole(u64::MAX);
            Ok(DataEnd::default())
        });
        assert!(!made.unwrap());
        assert!(!w.at("long").exists());

        let mut short = entry("short", Kind::File);
        short.size = Some(5);
        assert!(w.put(&short));
        let want = [Code::DataDamaged, Code::NotCreated, Code::DataDamaged];
        assert_eq!(w.codes(), want);
    }

    #[test]
    fn a_full_file_system_stops_the_run() {
        let name = "write::tests::a_full_file_system_stops_the_run";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t); // 16 MiB
        let block = vec![1; 1 << 20];
        let r = w.fill(&entry("big", Kind::File), &mut |out| {
            for _ in 0..32 {
                out.data(&block)?;
            }
            Ok(DataEnd::default())
        });
        let Stopped(why) = r.unwrap_err();
        assert!(why.contains("/big") && why.contains("No space"), "{why}");
        assert!(why.contains("tmpfs file system mounted at / in"), "{why}");
    }

    #[test]
    fn what_fat_cannot_keep_is_one_note_for_the_file_system() {
        let name = "write::tests::what_fat_cannot_keep_is_one_note_for_the_file_system";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        // No FAT can be mounted here, so a tmpfs plays it: an owner this
        // namespace doesn't have fails as any does on FAT.
        w.target.mounts[0].fat = true;
        for n in ["a", "b"] {
            let mut e = entry(n, Kind::File);
            e.uid = u32::MAX;
            assert!(w.put(&e));
        }
        assert_eq!(w.codes(), []);
        assert_eq!(w.notes(), [Code::FileSystemLimit]);
        // Two seconds are its resolution; three are a wrong time.
        let got = meta(&w.at("a"));
        let mut off = |sec| {
            let want = Time { sec, nsec: 0 };
            let mut r = Report::default();
            times_kept(&mut w.target, &rel("a"), want, &got, &mut r);
            r.exit()
        };
        assert_eq!([off(1_000_000_002), off(1_000_000_003)], [0, 4]);
    }

    /// What a sink makes of PIECES (`Err`: a hole), and the 4 KiB blocks it
    /// takes on the disk, which are as many as `room` counts without a disk.
    fn sunk(holes: Holes, pieces: &[Result<&[u8], u64>]) -> (Vec<u8>, u64, bool, bool) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let t = Tmp::new(&format!("sink{}", N.fetch_add(1, Ordering::Relaxed)));
        let f = File::create(t.0.join("f")).unwrap();
        let mut s = FileSink::new(&f, holes);
        for p in pieces {
            match p {
                Ok(b) => s.data(b).unwrap(),
                Err(n) => s.hole(*n).unwrap(),
            }
        }
        s.finish().unwrap();
        let (sparse, swap, pos) = (s.sparse, s.swap, s.pos);
        let m = f.metadata().unwrap();
        assert_eq!(m.len(), pos);
        let data = fs::read(t.0.join("f")).unwrap();
        let counted = crate::room::tests::blocks(4096, holes, pieces);
        assert_eq!(m.blocks() / 8, counted);
        (data, m.blocks() / 8, sparse, swap)
    }

    /// Zeros but for a 1 at each of ONES.
    fn mostly_zeros(len: usize, ones: &[usize]) -> Vec<u8> {
        let mut v = vec![0; len];
        for &i in ones {
            v[i] = 1;
        }
        v
    }

    #[test]
    fn zeros_are_holes_only_in_a_file_that_had_some() {
        let data = mostly_zeros(400_001, &[0, 200_000, 400_000]);
        for size in [1, 4095, 4096, 65_536, 65_537, 400_001] {
            let pieces: Vec<_> = data.chunks(size).map(Ok).collect();
            let (got, blocks, sparse, _) = sunk(Holes::Had, &pieces);
            assert!(got == data, "pieces of {size}");
            assert_eq!((blocks, sparse), (3, true), "pieces of {size}");
            for full in [Holes::Unknown, Holes::AsGiven] {
                let (got, blocks, sparse, _) = sunk(full, &pieces);
                assert!(got == data, "pieces of {size}");
                assert_eq!((blocks, sparse), (98, false), "pieces of {size}");
            }
        }
    }

    #[test]
    fn a_set_file_past_mondos_limit_gets_its_holes_back() {
        let big = usize::try_from(MONDO_BIG).unwrap();
        let data = mostly_zeros(big + 1, &[5 << 20]);
        let (got, blocks, sparse, _) = sunk(Holes::Unknown, &[Ok(&data)]);
        assert!(got == data);
        assert!(sparse && blocks <= 2, "{blocks}");
        let (got, blocks, sparse, _) = sunk(Holes::Unknown, &[Ok(&data[..big])]);
        assert!(got == data[..big]);
        assert_eq!((blocks, sparse), (big as u64 / 4096, false));
    }

    #[test]
    fn the_archives_own_map_is_followed_to_the_block() {
        let ones = vec![1; 8192];
        for lead in [0, 4096, 1 << 20] {
            let pieces = [Err(lead), Ok(&ones[..]), Err(1 << 20)];
            let (got, blocks, _, _) = sunk(Holes::AsGiven, &pieces);
            let start = usize::try_from(lead).unwrap();
            assert_eq!(got.len(), start + 8192 + (1 << 20));
            assert!(got[start..start + 8192] == ones[..]);
            assert!(
                got[..start]
                    .iter()
                    .chain(&got[start + 8192..])
                    .all(|&b| b == 0)
            );
            assert_eq!(blocks, 2, "{lead}");
        }
        let (got, blocks, ..) = sunk(Holes::AsGiven, &[Err(100_000)]);
        assert_eq!((got.len(), blocks), (100_000, 0));
    }

    /// What a sink writes and gives back, in its order: a file system that answers each
    /// punch with SAYS.
    struct Told {
        all: RefCell<Calls>,
        says: Option<i32>,
    }

    impl Out for Told {
        fn write_all_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
            let all = &mut *self.all.borrow_mut();
            all.push(("write", at, buf.len() as u64));
            Ok(())
        }
        fn set_len(&self, len: u64) -> io::Result<()> {
            self.all.borrow_mut().push(("length", len, 0));
            Ok(())
        }
        fn block(&self) -> u64 {
            4096
        }
        fn punch(&self, at: u64, len: u64) -> io::Result<()> {
            self.all.borrow_mut().push(("punch", at, len));
            self.says
                .map_or(Ok(()), |e| Err(io::Error::from_raw_os_error(e)))
        }
    }

    type Calls = Vec<(&'static str, u64, u64)>;

    fn told(
        holes: Holes,
        says: Option<i32>,
        pieces: &[Result<&[u8], u64>],
    ) -> (Calls, Result<(), SinkError>) {
        let all = RefCell::default();
        let out = Told { all, says };
        let mut s = FileSink::new(&out, holes);
        let mut end = Ok(());
        for p in pieces {
            end = end.and_then(|()| match p {
                Ok(b) => s.data(b),
                Err(n) => s.hole(*n),
            });
        }
        let end = end.and_then(|()| s.finish());
        (out.all.into_inner(), end)
    }

    /// XFS gives a growing file more room than was asked for.
    #[test]
    fn what_was_passed_over_is_given_back_at_the_end() {
        let one = vec![1; 65_536];
        let zeros = vec![0; 65_536];
        let (all, end) = told(
            Holes::Had,
            None,
            &[Ok(&one), Ok(&zeros), Ok(&zeros), Ok(&one), Ok(&zeros)],
        );
        end.unwrap();
        let want = [
            ("write", 0, 65_536),
            ("write", 196_608, 65_536),
            ("length", 327_680, 0),
            ("punch", 65_536, 131_072),
            ("punch", 262_144, 65_536),
        ];
        assert_eq!(all, want);
        // By the archive's own map too.
        let (all, end) = told(Holes::AsGiven, None, &[Ok(&one), Err(8192), Ok(&zeros)]);
        end.unwrap();
        assert_eq!(all.last(), Some(&("punch", 65_536, 8192)));
        // Nothing where nothing is a hole.
        for (holes, pieces) in [
            (Holes::AsGiven, [Ok(&one[..]), Ok(&zeros[..])]),
            (Holes::Unknown, [Ok(&one[..]), Ok(&zeros[..])]),
        ] {
            let (all, end) = told(holes, None, &pieces);
            end.unwrap();
            assert!(all.iter().all(|a| a.0 == "write"), "{all:?}");
        }
    }

    /// The punches of a file with PIECES, by the archive's own map.
    fn given(pieces: &[Result<&[u8], u64>]) -> Vec<(u64, u64)> {
        let (all, end) = told(Holes::AsGiven, None, pieces);
        end.unwrap();
        let all = all.into_iter().filter(|a| a.0 == "punch");
        all.map(|a| (a.1, a.2)).collect()
    }

    /// `Told` has blocks of 4 KiB.
    #[test]
    fn only_whole_blocks_are_given_back() {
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
        ] {
            let got = given(&pieces);
            assert_eq!(got, want, "{pieces:?}");
        }
        // As far as a file can go.
        let most = i64::MAX.unsigned_abs();
        assert_eq!(given(&[Err(most)]), [(0, most)]);
    }

    /// More zeros at the start than can be remembered one by one, then the end.
    #[test]
    fn the_last_hole_stays_the_last() {
        let mut two = vec![0; 8192];
        two[0] = 1;
        let half = usize::try_from(MONDO_BIG).unwrap() / two.len();
        let mut pieces = vec![Ok(&two[..]); half + 1];
        let tail = [vec![1; 4096], vec![0; 8192]].concat();
        pieces.push(Ok(&tail));
        let (all, end) = told(Holes::Unknown, None, &pieces);
        end.unwrap();
        let length = all.iter().position(|a| a.0 == "length").unwrap();
        assert!(all[length..].iter().skip(1).all(|a| a.0 == "punch"));
        let size = all[length].1;
        assert_eq!(all.last(), Some(&("punch", size - 8192, 8192)));
        assert_eq!(all.iter().filter(|a| a.0 == "punch").count(), half + 2);
    }

    /// A set's file is known to have had holes only once it is past Mondo's limit.
    #[test]
    fn the_first_zeros_of_a_long_file_are_given_back_too() {
        let zeros = vec![0; 32 << 20];
        let one = [1; 4096];
        let pieces = [Ok(&one[..]), Ok(&zeros[..]), Ok(&one[..]), Ok(&zeros[..])];
        let (all, end) = told(Holes::Unknown, None, &pieces);
        end.unwrap();
        let n = 32 << 20;
        let given = all.iter().filter(|a| a.0 == "punch");
        let mut given: Vec<_> = given.map(|a| (a.1, a.2)).collect();
        given.sort_unstable();
        assert_eq!(given.iter().map(|g| g.1).sum::<u64>(), 2 * n);
        assert_eq!((given[0], given[1].0), ((4096, n), n + 8192));
    }

    /// Not one more than fit in `PUNCHES`, and each once and never where data are.
    #[test]
    fn many_holes_are_given_back_as_they_come() {
        let mut two = vec![0; 8192];
        two[0] = 1;
        let n = PUNCHES * 2 + 5;
        let pieces = vec![Ok(&two[..]); n];
        let (all, end) = told(Holes::Had, None, &pieces);
        end.unwrap();
        let given: Vec<_> = all.iter().filter(|a| a.0 == "punch").collect();
        assert_eq!(given.len(), n);
        for (i, g) in given.iter().enumerate() {
            assert_eq!((g.1, g.2), (i as u64 * 8192 + 4096, 4096));
        }
        // Something was written behind each that is given back before the end.
        let end = all.iter().position(|a| a.0 == "length").unwrap();
        let mut written = 0;
        for a in &all[..end] {
            match a.0 {
                "write" => written = a.1 + a.2,
                _ => assert!(a.1 + a.2 <= written, "{a:?}"),
            }
        }
        assert!(all[..end].iter().any(|a| a.0 == "punch"));
    }

    /// Skipped, with a word, where the directory for temporary files is on a file system
    /// without holes.
    #[test]
    fn a_range_of_a_file_becomes_a_hole() {
        let path = std::env::temp_dir().join(format!("bko-mondo-punch-{}", std::process::id()));
        let mut f = File::options();
        let f = f.read(true).write(true).create_new(true).open(&path);
        fs::remove_file(&path).unwrap();
        let f = f.unwrap();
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
        let zero = |i: usize| ((1 << 18)..(1 << 18) + (1 << 19)).contains(&i);
        assert!((0..got.len()).all(|i| got[i] == if zero(i) { 0 } else { 7 }));
    }

    #[test]
    fn without_holes_the_file_is_as_good() {
        let one = vec![1; 65_536];
        let zeros = vec![0; 65_536];
        let pieces = [Ok(&one[..]), Ok(&zeros[..]), Ok(&one[..]), Ok(&zeros[..])];
        for says in [sys::EOPNOTSUPP, sys::ENOSYS, sys::ENOSPC] {
            let (all, end) = told(Holes::Had, Some(says), &pieces);
            assert!(end.is_ok(), "{says}");
            // It is asked once.
            assert_eq!(all.iter().filter(|a| a.0 == "punch").count(), 1);
        }
        let (_, end) = told(Holes::Had, Some(sys::EIO), &pieces);
        assert!(matches!(end, Err(SinkError::Stop(_))), "{end:?}");
    }

    /// The files of `on_a_real_file_system`: a name, what is known of its holes, and its
    /// pieces of 4 KiB, `0` for zeros and `1` for data, each so many times.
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
        let all: Vec<u8> = (1..=255).cycle().take(5 << 20).collect();
        for (name, runs) in STARS {
            let turns = runs.iter().enumerate();
            let pieces: Vec<_> = turns
                .map(|(i, &n)| {
                    if i % 2 == 0 {
                        Ok(&all[..n])
                    } else {
                        Err(n as u64)
                    }
                })
                .collect();
            let f = File::create_new(dir.join(name)).unwrap();
            let mut s = FileSink::new(&f, Holes::AsGiven);
            let mut want = Vec::new();
            for p in &pieces {
                match p {
                    Ok(b) => {
                        s.data(b).unwrap();
                        want.extend_from_slice(b);
                    }
                    Err(n) => {
                        s.hole(*n).unwrap();
                        want.resize(want.len() + usize::try_from(*n).unwrap(), 0);
                    }
                }
            }
            s.finish().unwrap();
            f.sync_all().unwrap();
            drop(f);
            let f = File::open(dir.join(name)).unwrap();
            assert!(fs::read(dir.join(name)).unwrap() == want, "{name}");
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
        let dir = std::env::var_os("BKO_MONDO_HOLES_DIR").expect("BKO_MONDO_HOLES_DIR");
        let dir = Path::new(&dir);
        let mut files = Vec::new();
        for (name, holes, runs) in REAL {
            let f = File::create_new(dir.join(name)).unwrap();
            let mut s = FileSink::new(&f, holes);
            let mut sum = Md5::new();
            let mut full = 0;
            let mut at = 0_usize;
            let mut block = vec![0; 4096];
            for &(what, n) in runs {
                for i in 0..n {
                    // 9: every other one is zeros.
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
            drop(f);
            files.push((name, at as u64, full, sum.finish()));
        }
        for (name, blocks, full, want) in files {
            let f = File::open(dir.join(name)).unwrap();
            let m = f.metadata().unwrap();
            let mut sum = Md5::new();
            let data = fs::read(dir.join(name)).unwrap();
            sum.update(&data);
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

    #[test]
    fn a_swap_file_never_gets_a_hole() {
        for page in [4096, 65_536] {
            let mut data = vec![0; 1 << 20];
            data[page - 10..page].copy_from_slice(b"SWAPSPACE2");
            let (head, tail) = data.split_at(page);
            for holes in [Holes::Had, Holes::Unknown, Holes::AsGiven] {
                let rest = tail.len() as u64;
                for pieces in [[Ok(head), Ok(tail)], [Ok(head), Err(rest)]] {
                    let (got, blocks, sparse, swap) = sunk(holes, &pieces);
                    assert!(got == data);
                    assert_eq!((blocks, sparse, swap), (256, false, true));
                }
            }
        }
        assert!(!has_swap_signature(b"SWAPSPACE2"));
    }
}
