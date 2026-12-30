//! `bko-mondo check`: everything `unpack` would read, read and compared
//! with itself, and nothing written.

use crate::codec::Tools;
use crate::entry::{Entry, Kind, RelPath, no_slash};
use crate::layout::{gather, twice};
use crate::links::Links;
use crate::lists::{AclList, ListError, XattrList, unread};
use crate::media::{Format, Media, Place, SetFile};
use crate::progress::Progress;
use crate::report::{Code, Item, Report};
use crate::room::{Both, Room};
use crate::set::{DataError, NullSink, SetDamage, SetEnd, SetReader, SinkError, Step};
use crate::slices::{self, BigFile, Slice0};
use crate::unpack::Same;
use crate::write::{Holes, root_no_dir};
use std::collections::HashSet;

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

fn set(
    media: &Media,
    s: &SetFile,
    star: Option<&Sockets>,
    tools: &Tools,
    r: &mut Report,
    room: Option<&mut Room>,
    at: &mut dyn FnMut(u64),
) {
    let n = s.number;
    let room = room.map(|room| (room, Holes::of(s.format)));
    let mut listing = match media.names(s) {
        Ok(names) => names.map(Listing::new),
        Err(e) => {
            let text = format!("the set's file list can't be used: {e}");
            r.incomplete(Item::general(Code::ListDamaged, text).in_set(n));
            None
        }
    };
    let end = media
        .reader(s, tools)
        .and_then(|mut reader| members(&mut *reader, n, listing.as_mut(), r, room, at));
    let damaged = end.is_err();
    match end {
        Ok(end) => {
            r.counts.sets += 1;
            for l in end.split_links {
                let first = l.names.first().map(RelPath::bytes).unwrap_or_default();
                let text = format!("{} of its {} names are in this set", l.names.len(), l.nlink);
                r.note(Item::about(Code::SplitLink, first, text).in_set(n));
            }
            for text in end.notes {
                r.note(Item::general(Code::Records, text).in_set(n));
            }
        }
        Err(SetDamage { offset, text }) => {
            let text = format!("at byte {offset}: {text}; what follows is lost");
            r.incomplete(Item::general(Code::SetDamaged, text).in_set(n));
        }
    }
    for (is_loss, item) in listing.iter().flat_map(|l| l.unseen(damaged, star)) {
        if is_loss {
            r.incomplete(item.in_set(n));
        } else {
            r.note(item.in_set(n));
        }
    }
}

/// Every member of set N.
pub(crate) fn members(
    reader: &mut dyn SetReader,
    n: u32,
    mut listing: Option<&mut Listing>,
    r: &mut Report,
    mut room: Option<(&mut Room, Holes)>,
    at: &mut dyn FnMut(u64),
) -> Result<SetEnd, SetDamage> {
    // The damaged files, for the links to them.
    let mut damaged: HashSet<u64> = HashSet::new();
    // Which files still have a name when a link to one comes.
    let mut links = Links::default();
    loop {
        at(reader.offset());
        match reader.step()? {
            Step::End(end) => return Ok(end),
            Step::Skipped { name, code, text } => {
                if let Some(l) = &mut listing {
                    l.see(&name);
                }
                r.incomplete(Item::about(code, no_slash(&name), text).in_set(n));
            }
            Step::Entry(e) => {
                if let Some(l) = &mut listing {
                    l.see(e.path.bytes());
                }
                if e.path.is_root() && e.kind != Kind::Dir {
                    r.incomplete(root_no_dir().in_set(n));
                    continue;
                }
                if let Some(why) = lost(&e, &mut links) {
                    r.incomplete(Item::about(Code::LinkTarget, e.path.bytes(), why).in_set(n));
                    continue;
                }
                count(&e, r);
                match &e.kind {
                    Kind::File => {
                        let bad = !file(reader, &e, n, r, &mut room);
                        // Past the report's limit its links aren't listed
                        // either, so it needn't grow.
                        if bad && r.incomplete_list().unlisted() == 0 {
                            damaged.extend(e.file);
                        }
                    }
                    Kind::HardLink { to } if e.file.is_some_and(|f| damaged.contains(&f)) => {
                        let item = Item::same_file(Code::DataDamaged, &e.path, to);
                        r.incomplete(item.in_set(n));
                    }
                    _ => {}
                }
                if let Some((room, _)) = room.as_mut().filter(|_| e.kind != Kind::File) {
                    room.other(&e);
                }
                if let Some((room, _)) = room.as_mut().filter(|_| !e.xattrs.is_empty()) {
                    // Where a list has them too they count twice: it is the most.
                    room.attributes(&e.path, &e.xattrs);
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
    let room = NAMES_MAX.saturating_sub(links.cost());
    match &e.kind {
        Kind::Dir => links.forget(&e.path),
        Kind::HardLink { to } if !links.is_name(&e.path, e.file) => {
            if let Some(name) = links.name(e.file, 0).cloned() {
                let _ = links.linked(&e.path, &name, room); // no ACL waits here
            } else if e.has_data || links.lacks_some() {
                links.made(&e.path, e.file, room);
            } else {
                let why = "and what the set has there by then is another file";
                return Some(format!("a hard link to {}, {why}", to.show()));
            }
        }
        Kind::HardLink { .. } => {}
        _ => links.made(&e.path, e.file, room),
    }
    None
}

fn count(e: &Entry, r: &mut Report) {
    let c = &mut r.counts;
    match e.kind {
        Kind::File => c.files += 1,
        Kind::HardLink { .. } => c.hard_links += 1,
        Kind::Dir => c.dirs += 1,
        Kind::Symlink { .. } => c.symlinks += 1,
        Kind::Char { .. } | Kind::Block { .. } => c.devices += 1,
        Kind::Fifo | Kind::Socket => c.specials += 1,
    }
    c.xattrs += e.xattrs.len() as u64;
    c.acls += u64::from(!e.acl_access.is_empty()) + u64::from(!e.acl_default.is_empty());
}

/// False if its data are damaged.
fn file(
    reader: &mut dyn SetReader,
    e: &Entry,
    n: u32,
    r: &mut Report,
    room: &mut Option<(&mut Room, Holes)>,
) -> bool {
    let mut sink = NullSink::default();
    let path = e.path.bytes();
    let end = match room {
        None => reader.data(&mut sink),
        Some((room, holes)) => room.file(&e.path, e.file, *holes, &mut |out| {
            reader.data(&mut Both(&mut sink, out))
        }),
    };
    r.counts
        .data(sink.bytes, end.as_ref().is_ok_and(|e| e.unsummed));
    match end {
        Ok(end) => {
            if end.zero_tail {
                let text =
                    "it changed while Mondo read it; this is how it was at the second reading";
                r.note(Item::about(Code::ChangedInBackup, path, text).in_set(n));
            }
            true
        }
        Err(e) => {
            r.incomplete(Item::about(Code::DataDamaged, path, why(e)).in_set(n));
            false
        }
    }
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
    let t = info.mode & 0o170_000;
    let text = format!("a big file of a kind that has no data (mode {t:o})");
    Item::about(Code::Unsupported, no_slash(&info.name), text)
}

fn big(media: &Media, b: &BigFile, tools: &Tools, r: &mut Report, room: Option<&mut Room>) {
    let path = no_slash(&b.info.name);
    let clean = RelPath::clean(&b.info.name);
    if !b.info.is_image() {
        match (&clean, b.info.mode >> 12) {
            (Err(e), _) => r.incomplete(Item::about(Code::BadName, path, e)),
            (Ok(p), 0o10) if p.is_root() => return r.incomplete(root_no_dir()),
            (Ok(_), 0o04 | 0o10) => {}
            (Ok(_), _) => return r.incomplete(no_data(&b.info)),
        }
    }
    // An image is never written.
    let mut room = room.filter(|_| !b.info.is_image()).zip(clean.ok());
    if b.info.mode >> 12 == 0o04 {
        r.counts.dirs += 1;
        if let Some((room, path)) = room {
            room.directory(&path);
        }
        return;
    }
    r.counts.big_files += 1;
    let mut sink = NullSink::default();
    let end = match &mut room {
        None => slices::copy(media, b, tools, &mut sink),
        Some((room, path)) => {
            let (same, holes) = (Same::of(&b.info), Holes::of_big(b));
            room.big(path, same, holes, &mut |out| {
                slices::copy(media, b, tools, &mut Both(&mut sink, out))
            })
        }
    };
    let right = end.as_ref().is_ok_and(|end| b.info.differs(end).is_none());
    if let Some((room, path)) = room.filter(|_| !right) {
        room.spoilt(&path);
    }
    match end {
        // An image's length and sum are whatever its device had.
        Ok(_) if b.info.is_image() => {}
        Ok(end) => {
            if b.info.md5.is_none() {
                r.note(Item::about(Code::Records, path, NO_MD5));
            }
            if let Some(text) = b.info.differs(&end) {
                r.incomplete(Item::about(Code::Mismatch, path, text));
            }
        }
        Err(e) => r.incomplete(Item::about(Code::DataDamaged, path, why(e))),
    }
    r.counts.bytes = r.counts.bytes.saturating_add(sink.bytes);
}

fn lists(
    media: &Media,
    xattrs: Option<&Place>,
    acls: Option<&Place>,
    n: Option<u32>,
    r: &mut Report,
    mut room: Option<&mut Room>,
) {
    let mut fail = |mut item: Item| {
        item.set = n;
        r.incomplete(item);
    };
    let (mut attrs, mut with_acl) = (0, 0);
    if let Some(p) = xattrs {
        match media.list(p) {
            Err(e) => fail(unread("xattr", &e)),
            Ok(l) => {
                let mut l = XattrList::new(l);
                loop {
                    match l.block() {
                        Ok(None) => break,
                        Ok(Some(b)) => {
                            let acl = |name: &[u8]| name.starts_with(b"system.posix_acl_");
                            let n = b.attrs.iter().filter(|(name, _)| acl(name)).count();
                            with_acl += n as u64;
                            attrs += (b.attrs.len() - n) as u64;
                            if let (Some(r), Ok(p)) = (&mut room, RelPath::clean(&b.path)) {
                                r.attributes(&p, &b.attrs);
                            }
                        }
                        Err(e) => {
                            let ends = matches!(e, ListError::End(_));
                            fail(e.item("xattr"));
                            if ends {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(p) = acls {
        match media.list(p) {
            Err(e) => fail(unread("ACL", &e)),
            Ok(l) => {
                let mut l = AclList::new(l);
                loop {
                    match l.block() {
                        Ok(None) => break,
                        // The xattr list, where there is one, has counted it.
                        Ok(Some(b)) => {
                            let more = b.access.len() > 3 || !b.default.is_empty();
                            with_acl += u64::from(more && xattrs.is_none());
                        }
                        Err(e) => {
                            let ends = matches!(e, ListError::End(_));
                            fail(e.item("ACL"));
                            if ends {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    r.counts.xattrs += attrs;
    r.counts.acls += with_acl;
}

/// A set's file list, compared with what the set turns out to hold.
pub struct Listing {
    /// Sorted, each once.
    lines: Vec<Line>,
    /// Some line is a whole path, as all are that Mondo lists itself.  Then a
    /// loose one is no path, though the set may have a file it could mean.
    whole: bool,
}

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
        let line = |l: Vec<u8>| Line {
            key: key(&l),
            loose: !l.starts_with(b"/"),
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
        let key = key(name);
        // A whole path sorts before the loose line that looks like it.
        let i = self.lines.partition_point(|l| l.key < key);
        if let Some(l) = self.lines.get_mut(i).filter(|l| l.key == key) {
            // An empty line is never a name.
            l.seen = !l.loose || !(self.whole || l.key.is_empty());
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
        self.lines.iter().filter(|l| !l.seen).map(move |l| {
            if l.loose && l.key.is_empty() {
                let text = "the file list has an empty line, which comes from a name with a \
                            newline in it: Mondo can't back such a file up, and which one it was \
                            isn't known";
                return (true, Item::general(Code::NewlineName, text));
            }
            let dev = l.key.starts_with(b"dev/");
            let socket = !l.loose && star.is_some_and(|s| s.contains(&l.key));
            let (loss, code, text) = if socket {
                let text = "it is a socket, which star can't store.  The program that uses it \
                            normally makes a new one when it starts";
                (!dev, Code::NotInSet, text)
            } else if damaged {
                let text = "it is listed, and wasn't found before the damage";
                (true, Code::AfterDamage, text)
            } else if l.loose {
                let text = "part of a name with a newline in it, which Mondo can't back up";
                (true, Code::NewlineName, text)
            } else if dev {
                let text = match star {
                    None => "a device that was gone when Mondo came to it",
                    Some(_) => {
                        "a device that was gone when Mondo came to it, or a socket, which star \
                         can't store"
                    }
                };
                (false, Code::DeviceGone, text)
            } else if star.is_some() {
                // Nothing in the backup has the file's type.
                let text = "it is listed, and isn't in the set: it was gone or unreadable when \
                            Mondo came to it, or it is a socket, which star can't store";
                (true, Code::NotInSet, text)
            } else {
                let text = "it is listed, and isn't in the set: gone or unreadable at the time";
                (true, Code::NotInSet, text)
            };
            (loss, Item::about(code, &l.key, text))
        })
    }
}

fn key(name: &[u8]) -> Vec<u8> {
    RelPath::clean(name).map_or_else(|_| name.to_vec(), |p| p.bytes().to_vec())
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
