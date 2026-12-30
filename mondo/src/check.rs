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
    use crate::render::tests::no_media;
    use crate::unpack::tests::big_file;

    fn said(m: &Media) -> (Vec<(Code, Option<u32>)>, Vec<Code>) {
        let mut r = Report::default();
        known(m, &mut r);
        let lost = r.incomplete_list().items().iter().map(|i| (i.code, i.set));
        let notes = r.note_list().items().iter().map(|i| i.code);
        (lost.collect(), notes.collect())
    }

    #[test]
    fn a_piece_of_a_name_is_not_taken_for_the_file_it_looks_like() {
        let unseen = |lines: &str, set: &[&str], damaged| -> Vec<_> {
            let names = lines.split('|').map(|l| l.as_bytes().to_vec());
            let mut l = Listing::new(names.collect());
            for n in set {
                l.see(n.as_bytes());
            }
            let text = |i: Item| (i.code, i.path.map(|p| String::from_utf8(p).unwrap()));
            l.unseen(damaged, None)
                .map(|(loss, i)| (loss, text(i)))
                .collect()
        };
        let piece = |p: Option<&str>| (true, (Code::NewlineName, p.map(ToString::to_string)));
        // "/x", and "/x" with a newline at its end, in a set with the root:
        // star and afio have a name of their own for that.
        for root in ["/", "."] {
            assert_eq!(unseen("|/|/x|/x", &[root, "x"], false), [piece(None)]);
        }
        assert_eq!(unseen("|/x|/x", &["x"], true), [piece(None)]);
        assert_eq!(unseen("", &["/"], false), [piece(None)]);
        // "/a", "/x" and "/a", newline, "x"; the last time without "/x", which
        // the set has all the same, as Mondo was started in "/".
        let line = [piece(Some("x"))];
        assert_eq!(unseen("/a|/a|/x|x", &["a", "x"], false), line);
        assert_eq!(unseen("/a|/a|x", &["a", "x"], false), line);
        // A list of the user's own.
        assert_eq!(unseen("a|x|x", &["a", "x"], false), []);
        assert_eq!(unseen("/a|/a/|/x|//x", &["a", "x"], false), []);
    }

    #[test]
    fn a_path_is_called_a_socket_only_where_star_said_so() {
        let names = ["/s", "/gone", "/dev/s", "/dev/gone", "s"];
        let l = Listing::new(names.map(|n| n.as_bytes().to_vec()).into());
        let said = |damaged, star: Option<&Sockets>| -> Vec<_> {
            let of = |(loss, i): (bool, Item)| {
                let name = String::from_utf8(i.path.unwrap()).unwrap();
                let is = i.text.contains("is a socket, which");
                let sure = is && !i.text.contains("or it is");
                let maybe = !sure && i.text.contains("socket");
                (name, loss, i.code, sure, maybe)
            };
            l.unseen(damaged, star).map(of).collect()
        };
        let row = |n: &str, loss, code, sure, maybe| (n.to_owned(), loss, code, sure, maybe);
        // afio stores them, so there it can't be the reason.
        let piece = row("s", true, Code::NewlineName, false, false);
        let want = [
            row("dev/gone", false, Code::DeviceGone, false, false),
            row("dev/s", false, Code::DeviceGone, false, false),
            row("gone", true, Code::NotInSet, false, false),
            row("s", true, Code::NotInSet, false, false),
            piece.clone(),
        ];
        assert_eq!(said(false, None), want);
        let told = Told {
            sockets: [b"s".to_vec(), b"dev/s".to_vec()].into(),
        };
        assert!(told.of(Format::Afio).is_none());
        let star = told.of(Format::Star);
        let want = [
            row("dev/gone", false, Code::DeviceGone, false, true),
            row("dev/s", false, Code::NotInSet, true, false),
            row("gone", true, Code::NotInSet, false, true),
            row("s", true, Code::NotInSet, true, false),
            piece,
        ];
        assert_eq!(said(false, star), want);
        // Damage took the others; these were never there.
        let got = said(true, star);
        let after = |n: &str| row(n, true, Code::AfterDamage, false, false);
        assert_eq!((&got[0], &got[2]), (&after("dev/gone"), &after("gone")));
        assert_eq!((&got[1], &got[3]), (&want[1], &want[3]));
    }

    #[test]
    fn what_can_be_told_from_the_media_is_told_before_the_start() {
        let lost = |set| (Code::ListDamaged, set);
        let mut media = no_media();
        assert_eq!(said(&media), (vec![], vec![Code::Records]));
        media.records.acl = true;
        assert_eq!(said(&media), (vec![lost(None)], vec![]));
        media.bigs = vec![big_file("/dev/sda1", 1, 1)];
        media.missing_bigs = vec![b"/x".to_vec()];
        let place = Place {
            medium: 0,
            rel: "x".into(),
        };
        let set = |number, xattrs: Option<Place>| SetFile {
            number,
            format: Format::Star,
            codec: None,
            place: place.clone(),
            size: 0,
            filelist: None,
            xattrs,
            acls: Some(place.clone()),
        };
        // Only ACL lists: right if that is all the backup was made with.
        let bigs = [(Code::BigFileMissing, None), (Code::PartitionImage, None)];
        media.sets = vec![set(0, None), set(1, None)];
        let star = vec![Code::SplitLink];
        // The rest of what -z can keep isn't in it, which is said.
        let acls_only = [&star[..], &[Code::Records]].concat();
        assert_eq!(said(&media), (bigs.to_vec(), acls_only));
        media.records.xattr = true;
        let both = [lost(Some(0)), lost(Some(1))];
        assert_eq!(said(&media).0, [&bigs[..], &both[..]].concat());
        media.sets[0].xattrs = Some(place.clone());
        media.bigs[0].info.name = b"/big".to_vec();
        let want = [bigs[0], lost(Some(1)), lost(None)];
        assert_eq!(said(&media), (want.to_vec(), star));
    }
}
