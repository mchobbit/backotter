//! `bko-mondo check`: everything `unpack` would read, read and compared
//! with itself, and nothing written.

use crate::codec::Tools;
use crate::entry::{Entry, Kind, RelPath, no_slash};
use crate::layout::{gather, twice};
use crate::links::Links;
use crate::lists::{AclBlock, AclList, ListError, XattrBlock, XattrList, unread};
use crate::media::{Format, Media, Place, SetFile};
use crate::progress::Progress;
use crate::report::{Code, Counts, Item, Report};
use crate::room::{Both, Room};
use crate::set::{DataError, NullSink, SetDamage, SetEnd, SetReader, SinkError, Step};
use crate::slices::{self, BigFile, Slice0};
use crate::unpack::Same;
use crate::write::{Holes, root_no_dir};
use std::collections::HashSet;
use std::io;

/// Reads every set, big file and attribute list of MEDIA.  What is damaged
/// is on the report under the codes `unpack` would give it.  ROOM counts what
/// the files would take.
pub fn run(
    media: &Media,
    tools: &Tools,
    progress: &mut Progress,
    mut room: Option<&mut Room>,
) -> Report {
    // autorewritten
    let mut report = Report::default();
    let told = known(media, &mut report);
    // The bytes of the sets and slices already read.
    let mut done = 0u64;
    for s in &media.sets {
        if let Some(room) = &mut room {
            room.next_set();
        }
        let what = format!("file set {}", s.number);
        progress.at(&what, done, true);
        set(
            media,
            s,
            told.of(s.format),
            tools,
            &mut report,
            room.as_deref_mut(),
            &mut |offset| progress.at(&what, done.saturating_add(offset), false),
        );
        done = done.saturating_add(s.size);
    }

    // To the room the big files are one more set.
    if let Some(room) = &mut room {
        room.next_set();
    }
    for b in &media.bigs {
        progress.at(&format!("big file {}", b.number), done, true);
        big(media, b, tools, &mut report, room.as_deref_mut());
        let parts = b.parts.iter().map(|p| p.size);
        done = parts.fold(done, u64::saturating_add);
    }

    progress.at("attribute lists", done, true);
    for s in &media.sets {
        let n = Some(s.number);
        let (xattrs, acls) = (s.xattrs.as_ref(), s.acls.as_ref());
        lists(media, xattrs, acls, n, &mut report, room.as_deref_mut());
    }
    let (xattrs, acls) = (media.big_xattrs.as_ref(), media.big_acls.as_ref());
    lists(media, xattrs, acls, None, &mut report, room);

    no_checksum(media, &mut report);
    report
}

/// Where damage can't be seen, said once for the whole run: neither "no
/// damage found" nor "restored" can mean more than the backup can show.
pub fn no_checksum(media: &Media, report: &mut Report) {
    // autorewritten
    let counts = report.counts;
    let mut parts = Vec::new();
    if counts.unsummed > 0 {
        parts.push(format!(
            "the data of {} files ({} bytes), stored as they are",
            counts.unsummed, counts.unsummed_bytes
        ));
    }
    // tar's headers have a sum; afio's and slice 0 haven't.
    let has_afio = media.sets.iter().any(|s| s.format == Format::Afio);
    if has_afio || media.bigs.iter().any(|b| !b.info.is_image()) {
        parts.push("the names, owners, modes and times".into());
    }
    if parts.is_empty() {
        return;
    }
    let text = format!(
        "the backup has no checksum for {}: damage there can't be seen",
        parts.join(", nor for ")
    );
    report.note(Item::general(Code::NoChecksum, text));
}

/// What Mondo's log says of single files.
#[derive(Debug, Default)]
pub struct Told {
    sockets: Sockets,
}

/// The sockets that star named as ones it can't store, as paths below the root.
/// Without a log, or with one that can't be read, none are known.
pub type Sockets = HashSet<Vec<u8>>;

impl Told {
    /// What `Listing::unseen` wants to know of a set of this FORMAT.  afio
    /// stores sockets, so there one that isn't in the set was gone as well.
    pub fn of(&self, format: Format) -> Option<&Sockets> {
        (format == Format::Star).then_some(&self.sockets)
    }
}

/// What the media themselves say isn't there: all that can be told before
/// the sets are read, so a dry run says it too.
pub fn known(media: &Media, report: &mut Report) -> Told {
    // autorewritten
    for note in &media.notes {
        report.note(note.clone());
    }
    for name in &media.missing_bigs {
        let text = "it was gone or unreadable when Mondo came to it";
        report.incomplete(Item::about(Code::BigFileMissing, no_slash(name), text));
    }
    for image in media.bigs.iter().filter(|b| b.info.is_image()) {
        let text = "a partition image: bko-mondo never writes to a device";
        let path = no_slash(&image.info.name);
        report.incomplete(Item::about(Code::PartitionImage, path, text));
    }
    if has_star(media) {
        let text = "a star set doesn't say how many names a file had: hard links whose names \
                    are in different sets come back as separate files, and can't be listed";
        report.note(Item::general(Code::SplitLink, text));
    }
    known_lists(media, report);
    // `layout` has a note where there is no log.
    let log = gather::log(media).unwrap_or_default();
    for second in twice::of_media(media, &log) {
        let path = no_slash(second.at.as_bytes());
        report.note(Item::about(Code::EspTwice, path, second.text()));
    }
    Told {
        sockets: log.sockets.iter().map(|name| key(name)).collect(),
    }
}

fn has_star(media: &Media) -> bool {
    media.sets.iter().any(|s| s.format == Format::Star)
}

/// Attribute lists that should be there.  Where the backup has some, each set
/// and the big files should have one.
fn known_lists(media: &Media, report: &mut Report) {
    // autorewritten
    let has_xattrs = media.big_xattrs.is_some() || media.sets.iter().any(|s| s.xattrs.is_some());
    let has_acls = media.big_acls.is_some() || media.sets.iter().any(|s| s.acls.is_some());
    if !has_xattrs && !has_acls {
        return no_lists(media, report);
    }
    // The xattr lists have the ACLs too (`system.posix_acl_*`), so an ACL list
    // is missed only where there should be no xattr lists.
    let by_xattrs = has_xattrs || media.records.xattr;
    let (kind, of_bigs) = if by_xattrs {
        ("xattr", &media.big_xattrs)
    } else {
        // -z makes each kind only where the source had the program for it.
        let text = "the backup was made with lists of ACLs only: it has no lists of xattrs, file \
                    capabilities or SELinux labels";
        report.note(Item::general(Code::Records, text));
        ("ACL", &media.big_acls)
    };
    let missing = |whose: &str| {
        let text = format!("{whose} {kind} list is missing, and the backup was made with them");
        Item::general(Code::ListDamaged, text)
    };
    for s in &media.sets {
        let of_set = if by_xattrs { &s.xattrs } else { &s.acls };
        if of_set.is_none() {
            report.incomplete(missing("the set's").in_set(s.number));
        }
    }
    if of_bigs.is_none() && media.bigs.iter().any(|b| !b.info.is_image()) {
        report.incomplete(missing("the big files'"));
    }
}

/// The media have no attribute list at all: a loss only if the backup was made
/// with some.
fn no_lists(media: &Media, report: &mut Report) {
    // autorewritten
    if media.records.xattr || media.records.acl {
        let text = "the backup was made with attribute lists, and none is on the media: \
                    xattrs, ACLs, capabilities and SELinux labels are missing";
        report.incomplete(Item::general(Code::ListDamaged, text));
        return;
    }
    let mut text = "the backup was made without Mondo's -z: it has no lists of xattrs, \
                    ACLs, file capabilities or SELinux labels"
        .to_owned();
    if has_star(media) {
        // Mondo's archive_this_fileset takes -acl out of star's arguments.
        text.push_str(
            ".  star's sets have their own, but no ACLs where Mondo ran star a second \
             time, as it does when a file was gone or has a name in another set",
        );
    }
    report.note(Item::general(Code::Records, text));
}

/// Reads the set S and compares it with its file list.  STAR: see `Told::of`.
/// AT is told how far into the set file it is.
fn set(
    media: &Media,
    s: &SetFile,
    star: Option<&Sockets>,
    tools: &Tools,
    report: &mut Report,
    room: Option<&mut Room>,
    at: &mut dyn FnMut(u64),
) {
    // autorewritten
    let n = s.number;
    // A set without a list is among the media's notes.
    let names = media.names(s).unwrap_or_else(|e| {
        let text = format!("the set's file list can't be used: {e}");
        report.incomplete(Item::general(Code::ListDamaged, text).in_set(n));
        None
    });
    let mut listing = names.map(Listing::new);
    let room = room.map(|room| (room, Holes::of(s.format)));
    let end = media
        .reader(s, tools)
        .and_then(|mut reader| members(&mut *reader, n, listing.as_mut(), report, room, at));
    let damaged = end.is_err();
    match end {
        Ok(SetEnd { split_links, notes }) => {
            report.counts.sets += 1;
            for link in split_links {
                let first = link.names.first().map(RelPath::bytes).unwrap_or_default();
                let (here, all) = (link.names.len(), link.nlink);
                let text = format!("{here} of its {all} names are in this set");
                report.note(Item::about(Code::SplitLink, first, text).in_set(n));
            }
            for text in notes {
                report.note(Item::general(Code::Records, text).in_set(n));
            }
        }
        Err(SetDamage { offset, text }) => {
            let text = format!("at byte {offset}: {text}; what follows is lost");
            report.incomplete(Item::general(Code::SetDamaged, text).in_set(n));
        }
    }
    for (is_loss, item) in listing.iter().flat_map(|l| l.unseen(damaged, star)) {
        let item = item.in_set(n);
        if is_loss {
            report.incomplete(item);
        } else {
            report.note(item);
        }
    }
}

/// Reads every member of set N and marks its name in LISTING.
pub(crate) fn members(
    reader: &mut dyn SetReader,
    n: u32,
    mut listing: Option<&mut Listing>,
    report: &mut Report,
    room: Option<(&mut Room, Holes)>,
    at: &mut dyn FnMut(u64),
) -> Result<SetEnd, SetDamage> {
    // autorewritten
    let mut this_set = Members {
        n,
        report,
        room,
        links: Links::default(),
        damaged: HashSet::new(),
    };
    loop {
        at(reader.offset());
        match reader.step()? {
            Step::End(end) => return Ok(end),
            Step::Skipped { name, code, text } => {
                if let Some(listing) = &mut listing {
                    listing.see(&name);
                }
                this_set.incomplete(Item::about(code, no_slash(&name), text));
            }
            Step::Entry(e) => {
                if let Some(listing) = &mut listing {
                    listing.see(e.path.bytes());
                }
                this_set.entry(reader, &e);
            }
        }
    }
}

/// What the members of one set are held against, and where they are counted.
struct Members<'a> {
    /// The set's number.
    n: u32,
    report: &'a mut Report,
    room: Option<(&'a mut Room, Holes)>,
    /// Which files still have a name when a link to one comes.
    links: Links,
    /// The files whose data are damaged, by `Entry::file`: so is each link to them.
    damaged: HashSet<u64>,
}

impl Members<'_> {
    fn incomplete(&mut self, item: Item) {
        self.report.incomplete(item.in_set(self.n));
    }

    fn note(&mut self, item: Item) {
        self.report.note(item.in_set(self.n));
    }

    /// Takes in the member E.  What `unpack` couldn't make isn't counted.
    fn entry(&mut self, reader: &mut dyn SetReader, e: &Entry) {
        // autorewritten
        if e.path.is_root() && e.kind != Kind::Dir {
            return self.incomplete(root_no_dir());
        }
        if let Some(why) = lost(e, &mut self.links) {
            return self.incomplete(Item::about(Code::LinkTarget, e.path.bytes(), why));
        }
        count(e, &mut self.report.counts);
        match &e.kind {
            Kind::File => self.file(reader, e),
            Kind::HardLink { to } if e.file.is_some_and(|f| self.damaged.contains(&f)) => {
                self.incomplete(Item::same_file(Code::DataDamaged, &e.path, to));
            }
            _ => {}
        }
        if let Some((room, _)) = &mut self.room {
            if e.kind != Kind::File {
                room.other(e);
            }
            if !e.xattrs.is_empty() {
                // Where a list has them too they count twice: it is the most.
                room.attributes(&e.path, &e.xattrs);
            }
        }
    }

    /// Reads the data of the file E.
    fn file(&mut self, reader: &mut dyn SetReader, e: &Entry) {
        // autorewritten
        let mut read = NullSink::default();
        let end = match &mut self.room {
            None => reader.data(&mut read),
            Some((room, holes)) => room.file(&e.path, e.file, *holes, &mut |out| {
                reader.data(&mut Both(&mut read, out))
            }),
        };
        // Of a damaged file, what could be read counts.
        let unsummed = end.as_ref().is_ok_and(|end| end.unsummed);
        self.report.counts.data(read.bytes, unsummed);
        match end {
            Ok(end) if end.zero_tail => {
                let text =
                    "it changed while Mondo read it; this is how it was at the second reading";
                self.note(Item::about(Code::ChangedInBackup, e.path.bytes(), text));
            }
            Ok(_) => {}
            Err(error) => {
                self.incomplete(Item::about(Code::DataDamaged, e.path.bytes(), why(error)));
                // Past the report's limit its links aren't listed either, so
                // it needn't be remembered.
                if self.report.incomplete_list().unlisted() == 0 {
                    self.damaged.extend(e.file);
                }
            }
        }
    }
}

/// The most memory for one set's names in `lost`.
const NAMES_MAX: usize = 128 << 20;

/// Why E is a link that can't be made, if it is one: every earlier name of
/// its file went to another member of the set, and the file's data with them.
/// Past the names there is room for, nothing is said: it's no damage.
fn lost(e: &Entry, links: &mut Links) -> Option<String> {
    // autorewritten
    let room = NAMES_MAX.saturating_sub(links.cost());
    match &e.kind {
        Kind::Dir => links.forget(&e.path),
        // The same name once more.
        Kind::HardLink { .. } if links.is_name(&e.path, e.file) => {}
        Kind::HardLink { to } => {
            if let Some(name) = links.name(e.file, 0).cloned() {
                // It can only fail to keep an ACL, and none waits here.
                let _ = links.linked(&e.path, &name, room);
            } else if e.has_data || links.lacks_some() {
                links.made(&e.path, e.file, room);
            } else {
                return Some(format!(
                    "a hard link to {}, and what the set has there by then is another file",
                    to.show()
                ));
            }
        }
        _ => links.made(&e.path, e.file, room),
    }
    None
}

fn count(e: &Entry, counts: &mut Counts) {
    // autorewritten
    let of_its_kind = match e.kind {
        Kind::File => &mut counts.files,
        Kind::HardLink { .. } => &mut counts.hard_links,
        Kind::Dir => &mut counts.dirs,
        Kind::Symlink { .. } => &mut counts.symlinks,
        Kind::Char { .. } | Kind::Block { .. } => &mut counts.devices,
        Kind::Fifo | Kind::Socket => &mut counts.specials,
    };
    *of_its_kind += 1;
    counts.xattrs += e.xattrs.len() as u64;
    counts.acls += u64::from(!e.acl_access.is_empty()) + u64::from(!e.acl_default.is_empty());
}

fn why(e: DataError) -> String {
    match e {
        DataError::Bad(t) | DataError::Sink(SinkError::File(t) | SinkError::Stop(t)) => t,
    }
}

/// Of a big file, in both commands.
pub const NO_MD5: &str = "the backup has no MD5 for it, so only its length was compared";

/// Of a big file that is neither a file nor a directory, in both commands.
pub(crate) fn no_data(info: &Slice0) -> Item {
    let kind = info.mode & 0o170_000;
    let text = format!("a big file of a kind that has no data (mode {kind:o})");
    Item::about(Code::Unsupported, no_slash(&info.name), text)
}

/// Reads the big file B and compares it with its slice 0.
fn big(media: &Media, b: &BigFile, tools: &Tools, report: &mut Report, room: Option<&mut Room>) {
    // autorewritten
    let info = &b.info;
    let path = no_slash(&info.name);
    let clean = RelPath::clean(&info.name);
    let is_image = info.is_image();
    let is_dir = info.mode >> 12 == 0o04;
    let is_file = info.mode >> 12 == 0o10;
    // `known` has said of an image that it is never written.
    if !is_image {
        match &clean {
            // Its slices are read all the same: they can be damaged too.
            Err(e) => report.incomplete(Item::about(Code::BadName, path, e)),
            Ok(p) if is_file && p.is_root() => return report.incomplete(root_no_dir()),
            Ok(_) if is_file || is_dir => {}
            Ok(_) => return report.incomplete(no_data(info)),
        }
    }
    // Only what would be written takes room.
    let mut room = room.zip(clean.ok()).filter(|_| !is_image);
    if is_dir {
        report.counts.dirs += 1;
        if let Some((room, path)) = room {
            room.directory(&path);
        }
        return;
    }
    report.counts.big_files += 1;
    let mut read = NullSink::default();
    let end = match &mut room {
        None => slices::copy(media, b, tools, &mut read),
        Some((room, path)) => room.big(path, Same::of(info), Holes::of_big(b), &mut |out| {
            slices::copy(media, b, tools, &mut Both(&mut read, out))
        }),
    };
    report.counts.bytes = report.counts.bytes.saturating_add(read.bytes);
    let fault = match end {
        // An image's length and sum are whatever its device had.
        Ok(_) if is_image => None,
        Ok(end) => {
            if info.md5.is_none() {
                report.note(Item::about(Code::Records, path, NO_MD5));
            }
            info.differs(&end).map(|text| (Code::Mismatch, text))
        }
        Err(e) => Some((Code::DataDamaged, why(e))),
    };
    if let Some((code, text)) = fault {
        report.incomplete(Item::about(code, path, text));
        if let Some((room, path)) = room {
            room.spoilt(&path);
        }
    }
}

/// Reads the attribute lists of set N, or with `None` those of the big files.
fn lists(
    media: &Media,
    xattrs: Option<&Place>,
    acls: Option<&Place>,
    n: Option<u32>,
    report: &mut Report,
    mut room: Option<&mut Room>,
) {
    // autorewritten
    if let Some(place) = xattrs {
        let list = media.list(place).map(XattrList::new);
        let each = |block: &XattrBlock, counts: &mut Counts| {
            let is_acl = |name: &[u8]| name.starts_with(b"system.posix_acl_");
            let acls = block.attrs.iter().filter(|(name, _)| is_acl(name)).count();
            counts.acls += acls as u64;
            counts.xattrs += (block.attrs.len() - acls) as u64;
            if let (Some(room), Ok(path)) = (&mut room, RelPath::clean(&block.path)) {
                room.attributes(&path, &block.attrs);
            }
        };
        each_block(list, "xattr", XattrList::block, n, report, each);
    }
    if let Some(place) = acls {
        let list = media.list(place).map(AclList::new);
        let each = |block: &AclBlock, counts: &mut Counts| {
            // The mode alone gives three entries.
            let has_acl = block.access.len() > 3 || !block.default.is_empty();
            // The xattr list, where there is one, has counted it.
            counts.acls += u64::from(has_acl && xattrs.is_none());
        };
        each_block(list, "ACL", AclList::block, n, report, each);
    }
}

/// Hands each block that NEXT finds in LIST to EACH, with the counts to add it
/// to.  A block that can't be used costs only itself.  KIND is `xattr` or `ACL`,
/// N the list's set.
fn each_block<L, B>(
    list: io::Result<L>,
    kind: &str,
    next: fn(&mut L) -> Result<Option<B>, ListError>,
    n: Option<u32>,
    report: &mut Report,
    mut each: impl FnMut(&B, &mut Counts),
) {
    // autorewritten
    let mut list = match list {
        Ok(list) => list,
        Err(e) => {
            let item = unread(kind, &e);
            return report.incomplete(Item { set: n, ..item });
        }
    };
    loop {
        match next(&mut list) {
            Ok(None) => return,
            Ok(Some(block)) => each(&block, &mut report.counts),
            Err(e) => {
                let ends = matches!(e, ListError::End(_));
                let item = e.item(kind);
                report.incomplete(Item { set: n, ..item });
                if ends {
                    return;
                }
            }
        }
    }
}

/// A set's file list, compared with what the set turns out to hold.
pub struct Listing {
    /// Sorted, each once.
    lines: Vec<Line>,
    /// Some line is a whole path, as all are that Mondo lists itself.  Then a
    /// loose one is no path, though the set may have a file it could mean.
    whole: bool,
}

/// In the order of its fields: a whole path comes before the loose line that
/// looks like it.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Line {
    /// As a path below the root, or the line itself where it can't be one.
    key: Vec<u8>,
    /// Without a slash at its start: a piece of a name with a newline in it, or
    /// from a list of the user's own (`-J`) with such paths alone.
    loose: bool,
    /// The set has it.
    seen: bool,
}

impl Listing {
    pub fn new(names: Vec<Vec<u8>>) -> Self {
        // autorewritten
        let line = |name: Vec<u8>| Line {
            key: key(&name),
            loose: !name.starts_with(b"/"),
            seen: false,
        };
        let mut lines: Vec<_> = names.into_iter().map(line).collect();
        lines.sort_unstable();
        lines.dedup();
        let whole = lines.iter().any(|l| !l.loose);
        Self { lines, whole }
    }

    /// The set has NAME.
    pub fn see(&mut self, name: &[u8]) {
        // autorewritten
        let key = key(name);
        let first = self.lines.partition_point(|l| l.key < key);
        let Some(line) = self.lines.get_mut(first).filter(|l| l.key == key) else {
            return;
        };
        // Among whole paths a loose line is no path, and an empty line never is one.
        let may_be_path = !self.whole && !key.is_empty();
        if !line.loose || may_be_path {
            line.seen = true;
        }
    }

    /// What the set hasn't, for the report; true: it is a loss.  DAMAGED:
    /// the set couldn't be read to its end.  STAR: it is one of star's, with the
    /// sockets that star named (`Told::of`).
    pub fn unseen<'a>(
        &'a self,
        damaged: bool,
        star: Option<&'a Sockets>,
    ) -> impl Iterator<Item = (bool, Item)> + 'a {
        let unseen = self.lines.iter().filter(|l| !l.seen);
        unseen.map(move |l| l.missing(damaged, star))
    }
}

impl Line {
    /// Why the set hasn't it, as `Listing::unseen` gives it.  The surest reason
    /// comes first.
    fn missing(&self, damaged: bool, star: Option<&Sockets>) -> (bool, Item) {
        // autorewritten
        // An empty line is never a name, not even the root's, which has no key either.
        if self.loose && self.key.is_empty() {
            let text = "the file list has an empty line, which comes from a name with a newline \
                        in it: Mondo can't back such a file up, and which one it was isn't known";
            return (true, Item::general(Code::NewlineName, text));
        }
        let in_dev = self.key.starts_with(b"dev/");
        let is_socket = !self.loose && star.is_some_and(|sockets| sockets.contains(&self.key));
        let (is_loss, code, text) = if is_socket {
            // Known whether the set is damaged or not.
            let text = "it is a socket, which star can't store.  The program that uses it \
                        normally makes a new one when it starts";
            (!in_dev, Code::NotInSet, text)
        } else if damaged {
            let text = "it is listed, and wasn't found before the damage";
            (true, Code::AfterDamage, text)
        } else if self.loose {
            let text = "part of a name with a newline in it, which Mondo can't back up";
            (true, Code::NewlineName, text)
        } else {
            // Nothing in the backup has the file's type, so with star it may
            // have been a socket.
            let (code, text) = match (in_dev, star.is_some()) {
                (true, false) => (
                    Code::DeviceGone,
                    "a device that was gone when Mondo came to it",
                ),
                (true, true) => (
                    Code::DeviceGone,
                    "a device that was gone when Mondo came to it, or a socket, which star can't \
                     store",
                ),
                (false, false) => (
                    Code::NotInSet,
                    "it is listed, and isn't in the set: gone or unreadable at the time",
                ),
                (false, true) => (
                    Code::NotInSet,
                    "it is listed, and isn't in the set: it was gone or unreadable when Mondo \
                     came to it, or it is a socket, which star can't store",
                ),
            };
            (!in_dev, code, text)
        };
        (is_loss, Item::about(code, &self.key, text))
    }
}

/// NAME as a path below the root, or as it is where it can't be one.
fn key(name: &[u8]) -> Vec<u8> {
    match RelPath::clean(name) {
        Ok(path) => path.bytes().to_vec(),
        Err(_) => name.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::afio::tests as afio;
    use crate::codec::Codec;
    use crate::entry::{AclEntry, AclTag, Time};
    use crate::gzip::tests::pack;
    use crate::layout::Small;
    use crate::links::Acls;
    use crate::md5::Md5;
    use crate::media::Medium;
    use crate::render::tests::no_media;
    use crate::report::{Counts, LIST_MAX, List};
    use crate::room::{Need, Volume};
    use crate::set::{DataEnd, DataSink};
    use crate::slices::Part;
    use crate::star::tests as tar;
    use crate::target::testing::{Tmp, rel};
    use crate::unpack::tests::big_file;
    use std::collections::VecDeque;
    use std::fs::{self, File};
    use std::io::Write as _;
    use std::process::Command;
    use std::slice::from_ref;

    // ---- What is said ----

    /// Each item on one line: `SET CODE PATH: TEXT`, without what it doesn't have.
    fn lines(list: &List) -> Vec<String> {
        let line = |i: &Item| {
            let set = i.set.map(|n| format!("{n} ")).unwrap_or_default();
            let path = i.path.as_ref().map(|p| format!(" /{}", p.escape_ascii()));
            let (code, path) = (i.code.name(), path.unwrap_or_default());
            format!("{set}{code}{path}: {}", i.text)
        };
        list.items().iter().map(line).collect()
    }

    fn losses(report: &Report) -> Vec<String> {
        lines(report.incomplete_list())
    }

    fn notes(report: &Report) -> Vec<String> {
        lines(report.note_list())
    }

    // ---- What is read ----

    /// A backup on one medium, gone when dropped.
    struct Backup {
        media: Media,
        dir: Tmp,
    }

    impl Backup {
        /// NAME is the test's own.
        fn new(name: &str) -> Self {
            let dir = Tmp::new(&format!("check-{name}"));
            let mut media = no_media();
            media.discs = vec![Medium {
                number: 1,
                dir: dir.0.clone(),
            }];
            Self { media, dir }
        }

        fn put(&self, name: &str, data: impl AsRef<[u8]>) -> Place {
            fs::write(self.dir.0.join(name), data).unwrap();
            place(name)
        }

        /// Adds the set N with these bytes and this file list.
        fn set(&mut self, n: u32, format: Format, set: &[Vec<u8>], names: &str) -> &mut SetFile {
            let place = self.put(&format!("{n}.set"), set.concat());
            let filelist = self.put(&format!("{n}.names"), names);
            self.media.sets.push(SetFile {
                filelist: Some(filelist),
                place,
                ..a_set(n, format)
            });
            self.media.sets.last_mut().unwrap()
        }

        /// The big file NAME with DATA in one slice, as slice 0 has it.
        fn big(&self, name: &str, data: &[u8]) -> BigFile {
            // autorewritten
            let mut b = big_file(name, 1, data.len() as u64);
            let slice = format!("{}.slice", name.replace('/', "-"));
            b.parts = vec![Part {
                medium: 0,
                rel: self.put(&slice, data).rel,
                codec: None,
                size: data.len() as u64,
            }];
            let mut md5 = Md5::new();
            md5.update(data);
            b.info.md5 = Some(md5.finish());
            b
        }

        fn run(&self, room: Option<&mut Room>) -> Report {
            let mut progress = Progress::new("check", 0);
            run(&self.media, &Tools::default(), &mut progress, room)
        }
    }

    /// A place on a medium that isn't there, and what is said of it.
    const NOWHERE: Place = Place {
        medium: 9,
        rel: String::new(),
    };
    const NO_MEDIUM: &str = "a medium that isn't there";

    fn place(name: &str) -> Place {
        Place {
            medium: 0,
            rel: name.into(),
        }
    }

    /// A set that isn't on the medium and has no list.
    fn a_set(number: u32, format: Format) -> SetFile {
        // autorewritten
        SetFile {
            number,
            format,
            codec: None,
            place: NOWHERE,
            size: 0,
            filelist: None,
            xattrs: None,
            acls: None,
        }
    }

    fn entry(path: &str, kind: Kind, file: Option<u64>) -> Entry {
        // autorewritten
        Entry {
            path: rel(path),
            kind,
            file,
            has_data: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            mtime: Time::default(),
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None,
        }
    }

    fn a_file(path: &str, file: u64) -> Entry {
        entry(path, Kind::File, Some(file))
    }

    fn a_link(path: &str, file: u64) -> Entry {
        entry(path, Kind::HardLink { to: rel("first") }, Some(file))
    }

    type Data = Result<DataEnd, DataError>;

    const WHOLE: DataEnd = DataEnd {
        bytes: 0,
        zero_tail: false,
        unsummed: false,
    };

    fn bad(text: &str) -> Data {
        Err(DataError::Bad(text.into()))
    }

    /// A set of members with the end of each one's data, which are 5 bytes and a hole
    /// of 3.  After them comes END.
    struct Script {
        members: VecDeque<(Step, Data)>,
        end: Result<SetEnd, SetDamage>,
        data: Option<Data>,
        /// 100 for each step.
        offset: u64,
    }

    impl Script {
        fn new(members: impl IntoIterator<Item = (Entry, Data)>) -> Self {
            let step = |(e, data)| (Step::Entry(Box::new(e)), data);
            Self {
                members: members.into_iter().map(step).collect(),
                end: Ok(SetEnd::default()),
                data: None,
                offset: 0,
            }
        }

        fn whole<const N: usize>(members: [Entry; N]) -> Self {
            Self::new(members.map(|e| (e, Ok(WHOLE))))
        }

        /// What `members` says of it as set 7.
        fn told(mut self, report: &mut Report, room: Option<&mut Room>) {
            let room = room.map(|room| (room, Holes::AsGiven));
            members(&mut self, 7, None, report, room, &mut |_| {}).unwrap();
        }
    }

    impl SetReader for Script {
        fn step(&mut self) -> Result<Step, SetDamage> {
            self.offset += 100;
            let Some((step, data)) = self.members.pop_front() else {
                return self.end.clone().map(Step::End);
            };
            self.data = Some(data);
            Ok(step)
        }

        fn data(&mut self, out: &mut dyn DataSink) -> Data {
            out.data(b"12345")?;
            out.hole(3)?;
            self.data.take().expect("data are asked for once")
        }

        fn offset(&self) -> u64 {
            self.offset
        }
    }

    // ---- The room ----

    /// The root on ext2, where each block counts.
    fn a_room() -> Room {
        Room::new(vec![Volume {
            at: vec![Vec::new()],
            ..Volume::new("ext2", 1024)
        }])
    }

    fn need(room: &Room) -> Need {
        room.needs().next().unwrap()
    }

    /// Puts the file E with DATA into ROOM.
    fn fill(room: &mut Room, e: &Entry, data: &[u8]) {
        room.file(&e.path, e.file, Holes::AsGiven, &mut |out| {
            out.data(data).map_err(DataError::from)
        })
        .unwrap();
    }

    // ---- The run ----

    #[test]
    fn a_run_tells_of_the_media_then_the_sets_the_big_files_and_the_lists() {
        // autorewritten
        let mut b = Backup::new("run");
        let members = [afio::plain(b"a", b"one"), afio::trailer(0)];
        let set = b.set(3, Format::Afio, &members, "/a\n/b\n");
        set.xattrs = Some(NOWHERE);
        set.acls = Some(NOWHERE);
        let star = [tar::member(b'0', b"c", b"four"), tar::end()];
        b.set(4, Format::Star, &star, "/c\n/s\n").xattrs = Some(NOWHERE);
        b.media.missing_bigs = vec![b"/lost".to_vec()];
        let mut short = b.big("/short", b"123456");
        short.info.size = 7;
        b.media.bigs = vec![b.big("/big", b"12345"), short];
        b.media.big_xattrs = Some(NOWHERE);
        let acls = pack(b"# file: big\nodd\n");
        b.media.big_acls = Some(b.put("big-acls", acls));
        let log = "star: '/s' unsupported file type 'socket'. Not dumped.\n";
        b.media.log = Some(b.put("log", log));

        let report = b.run(None);
        let gone = format!("can't be read: {NO_MEDIUM}");
        let want = [
            "big_file_missing /lost: it was gone or unreadable when Mondo came to it",
            "3 not_in_set /b: it is listed, and isn't in the set: gone or unreadable at the time",
            "4 not_in_set /s: it is a socket, which star can't store.  The program that uses it \
             normally makes a new one when it starts",
            "mismatch /short: it has 6 bytes, and had 7 when Mondo began with it",
            &format!("3 list_damaged: the xattr list {gone}"),
            &format!("3 list_damaged: the ACL list {gone}"),
            &format!("4 list_damaged: the xattr list {gone}"),
            &format!("list_damaged: the xattr list {gone}"),
            "list_damaged /big: in the ACL list: \"odd\" isn't an ACL entry",
        ];
        assert_eq!(losses(&report), want);
        let no_checksum = "no_checksum: the backup has no checksum for the data of 2 files (7 \
                           bytes), stored as they are, nor for the names, owners, modes and \
                           times: damage there can't be seen";
        assert_eq!(notes(&report).len(), 2);
        assert_eq!(notes(&report)[1], no_checksum);
        let want = Counts {
            sets: 2,
            files: 2,
            big_files: 2,
            bytes: 3 + 4 + 5 + 6,
            unsummed: 2,
            unsummed_bytes: 7,
            ..Counts::default()
        };
        assert_eq!(report.counts, want);
    }

    /// Only a program of its own can see its stderr.
    #[test]
    fn the_progress_goes_by_the_bytes_of_the_sets_and_slices_before() {
        // autorewritten
        const INSIDE: &str = "BKO_MONDO_TEST_PROGRESS";
        if std::env::var_os(INSIDE).is_none() {
            let (_, module) = module_path!().split_once("::").unwrap();
            let test = "the_progress_goes_by_the_bytes_of_the_sets_and_slices_before";
            let copy = Command::new(std::env::current_exe().unwrap())
                .args([&format!("{module}::{test}"), "--exact", "--nocapture"])
                .env(INSIDE, "")
                .output()
                .unwrap();
            let want = [
                "0%, file set 3",
                "10%, file set 5",
                "30%, big file 1",
                "65%, big file 2",
                "100%, attribute lists",
            ];
            let said = String::from_utf8_lossy(&copy.stderr);
            let lines = said.lines();
            let lines = lines.filter_map(|l| l.strip_prefix("bko-mondo check: "));
            assert_eq!(lines.collect::<Vec<_>>(), want, "{said}");
            return;
        }
        // The sizes count, whatever can be read.
        let mut b = Backup::new("progress");
        let members = [afio::plain(b"a", b"one"), afio::trailer(0)];
        for (n, size) in [(3, 10), (5, 20)] {
            b.set(n, Format::Afio, &members, "/a\n").size = size;
        }
        let big = |number, sizes: &[u64]| {
            let part = |&size| Part {
                medium: 0,
                rel: String::new(),
                codec: None,
                size,
            };
            BigFile {
                number,
                parts: sizes.iter().map(part).collect(),
                ..big_file("/big", 1, 1)
            }
        };
        b.media.bigs = vec![big(1, &[30, 5]), big(2, &[7, u64::MAX])];
        let mut progress = Progress::new("check", 100);
        run(&b.media, &Tools::default(), &mut progress, None);
    }

    #[test]
    fn the_room_is_counted_for_each_set_and_the_big_files_apart() {
        // autorewritten
        let mut b = Backup::new("room");
        // The first file of each set has the same number.
        let file = |ino, name: &[u8], data: &[u8]| {
            afio::old([1, ino, 0o100_644, 0, 0, 2, 1, 5], name, data)
        };
        let data = [1; 3000];
        for (n, name) in [(0, "a"), (1, "b")] {
            let set = [file(n + 5, name.as_bytes(), &data), afio::trailer(0)];
            b.set(n, Format::Afio, &set, &format!("/{name}\n"));
        }
        let set = b.set(
            2,
            Format::Afio,
            &[
                file(7, b"sub/c", &data),
                file(7, b"d", b""),
                afio::trailer(0),
            ],
            "/sub/c\n/d\n",
        );
        set.xattrs = Some(place("xattrs"));
        let long = "31".repeat(500);
        b.put(
            "xattrs",
            pack(format!("# file: d\nuser.x=0x{long}\n").as_bytes()),
        );
        b.media.bigs = vec![b.big("/big", &data)];
        b.media.big_xattrs = Some(place("big-xattrs"));
        b.put(
            "big-xattrs",
            pack(format!("# file: big\nuser.x=0x{long}\n").as_bytes()),
        );
        // `/sub` is a file system of its own, so /d is a copy of what is there.
        let volumes = ["", "sub"].map(|at| Volume {
            at: vec![at.into()],
            ..Volume::new("ext2", 1024)
        });
        let mut room = Room::new(volumes.to_vec());
        b.run(Some(&mut room));
        let blocks: Vec<u64> = room.needs().map(|n| n.least / 1024).collect();
        assert_eq!(blocks, [4 * 3, 3]);
        let most: Vec<u64> = room.needs().map(|n| n.most - n.likely).collect();
        // Two blocks of attributes, and four names of up to three letters.
        assert_eq!(most, [2 * 1024 + 2 * (4 * 24 + 6), 2 * (24 + 1)]);
    }

    #[test]
    fn only_what_has_no_checksum_is_said_to_have_none() {
        // autorewritten
        let said = |formats: &[Format], bigs: &[&str], unsummed| {
            let mut media = no_media();
            media.sets = formats.iter().map(|&f| a_set(0, f)).collect();
            media.bigs = bigs.iter().map(|name| big_file(name, 1, 1)).collect();
            let mut report = Report::default();
            report.counts.unsummed = unsummed;
            report.counts.unsummed_bytes = 50;
            no_checksum(&media, &mut report);
            assert_eq!(losses(&report), [""; 0]);
            notes(&report).pop()
        };
        let text = |what: &str| {
            let text = "the backup has no checksum for";
            Some(format!(
                "no_checksum: {text} {what}: damage there can't be seen"
            ))
        };
        let (afio, star) = (Format::Afio, Format::Star);
        let headers = "the names, owners, modes and times";
        let data = "the data of 1 files (50 bytes), stored as they are";
        assert_eq!(said(&[], &[], 0), None);
        assert_eq!(said(&[star], &["/dev/sda1"], 0), None);
        for formats in [[star, afio], [afio, star]] {
            assert_eq!(said(&formats, &[], 0), text(headers));
        }
        for bigs in [["/dev/sda1", "/big"], ["/big", "/dev/sda1"]] {
            assert_eq!(said(&[star], &bigs, 0), text(headers));
        }
        assert_eq!(said(&[star], &[], 1), text(data));
        let both = format!("{data}, nor for {headers}");
        assert_eq!(said(&[afio], &["/big"], 1), text(&both));
    }

    // ---- What is told before the sets are read ----

    const WITHOUT_Z: &str = "records: the backup was made without Mondo's -z: it has no lists of \
                             xattrs, ACLs, file capabilities or SELinux labels";
    const STAR_LINKS: &str = "split_link: a star set doesn't say how many names a file had: hard \
                              links whose names are in different sets come back as separate files, \
                              and can't be listed";

    #[test]
    fn what_the_media_say_is_missing_is_told_before_the_sets_are_read() {
        // autorewritten
        let mut media = no_media();
        media.notes = vec![
            Item::about(Code::Repeated, b"x", "first").in_set(2),
            Item::general(Code::Records, "second"),
        ];
        media.missing_bigs = vec![b"//gone".to_vec(), b"/dev/x".to_vec()];
        media.bigs = ["/dev/sda1", "/big", "/dev/sdb"]
            .map(|name| big_file(name, 1, 1))
            .into();
        media.sets = vec![a_set(0, Format::Afio)];
        let told = |media: &Media| {
            let mut report = Report::default();
            let told = known(media, &mut report);
            assert!(told.sockets.is_empty());
            assert_eq!(report.counts, Counts::default());
            (losses(&report), notes(&report))
        };
        let gone = "it was gone or unreadable when Mondo came to it";
        let image = "a partition image: bko-mondo never writes to a device";
        let lost = [
            format!("big_file_missing /gone: {gone}"),
            format!("big_file_missing /dev/x: {gone}"),
            format!("partition_image /dev/sda1: {image}"),
            format!("partition_image /dev/sdb: {image}"),
        ];
        let own = ["2 repeated /x: first", "records: second"];
        let afio = [own[0], own[1], WITHOUT_Z].map(String::from);
        assert_eq!(told(&media), (lost.to_vec(), afio.to_vec()));

        media.sets.push(a_set(1, Format::Star));
        let star = format!(
            "{WITHOUT_Z}.  star's sets have their own, but no ACLs where Mondo ran star a second \
             time, as it does when a file was gone or has a name in another set"
        );
        let star = [own[0], own[1], STAR_LINKS, &star].map(String::from);
        assert_eq!(told(&media), (lost.to_vec(), star.to_vec()));
        media.sets.swap(0, 1);
        assert_eq!(told(&media), (lost.to_vec(), star.to_vec()));
    }

    /// The media have two sets, an image and BIG.
    #[test]
    fn an_attribute_list_is_missed_where_the_backup_was_made_with_its_kind() {
        // autorewritten
        /// Which of set 0, set 1 and the big files have a list.
        type Have = [bool; 3];
        const NONE: Have = [false; 3];
        const ALL: Have = [true; 3];
        let told = |made: [bool; 2], xattrs: Have, acls: Have, big: &str| {
            let mut media = no_media();
            [media.records.xattr, media.records.acl] = made;
            let list = |has: bool| has.then(|| place("list"));
            let set = |n: u32| SetFile {
                xattrs: list(xattrs[n as usize]),
                acls: list(acls[n as usize]),
                ..a_set(n, Format::Afio)
            };
            media.sets = vec![set(0), set(1)];
            (media.big_xattrs, media.big_acls) = (list(xattrs[2]), list(acls[2]));
            // It is the same whichever comes first.
            let [said, other] = [["/dev/sdb", big], [big, "/dev/sdb"]].map(|bigs| {
                media.bigs = bigs.map(|name| big_file(name, 1, 1)).into();
                let mut report = Report::default();
                known(&media, &mut report);
                let mut lost = losses(&report);
                lost.retain(|l| !l.starts_with("partition_image"));
                (lost, notes(&report))
            });
            assert_eq!(said, other);
            said
        };
        let none = Vec::<String>::new;
        let missing = |kind: &str| {
            let text = format!("{kind} list is missing, and the backup was made with them");
            [
                format!("0 list_damaged: the set's {text}"),
                format!("1 list_damaged: the set's {text}"),
                format!("list_damaged: the big files' {text}"),
            ]
        };
        let [x0, x1, xb] = missing("xattr");
        let [a0, a1, ab] = missing("ACL");
        let acls_only = "records: the backup was made with lists of ACLs only: it has no lists of \
                         xattrs, file capabilities or SELinux labels";
        let acls_only = || vec![acls_only.to_owned()];

        // None at all.
        let all = "list_damaged: the backup was made with attribute lists, and none is on the \
                   media: xattrs, ACLs, capabilities and SELinux labels are missing";
        for made in [[true, true], [true, false], [false, true]] {
            assert_eq!(
                told(made, NONE, NONE, "/big"),
                (vec![all.into()], none()),
                "{made:?}"
            );
        }
        let without = told([false; 2], NONE, NONE, "/big");
        assert_eq!(without, (none(), vec![WITHOUT_Z.into()]));

        // The xattr lists have the ACLs too, whatever the records say.
        for made in [[true, true], [false, false]] {
            assert_eq!(told(made, ALL, NONE, "/big"), (none(), none()));
            let lost = vec![x1.clone(), xb.clone()];
            let first = [true, false, false];
            assert_eq!(told(made, first, NONE, "/big"), (lost, none()));
            let lost = vec![x0.clone(), x1.clone()];
            let last = [false, false, true];
            assert_eq!(told(made, last, ALL, "/big"), (lost, none()));
        }
        let lost = vec![x0, x1, xb];
        assert_eq!(told([true, false], NONE, ALL, "/big"), (lost, none()));

        // Where there were none, the ACL lists count.
        for made in [[false, true], [false, false]] {
            assert_eq!(told(made, NONE, ALL, "/big"), (none(), acls_only()));
            let lost = vec![a1.clone(), ab.clone()];
            let first = [true, false, false];
            assert_eq!(told(made, NONE, first, "/big"), (lost, acls_only()));
            let lost = vec![a0.clone(), a1.clone()];
            let last = [false, false, true];
            assert_eq!(told(made, NONE, last, "/big"), (lost, acls_only()));
        }

        // An image has no attributes.
        let sets = [true, true, false];
        let want = (none(), none());
        assert_eq!(told([true, true], sets, NONE, "/dev/sda1"), want);
        let want = (none(), acls_only());
        assert_eq!(told([false, true], NONE, sets, "/dev/sda1"), want);
    }

    #[test]
    fn the_log_tells_which_paths_were_sockets_and_where_the_esp_was_twice() {
        // autorewritten
        let mut b = Backup::new("log");
        let names = "/boot/efi/EFI\n/efi/EFI\n";
        b.set(0, Format::Afio, &[afio::trailer(0)], names);
        let rows = "/dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";
        b.media
            .record_files
            .insert("tmp/mountlist.txt".into(), Small::Bytes(rows.into()));
        let mount = |at: &str| format!("/dev/vda2 on {at} type vfat (rw)\n");
        let log = format!(
            "star: '/run//x' unsupported file type 'socket'. Not dumped.\n\
             star: 'y' unsupported file type 'socket'. Not dumped.\n\
             INFO: mount result:\n----------\n{}{}----------\n",
            mount("/boot/efi"),
            mount("/efi")
        );
        b.media.log = Some(b.put("log", log));
        let mut report = Report::default();
        let told = known(&b.media, &mut report);
        let sockets: Sockets = [b"run/x".to_vec(), b"y".to_vec()].into();
        assert_eq!(told.of(Format::Star), Some(&sockets));
        // afio stores them.
        assert_eq!(told.of(Format::Afio), None);
        let notes = notes(&report);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(notes[0], WITHOUT_Z);
        let twice = "esp_twice /efi: a second copy of the files of the EFI system partition \
                     (/dev/vda2).";
        assert!(notes[1].starts_with(twice), "{}", notes[1]);
        assert_eq!(losses(&report), [""; 0]);
    }

    // ---- The sets ----

    /// What `set` says of the only set of B, its counts, and where AT was called.
    fn of_set(b: &Backup, star: Option<&Sockets>) -> (Report, Vec<u64>) {
        let mut report = Report::default();
        let mut at = Vec::new();
        let s = &b.media.sets[0];
        let tools = Tools::default();
        set(&b.media, s, star, &tools, &mut report, None, &mut |n| {
            at.push(n);
        });
        (report, at)
    }

    #[test]
    fn a_set_is_told_how_it_ended_and_compared_with_its_list() {
        // autorewritten
        let mut b = Backup::new("set");
        let linked = |ino, name: &[u8]| afio::old([1, ino, 0o100_644, 0, 0, 3, 1, 5], name, b"");
        let members = [
            afio::plain(b"a", b"one"),
            linked(8, b"l1"),
            linked(8, b"l2"),
            afio::trailer(0),
            b"more".to_vec(),
        ];
        let first = members[0].len() as u64;
        let link = members[1].len() as u64;
        b.set(
            6,
            Format::Afio,
            &members,
            "/a\n/l1\n/l2\n/dev/gone\n/gone\n",
        );
        let (report, at) = of_set(&b, None);
        assert_eq!((report.counts.sets, report.counts.files), (1, 2));
        assert_eq!(report.counts.hard_links, 1);
        let gone = "it is listed, and isn't in the set: gone or unreadable at the time";
        assert_eq!(losses(&report), [format!("6 not_in_set /gone: {gone}")]);
        let want = [
            "6 split_link /l1: 2 of its 3 names are in this set",
            "6 records: other data follow the set's trailer; they weren't read",
            "6 device_gone /dev/gone: a device that was gone when Mondo came to it",
        ];
        assert_eq!(notes(&report), want);
        assert_eq!(at, [0, first, first + link, first + 2 * link]);

        // Without a list there is nothing to miss, and that is said elsewhere.
        b.media.sets[0].filelist = None;
        let (report, _) = of_set(&b, None);
        assert_eq!((losses(&report).len(), notes(&report).len()), (0, 2));

        // With one that can't be read the set is read all the same.
        b.media.sets[0].filelist = Some(NOWHERE);
        let (report, _) = of_set(&b, None);
        let want = format!("6 list_damaged: the set's file list can't be used: {NO_MEDIUM}");
        assert_eq!(losses(&report), [want]);
        assert_eq!((report.counts.sets, notes(&report).len()), (1, 2));
    }

    #[test]
    fn a_damaged_set_does_not_count_and_what_it_lacks_is_after_the_damage() {
        // autorewritten
        let mut b = Backup::new("damaged");
        let member = tar::member(b'0', b"a", b"one");
        b.set(6, Format::Star, &[member], "/a\n/b\n/s\n");
        let sockets = [b"s".to_vec()].into();
        let (report, _) = of_set(&b, Some(&sockets));
        let losses_of = losses(&report);
        assert_eq!((report.counts.sets, report.counts.files), (0, 1));
        let damage = &losses_of[0];
        assert!(
            damage.starts_with("6 set_damaged: at byte 1024: "),
            "{damage}"
        );
        assert!(damage.ends_with("; what follows is lost"), "{damage}");
        let want = [
            "6 after_damage /b: it is listed, and wasn't found before the damage",
            "6 not_in_set /s: it is a socket, which star can't store.  The program that uses it \
             normally makes a new one when it starts",
        ];
        assert_eq!(losses_of[1..], want);

        // One that isn't there at all.
        b.media.sets[0].place = NOWHERE;
        let (report, at) = of_set(&b, Some(&sockets));
        let why = format!("can't be opened: {NO_MEDIUM}; what follows is lost");
        assert_eq!(
            losses(&report)[0],
            format!("6 set_damaged: at byte 0: {why}")
        );
        assert_eq!(
            (losses(&report).len(), report.counts.sets, at.len()),
            (4, 0, 0)
        );
    }

    /// Of a file over 64 MiB in an afio set zeros are holes, all but one block.  star would
    /// have said so.
    #[test]
    fn the_room_of_a_sets_files_goes_by_what_its_format_says_of_holes() {
        // autorewritten
        let blocks = |format, start: Vec<u8>, end: Vec<u8>, size: u64| {
            let mut b = Backup::new(&format!("holes-{format:?}"));
            b.set(0, format, &[start], "/a\n");
            let set = b.dir.0.join("0.set");
            let mut set = File::options().append(true).open(set).unwrap();
            let start = set.metadata().unwrap().len();
            set.set_len(start + size).unwrap();
            set.write_all(&end).unwrap();
            let mut room = a_room();
            let report = b.run(Some(&mut room));
            assert_eq!((report.counts.sets, report.counts.bytes), (1, size));
            need(&room).least / 1024
        };
        let size = (64 << 20) + 1024;
        let mut afio = afio::plain(b"a", b"");
        let field = 76 - 11..76;
        afio[field].copy_from_slice(format!("{size:011o}").as_bytes());
        assert_eq!(blocks(Format::Afio, afio, afio::trailer(0), size), 1);
        // tar's header has its size at 124, and its sum over all of it at 148.
        let mut star = tar::member(b'0', b"a", b"");
        star[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        star[148..156].fill(b' ');
        let sum: u32 = star.iter().map(|&b| u32::from(b)).sum();
        star[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        assert_eq!(blocks(Format::Star, star, tar::end(), size), size / 1024);
    }

    #[test]
    fn each_member_is_counted_by_its_kind_and_only_a_files_data_are_read() {
        // autorewritten
        let node = |kind| entry("x", kind, None);
        let (major, minor) = (1, 2);
        let mut with_attrs = node(Kind::Dir);
        let attr = (b"user.x".to_vec(), Vec::new());
        with_attrs.xattrs = vec![attr.clone(), attr];
        let acl = AclEntry {
            tag: AclTag::UserObj,
            who: None,
            hint: None,
            perm: 7,
        };
        with_attrs.acl_access = vec![acl.clone(), acl.clone()];
        let mut with_default = with_attrs.clone();
        with_default.xattrs.pop();
        with_default.acl_default = vec![acl];
        let mut link = a_link("l", 1);
        link.has_data = true;
        let members = [
            a_file("f", 1),
            link,
            node(Kind::Dir),
            with_attrs,
            with_default,
            node(Kind::Symlink { target: vec![b'x'] }),
            node(Kind::Char { major, minor }),
            node(Kind::Block { major, minor }),
            node(Kind::Fifo),
            node(Kind::Socket),
            a_file("g", 2),
        ];
        let mut report = Report::default();
        Script::whole(members).told(&mut report, None);
        let want = Counts {
            files: 2,
            hard_links: 1,
            dirs: 3,
            symlinks: 1,
            devices: 2,
            specials: 2,
            xattrs: 3,
            acls: 3,
            bytes: 16,
            ..Counts::default()
        };
        assert_eq!(report.counts, want);
        assert_eq!((losses(&report), notes(&report)), (vec![], vec![]));
    }

    #[test]
    fn the_offset_is_told_before_each_step_and_the_end_is_handed_on() {
        // autorewritten
        let mut set = Script::whole([a_file("a", 1), a_file("b", 2)]);
        let end = SetEnd {
            split_links: Vec::new(),
            notes: vec!["odd".into()],
        };
        set.end = Ok(end.clone());
        let mut at = Vec::new();
        let report = &mut Report::default();
        let got = members(&mut set, 7, None, report, None, &mut |n| at.push(n));
        assert_eq!((got, at), (Ok(end), vec![0, 100, 200]));
        assert_eq!(notes(report), [""; 0]);

        let mut set = Script::whole([]);
        let damage = SetDamage {
            offset: 5,
            text: "torn".into(),
        };
        set.end = Err(damage.clone());
        let got = members(&mut set, 7, None, report, None, &mut |_| {});
        assert_eq!((got, losses(report)), (Err(damage), vec![]));
    }

    #[test]
    fn what_can_not_be_made_is_a_loss_and_no_member_that_counts() {
        // autorewritten
        let mut set = Script::whole([
            a_file("/", 1),
            entry("/", Kind::Dir, None),
            a_file("a", 2),
            a_file("a", 3),
            a_link("b", 2),
        ]);
        let skipped = Step::Skipped {
            name: b"//../x".to_vec(),
            code: Code::BadName,
            text: "odd".into(),
        };
        set.members.push_front((skipped, Ok(WHOLE)));
        let names = ["/../x", "//../x", "/", "/a", "/b", "/c"];
        let mut listing = Listing::new(names.map(|n| n.as_bytes().to_vec()).into());
        let mut report = Report::default();
        let mut room = a_room();
        let in_room = Some((&mut room, Holes::AsGiven));
        let list = Some(&mut listing);
        members(&mut set, 7, list, &mut report, in_room, &mut |_| {}).unwrap();
        let want = [
            "7 bad_name /../x: odd",
            "7 type_conflict /: the backup has something other than a directory as the root",
            "7 link_target /b: a hard link to /first, and what the set has there by then is \
             another file",
        ];
        assert_eq!(losses(&report), want);
        let want = Counts {
            files: 2,
            dirs: 1,
            bytes: 16,
            ..Counts::default()
        };
        assert_eq!(report.counts, want);
        // The set has their names all the same.
        let unseen: Vec<_> = listing.unseen(false, None).map(|(_, i)| i.path).collect();
        assert_eq!(unseen, [Some(b"/../x".to_vec()), Some(b"c".to_vec())]);
        let mut want = a_room();
        fill(&mut want, &a_file("a", 3), &[1; 8]);
        assert_eq!(need(&room), need(&want));
    }

    #[test]
    fn how_a_files_data_ended_is_told() {
        // autorewritten
        let sink = |e| Err(DataError::Sink(e));
        let unsummed = DataEnd {
            unsummed: true,
            ..WHOLE
        };
        let zero_tail = DataEnd {
            zero_tail: true,
            ..WHOLE
        };
        let mut report = Report::default();
        Script::new([
            (a_file("a", 1), Ok(unsummed)),
            (a_file("b", 2), Ok(zero_tail)),
            (a_file("c", 3), bad("torn")),
            (a_file("d", 4), sink(SinkError::File("too long".into()))),
            (a_file("e", 5), sink(SinkError::Stop("full".into()))),
            (a_file("f", 6), Ok(WHOLE)),
        ])
        .told(&mut report, None);
        let want = [
            "7 data_damaged /c: torn",
            "7 data_damaged /d: too long",
            "7 data_damaged /e: full",
        ];
        assert_eq!(losses(&report), want);
        let want = "7 changed_in_backup /b: it changed while Mondo read it; this is how it was at \
                    the second reading";
        assert_eq!(notes(&report), [want]);
        // What was read of a damaged file counts too.
        let c = report.counts;
        assert_eq!(
            (c.files, c.bytes, c.unsummed, c.unsummed_bytes),
            (6, 48, 1, 8)
        );
    }

    #[test]
    fn a_damaged_file_is_damaged_under_each_of_its_names() {
        // autorewritten
        let set = || {
            // It comes with its data, and nothing says which file it is a name of.
            let mut alone = a_link("d", 0);
            (alone.file, alone.has_data) = (None, true);
            // Such a file is whole.
            let zero_tail = DataEnd {
                zero_tail: true,
                ..WHOLE
            };
            Script::new([
                (a_file("a", 1), bad("torn")),
                (a_file("b", 2), Ok(zero_tail)),
                (entry("c", Kind::File, None), bad("torn")),
                (alone, Ok(WHOLE)),
                (a_link("a2", 1), Ok(WHOLE)),
                (a_link("b2", 2), Ok(WHOLE)),
                (a_link("a3", 1), Ok(WHOLE)),
            ])
        };
        let mut report = Report::default();
        set().told(&mut report, None);
        let same = "it is the same file as /first, which has this on the report";
        let want = [
            "7 data_damaged /a: torn".to_owned(),
            "7 data_damaged /c: torn".to_owned(),
            format!("7 data_damaged /a2: {same}"),
            format!("7 data_damaged /a3: {same}"),
        ];
        assert_eq!(losses(&report), want);
        assert_eq!(report.counts.hard_links, 4);

        // Once the report has had to leave something out, no more are remembered.
        let mut full = Report::default();
        let long = " ".repeat(LIST_MAX);
        full.incomplete(Item::general(Code::DataDamaged, long));
        assert_eq!(full.incomplete_list().unlisted(), 1);
        set().told(&mut full, None);
        assert_eq!(losses(&full), want[..2]);
    }

    #[test]
    fn a_sets_members_take_room_as_what_they_are() {
        // autorewritten
        let attrs = vec![(b"user.x".to_vec(), vec![1; 300])];
        let mut file = a_file("a", 1);
        file.xattrs.clone_from(&attrs);
        let mut dir = entry("d", Kind::Dir, None);
        dir.xattrs.clone_from(&attrs);
        let link = a_link("a2", 1);
        let mut room = a_room();
        let mut report = Report::default();
        let torn = a_file("t", 2);
        Script::new([
            (file.clone(), Ok(WHOLE)),
            (dir.clone(), Ok(WHOLE)),
            (link.clone(), Ok(WHOLE)),
            (torn.clone(), bad("torn")),
        ])
        .told(&mut report, Some(&mut room));
        assert_eq!((report.counts.files, report.counts.bytes), (2, 16));
        let mut want = a_room();
        fill(&mut want, &file, &[1; 8]);
        want.attributes(&file.path, &attrs);
        want.other(&dir);
        want.attributes(&dir.path, &attrs);
        want.other(&link);
        fill(&mut want, &torn, &[1; 8]);
        assert_eq!(need(&room), need(&want));
    }

    // ---- Hard links ----

    /// Whether each of MEMBERS, one after another, is a link that can't be made.  `a=1` is
    /// file 1, `b>1` a link to it, `b>1!` one with data, `p|` a pipe and `d/` a directory,
    /// which is no name of file 1 though it has that number.
    fn lost_of(links: &mut Links, members: &str) -> Vec<bool> {
        // autorewritten
        let member = |m: &str| {
            if let Some((path, file)) = m.split_once('=') {
                return a_file(path, file.parse().unwrap());
            }
            if let Some((path, file)) = m.split_once('>') {
                let mut link = a_link(path, file.trim_end_matches('!').parse().unwrap());
                link.has_data = file.ends_with('!');
                return link;
            }
            match m.strip_suffix('/') {
                Some(path) => entry(path, Kind::Dir, Some(1)),
                None => entry(m.trim_end_matches('|'), Kind::Fifo, None),
            }
        };
        let is_lost = |m| lost(&member(m), links).is_some();
        members.split(' ').map(is_lost).collect()
    }

    #[test]
    fn a_link_is_lost_when_all_names_of_its_file_went_to_others() {
        // autorewritten
        let last_is_lost = |members: &str| {
            let all = lost_of(&mut Links::default(), members);
            let (last, before) = all.split_last().unwrap();
            assert!(!before.contains(&true), "{members}: {all:?}");
            *last
        };
        for lost in [
            "b>1",
            "a=1 a=2 b>1",
            "a=1 a/ b>1",
            "a=1 a| b>1",
            "a=1 b>1 a=2 b/ c>1",
            // A link takes its path from the file that had it.
            "b=2 a=1 b>1 c>2",
            // One to itself changes nothing.
            "a=1 a>1 a=2 b>1",
        ] {
            assert!(last_is_lost(lost), "{lost}");
        }
        for made in [
            "a=1 b>1",
            "a=1 a>1 b>1",
            // Another name is as good as the first.
            "a=1 b>1 a=2 c>1",
            // With data of its own it is a file that others can be linked to.
            "a=1 a=2 b>1! c>1",
        ] {
            assert!(!last_is_lost(made), "{made}");
        }
    }

    /// Links with all but LEFT bytes of what one set may take, 128 MiB, used up.
    fn links_with_room_for(left: usize) -> Links {
        // autorewritten
        let wait = |value: usize| {
            let mut links = Links::default();
            let acls = Acls {
                values: vec![(Vec::new(), vec![0; value])],
                ..Acls::default()
            };
            assert!(links.acls(&rel("waits"), acls, usize::MAX));
            links
        };
        let empty = wait(0).cost();
        wait((128 << 20) - empty - left)
    }

    #[test]
    fn past_the_names_there_is_room_for_no_link_is_called_lost() {
        // autorewritten
        assert_eq!(NAMES_MAX, 128 << 20);
        for fits in ["a=1", "a=1 b>1", "b>1!"] {
            let mut links = Links::default();
            lost_of(&mut links, fits);
            let cost = links.cost();
            for (left, is_lost) in [(cost, true), (cost - 1, false)] {
                let links = &mut links_with_room_for(left);
                assert!(!lost_of(links, fits).contains(&true));
                assert_eq!(links.lacks_some(), !is_lost, "{fits}");
                assert_eq!(lost_of(links, "x>9"), [is_lost], "{fits}");
            }
        }
        // More than all can be in use already.
        let links = &mut links_with_room_for(0);
        let wait = Acls {
            values: vec![(vec![b'x'], Vec::new())],
            ..Acls::default()
        };
        assert!(links.acls(&rel("more"), wait, usize::MAX));
        assert!(links.cost() > NAMES_MAX);
        assert_eq!(lost_of(links, "a=1 x>9"), [false, false]);
    }

    // ---- The big files ----

    /// What `big` says of B, one of BACKUP's.
    fn of_big(backup: &Backup, b: &BigFile, room: Option<&mut Room>) -> Report {
        let mut report = Report::default();
        big(&backup.media, b, &Tools::default(), &mut report, room);
        report
    }

    #[test]
    fn a_big_file_is_compared_with_its_length_and_md5() {
        // autorewritten
        let backup = Backup::new("big");
        let whole = backup.big("//big", b"12345");
        let told = |change: fn(&mut BigFile)| {
            let mut b = whole.clone();
            change(&mut b);
            let report = of_big(&backup, &b, None);
            assert_eq!((report.counts.big_files, report.counts.bytes), (1, 5));
            assert_eq!((report.counts.files, report.counts.dirs), (0, 0));
            (losses(&report), notes(&report))
        };
        let line = |text: &str| vec![text.to_owned()];
        assert_eq!(told(|_| {}), (vec![], vec![]));
        let long = line("mismatch /big: it has 5 bytes, and had 6 when Mondo began with it");
        assert_eq!(told(|b| b.info.size = 6), (long.clone(), vec![]));
        let other = line("mismatch /big: its MD5 isn't the one Mondo took before reading it");
        assert_eq!(told(|b| b.info.md5 = Some([1; 16])), (other, vec![]));
        let no_md5 =
            line("records /big: the backup has no MD5 for it, so only its length was compared");
        assert_eq!(told(|b| b.info.md5 = None), (vec![], no_md5.clone()));
        let both = told(|b| (b.info.md5, b.info.size) = (None, 6));
        assert_eq!(both, (long, no_md5));
        // Of one that is cut or damaged only that is told.
        let cut = told(|b| (b.info.md5, b.cut) = (None, Some("slice 2 is missing".into())));
        assert_eq!(cut, (line("data_damaged /big: slice 2 is missing"), vec![]));

        let mut torn = whole;
        torn.parts[0].codec = Some(Codec::Gzip);
        let report = of_big(&backup, &torn, None);
        assert!(losses(&report)[0].starts_with("data_damaged /big: slice 1: "));
        assert_eq!((losses(&report).len(), report.counts.big_files), (1, 1));
    }

    #[test]
    fn a_big_file_that_can_not_be_made_is_a_loss() {
        // autorewritten
        let backup = Backup::new("odd");
        let told = |name: &str, mode| {
            let mut b = backup.big("/x", b"12345");
            b.info.name = name.into();
            b.info.mode = mode;
            let mut room = a_room();
            let report = of_big(&backup, &b, Some(&mut room));
            assert_eq!(notes(&report), [""; 0]);
            let c = report.counts;
            let counts = (c.big_files, c.dirs, c.bytes);
            (losses(&report), counts, need(&room) == Need::default())
        };
        let line = |text: &str| vec![text.to_owned()];
        let (file, dir, pipe) = (0o100_644, 0o040_755, 0o010_644);
        // The slices of a bad name can be damaged too, so they are read.
        let dots = line("bad_name /../x: a name with a \"..\" component");
        assert_eq!(told("/../x", file), (dots.clone(), (1, 0, 5), true));
        assert_eq!(told("/../x", pipe), (dots.clone(), (1, 0, 5), true));
        assert_eq!(told("/../x", dir), (dots, (0, 1, 0), true));
        let root = "type_conflict /: the backup has something other than a directory as the root";
        assert_eq!(told("/", file), (line(root), (0, 0, 0), true));
        let kind = "unsupported /x: a big file of a kind that has no data (mode 10000)";
        assert_eq!(told("/x", pipe), (line(kind), (0, 0, 0), true));
        let link = "unsupported /: a big file of a kind that has no data (mode 120000)";
        assert_eq!(told("//", 0o120_777), (line(link), (0, 0, 0), true));
        assert_eq!(told("/", dir), (vec![], (0, 1, 0), true));
        assert_eq!(told("/x", dir), (vec![], (0, 1, 0), false));
        assert_eq!(told("/x", file), (vec![], (1, 0, 5), false));
    }

    #[test]
    fn an_image_is_read_but_neither_compared_nor_given_room() {
        // autorewritten
        let backup = Backup::new("image");
        let mut b = backup.big("/dev/sda1", b"12345");
        (b.info.size, b.info.md5) = (99, None);
        for mode in [0o060_660, 0o100_644] {
            b.info.mode = mode;
            let mut room = a_room();
            let report = of_big(&backup, &b, Some(&mut room));
            assert_eq!((losses(&report), notes(&report)), (vec![], vec![]));
            assert_eq!((report.counts.big_files, report.counts.bytes), (1, 5));
            assert_eq!(need(&room), Need::default());
        }
        b.cut = Some("slice 2 is missing".into());
        let report = of_big(&backup, &b, None);
        let want = "data_damaged /dev/sda1: slice 2 is missing";
        assert_eq!(
            (losses(&report), report.counts.bytes),
            (vec![want.into()], 5)
        );
        // One of NTFS can have any name.
        (b.info.name, b.info.ntfs) = (b"/../ntfs".to_vec(), true);
        let want = "data_damaged /../ntfs: slice 2 is missing";
        assert_eq!(losses(&of_big(&backup, &b, None)), [want]);
    }

    #[test]
    fn a_second_name_of_a_big_file_takes_no_room_unless_the_first_is_spoilt() {
        // autorewritten
        let backup = Backup::new("names");
        let b = |name: &str| backup.big(name, &[1; 3000]);
        let blocks = |bigs: &[BigFile]| {
            let mut room = a_room();
            for b in bigs {
                of_big(&backup, b, Some(&mut room));
            }
            let need = need(&room);
            (need.least / 1024, need.files)
        };
        assert_eq!(blocks(&[b("/a"), b("/b")]), (3, 1));
        let mut alone = [b("/a"), b("/b")];
        for b in &mut alone {
            b.info.nlink = 1;
        }
        assert_eq!(blocks(&alone), (6, 2));
        // What slice 0 says of the two is the same, and wrong.
        let spoil: [fn(&mut BigFile); 3] = [
            |b| b.info.size = 1,
            |b| b.info.md5 = Some([1; 16]),
            |b| b.cut = Some("cut".into()),
        ];
        for spoil in spoil {
            let mut both = [b("/a"), b("/b")];
            both.iter_mut().for_each(spoil);
            assert_eq!(blocks(&both), (6, 2));
        }
        // Zeros are holes only in a file that had some.
        let mut zeros = backup.big("/z", &[0; 4096]);
        assert_eq!(blocks(from_ref(&zeros)), (0, 1));
        zeros.had_holes = false;
        assert_eq!(blocks(from_ref(&zeros)), (4, 1));
    }

    // ---- The attribute lists ----

    /// What `lists` says of these two, as set N's.
    fn of_lists(b: &Backup, xattrs: Option<&[u8]>, acls: Option<&[u8]>, n: Option<u32>) -> Report {
        // autorewritten
        let xattrs = xattrs.map(|l| b.put("xattrs", l));
        let acls = acls.map(|l| b.put("acls", l));
        let mut report = Report::default();
        lists(
            &b.media,
            xattrs.as_ref(),
            acls.as_ref(),
            n,
            &mut report,
            None,
        );
        report
    }

    const XATTRS: &str = "# file: a\nuser.x=0x31\nsystem.posix_acl_access=0x32\n\n\
                          # file: b\nsystem.posix_acl_default=0x32\nsystem.nfs4_acl=0x\nuser.z=0x\n\n";
    const ACLS: &str = "# file: a\nuser::rw-\ngroup::r--\nother::r--\n\n\
                        # file: b\nuser::rw-\nuser:joe:r--\ngroup::r--\nother::r--\n\n\
                        # file: c\nuser::rw-\ngroup::r--\nother::r--\ndefault:user::rwx\n\n";

    #[test]
    fn an_acl_counts_once_by_the_xattr_list_where_there_is_one() {
        // autorewritten
        let b = Backup::new("lists");
        let (xattrs, acls) = (pack(XATTRS.as_bytes()), pack(ACLS.as_bytes()));
        let count = |xattrs, acls| {
            let report = of_lists(&b, xattrs, acls, None);
            assert_eq!((losses(&report), notes(&report)), (vec![], vec![]));
            (report.counts.xattrs, report.counts.acls)
        };
        assert_eq!(count(None, None), (0, 0));
        assert_eq!(count(Some(&xattrs), None), (3, 2));
        assert_eq!(count(None, Some(&acls)), (0, 2));
        // The mode alone is no ACL.
        let (a, _) = ACLS.split_once("# file: b").unwrap();
        let a = pack(a.as_bytes());
        assert_eq!(count(None, Some(&a)), (0, 0));
        assert_eq!(count(Some(&xattrs), Some(&acls)), (3, 2));
        assert_eq!(count(Some(&pack(b"")), Some(&acls)), (0, 0));
    }

    #[test]
    fn a_bad_block_costs_itself_and_a_torn_list_its_rest() {
        // autorewritten
        let b = Backup::new("torn");
        let torn = |good: &str| {
            let list = pack(format!("# file: /bad\nodd\n\n{good}{good}").as_bytes());
            list[..list.len() - 9].to_vec()
        };
        let (xattrs, acls) = (torn(XATTRS), torn(ACLS));
        let rest = |report: &Report, kind: &str| {
            let lost = losses(report);
            assert_eq!(lost.len(), 2, "{lost:?}");
            let start = format!("list_damaged: the rest of the {kind} list is lost: ");
            assert!(lost[1].contains(&start), "{}", lost[1]);
            (lost[0].clone(), lost[1].starts_with("5 "))
        };
        let report = of_lists(&b, Some(&xattrs), None, Some(5));
        let want = "5 list_damaged /bad: in the xattr list: \"odd\" isn't an attribute";
        assert_eq!(rest(&report, "xattr"), (want.into(), true));
        // The last block isn't whole.
        assert_eq!((report.counts.xattrs, report.counts.acls), (4, 3));
        let report = of_lists(&b, None, Some(&acls), None);
        let want = "list_damaged /bad: in the ACL list: \"odd\" isn't an ACL entry";
        assert_eq!(rest(&report, "ACL"), (want.into(), false));
        assert_eq!((report.counts.xattrs, report.counts.acls), (0, 3));

        let (gone, mut report) = (Some(&NOWHERE), Report::default());
        lists(&b.media, gone, gone, Some(5), &mut report, None);
        let want = ["xattr", "ACL"]
            .map(|kind| format!("5 list_damaged: the {kind} list can't be read: {NO_MEDIUM}"));
        assert_eq!(losses(&report), want);
    }

    #[test]
    fn the_attributes_of_a_list_take_room_where_their_file_is() {
        // autorewritten
        let b = Backup::new("attributes");
        let long = "31".repeat(300);
        let list = format!("# file: a\nuser.x=0x{long}\n\n# file: ../a\nuser.x=0x{long}\n\n");
        let list = b.put("list", pack(list.as_bytes()));
        let file = a_file("a", 1);
        let [mut room, mut want] = [(); 2].map(|()| {
            let mut room = a_room();
            fill(&mut room, &file, b"1");
            room
        });
        let mut report = Report::default();
        lists(
            &b.media,
            Some(&list),
            None,
            None,
            &mut report,
            Some(&mut room),
        );
        assert_eq!((losses(&report), report.counts.xattrs), (vec![], 2));
        want.attributes(&file.path, &[(b"user.x".to_vec(), vec![0x31; 300])]);
        assert_eq!(need(&room), need(&want));
    }

    // ---- A set's file list ----

    /// What is left of the file list LINES, with a `|` between two, once the set turned
    /// out to have SET.
    fn unseen(lines: &str, set: &[&str], damaged: bool, star: Option<&Sockets>) -> Vec<String> {
        // autorewritten
        let names = lines.split('|').map(|l| l.as_bytes().to_vec());
        let mut listing = Listing::new(names.collect());
        for name in set {
            listing.see(name.as_bytes());
        }
        let line = |(is_loss, i): (bool, Item)| {
            assert_eq!(i.set, None);
            let mut report = Report::default();
            report.note(i);
            let loss = if is_loss { "LOSS " } else { "" };
            format!("{loss}{}", notes(&report).concat())
        };
        listing.unseen(damaged, star).map(line).collect()
    }

    const EMPTY: &str = "LOSS newline_name: the file list has an empty line, which comes from a \
                         name with a newline in it: Mondo can't back such a file up, and which one \
                         it was isn't known";
    const PIECE: &str = "part of a name with a newline in it, which Mondo can't back up";
    const SOCKET: &str = "it is a socket, which star can't store.  The program that uses it \
                          normally makes a new one when it starts";

    #[test]
    fn a_piece_of_a_name_is_not_taken_for_the_file_it_looks_like() {
        // autorewritten
        let none = [""; 0];
        let left = |lines, set: &[&str]| unseen(lines, set, false, None);
        // "/x", and "/x" with a newline at its end, in a set with the root: star and afio
        // have a name of their own for that.
        for root in ["/", "."] {
            assert_eq!(left("|/|/x|/x", &[root, "x"]), [EMPTY]);
        }
        assert_eq!(unseen("|/x|/x", &["x"], true, None), [EMPTY]);
        assert_eq!(left("", &["/"]), [EMPTY]);
        // "/a", "/x" and "/a", newline, "x"; the last time without "/x", which the set
        // has all the same, as Mondo was started in "/".
        let x = format!("LOSS newline_name /x: {PIECE}");
        assert_eq!(left("/a|/a|/x|x", &["a", "x"]), [&x[..]]);
        assert_eq!(left("/a|/a|x", &["a", "x"]), [&x[..]]);
        // A list of the user's own.
        assert_eq!(left("a|x|x", &["a", "x"]), none);
        assert_eq!(left("a|x", &["a"]), [&x[..]]);
        assert_eq!(left("/a|/a/|/x|//x", &["a", "x"]), none);
    }

    #[test]
    fn what_a_set_lacks_is_told_by_the_surest_reason() {
        // autorewritten
        let sockets: Sockets = [b"s".to_vec(), b"dev/s".to_vec()].into();
        let list = "/s|/gone|/dev/s|/dev/gone|s|/dev|/here|/../x";
        let told = |damaged, star| unseen(list, &["here", "b", "zzz"], damaged, star);
        let line = |loss: bool, code: &str, path: &str, text: &str| {
            let loss = if loss { "LOSS " } else { "" };
            format!("{loss}{code} /{path}: {text}")
        };
        let lacks = |path, text| line(true, "not_in_set", path, text);
        let piece = line(true, "newline_name", "s", PIECE);

        // afio stores sockets, so there none is the reason.
        let device = "a device that was gone when Mondo came to it";
        let gone = "it is listed, and isn't in the set: gone or unreadable at the time";
        let want = [
            lacks("/../x", gone),
            lacks("dev", gone),
            line(false, "device_gone", "dev/gone", device),
            line(false, "device_gone", "dev/s", device),
            lacks("gone", gone),
            lacks("s", gone),
            piece.clone(),
        ];
        assert_eq!(told(false, None), want);

        // With star it may be, or star has said so.
        let device = format!("{device}, or a socket, which star can't store");
        let gone = "it is listed, and isn't in the set: it was gone or unreadable when Mondo came \
                    to it, or it is a socket, which star can't store";
        let want = [
            lacks("/../x", gone),
            lacks("dev", gone),
            line(false, "device_gone", "dev/gone", &device),
            line(false, "not_in_set", "dev/s", SOCKET),
            lacks("gone", gone),
            lacks("s", SOCKET),
            piece,
        ];
        assert_eq!(told(false, Some(&sockets)), want);

        // The others can be behind the damage.
        let after = |path| {
            let text = "it is listed, and wasn't found before the damage";
            line(true, "after_damage", path, text)
        };
        let want = [
            after("/../x"),
            after("dev"),
            after("dev/gone"),
            line(false, "not_in_set", "dev/s", SOCKET),
            after("gone"),
            lacks("s", SOCKET),
            after("s"),
        ];
        assert_eq!(told(true, Some(&sockets)), want);
    }

    #[test]
    fn a_name_is_compared_as_a_path_or_as_it_is_where_it_is_none() {
        assert_eq!(key(b"//a/./b/"), b"a/b");
        assert_eq!(key(b"/"), b"");
        assert_eq!(key(b""), b"");
        assert_eq!(key(b"/a/../b"), b"/a/../b");
        assert_eq!(unseen("/a/../b", &["/a/../b"], false, None), [""; 0]);
    }
}
