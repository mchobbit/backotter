//! `bko-mondo check`: everything `unpack` would read, read and compared
//! with itself, and nothing written.

use crate::codec::Tools;
use crate::entry::{Entry, Kind, RelPath, no_slash};
use crate::links::Links;
use crate::lists::{AclList, ListError, XattrList, unread};
use crate::media::{Format, Media, Place, SetFile};
use crate::progress::Progress;
use crate::report::{Code, Item, Report};
use crate::set::{DataError, NullSink, SetDamage, SetEnd, SetReader, SinkError, Step};
use crate::slices::{self, BigFile};
use std::collections::HashSet;

/// Reads every set, list and slice of MEDIA.  What is damaged is on the
/// report under the codes `unpack` would give it.
pub fn run(media: &Media, tools: &Tools, progress: &mut Progress) -> Report {
    let mut r = Report::default();
    known(media, &mut r);
    let mut done = 0u64;
    for s in &media.sets {
        progress.at(&format!("file set {}", s.number), done, true);
        set(media, s, tools, &mut r, &mut |at| {
            progress.at(
                &format!("file set {}", s.number),
                done.saturating_add(at),
                false,
            );
        });
        done = done.saturating_add(s.size);
    }
    for b in &media.bigs {
        progress.at(&format!("big file {}", b.number), done, true);
        big(media, b, tools, &mut r);
        let parts = b.parts.iter().map(|p| p.size);
        done = parts.fold(done, u64::saturating_add);
    }
    progress.at("attribute lists", done, true);
    for s in &media.sets {
        let (x, a) = (s.xattrs.as_ref(), s.acls.as_ref());
        lists(media, x, a, Some(s.number), &mut r);
    }
    let (x, a) = (media.big_xattrs.as_ref(), media.big_acls.as_ref());
    lists(media, x, a, None, &mut r);
    no_checksum(media, &mut r);
    r
}

/// Where damage can't be seen, said once for the whole run: neither "no
/// damage found" nor "restored" can mean more than the backup can show.
pub fn no_checksum(media: &Media, report: &mut Report) {
    let c = report.counts;
    let mut parts = Vec::new();
    if c.unsummed > 0 {
        parts.push(format!(
            "the data of {} files ({} bytes), stored as they are",
            c.unsummed, c.unsummed_bytes
        ));
    }
    // tar's headers have a sum; afio's and slice 0 haven't.
    let bare = |s: &SetFile| s.format == Format::Afio;
    if media.sets.iter().any(bare) || media.bigs.iter().any(|b| !b.info.is_image()) {
        parts.push("the names, owners, modes and times".into());
    }
    if !parts.is_empty() {
        let text = format!(
            "the backup has no checksum for {}: damage there can't be seen",
            parts.join(", nor for ")
        );
        report.note(Item::general(Code::NoChecksum, text));
    }
}

/// What the media themselves say isn't there: all that can be told before
/// the sets are read, so a dry run says it too.
pub fn known(media: &Media, report: &mut Report) {
    for n in &media.notes {
        report.note(n.clone());
    }
    for name in &media.missing_bigs {
        let text = "it was gone or unreadable when Mondo came to it";
        report.incomplete(Item::about(Code::BigFileMissing, no_slash(name), text));
    }
    for b in media.bigs.iter().filter(|b| b.info.is_image()) {
        let text = "a partition image: bko-mondo never writes to a device";
        let path = no_slash(&b.info.name);
        report.incomplete(Item::about(Code::PartitionImage, path, text));
    }
    if media.sets.iter().any(|s| s.format == Format::Star) {
        let text = "a star set doesn't say how many names a file had: hard links whose names \
                    are in different sets come back as separate files, and can't be listed";
        report.note(Item::general(Code::SplitLink, text));
    }
    known_lists(media, report);
}

/// Attribute lists that should be there.  The xattr lists have the ACLs too
/// (`system.posix_acl_*`), so an ACL list counts only where there should be
/// no xattr lists.
fn known_lists(media: &Media, report: &mut Report) {
    let any = |has: fn(&SetFile) -> bool| media.sets.iter().any(has);
    let xattrs = any(|s| s.xattrs.is_some()) || media.big_xattrs.is_some();
    let acls = any(|s| s.acls.is_some()) || media.big_acls.is_some();
    let made = &media.records;
    if !xattrs && !acls {
        if made.xattr || made.acl {
            let text = "the backup was made with attribute lists, and none is on the media: \
                        xattrs, ACLs, capabilities and SELinux labels are missing";
            report.incomplete(Item::general(Code::ListDamaged, text));
        } else {
            let text = "the backup was made without Mondo's -z: it has no lists of xattrs, \
                        ACLs, file capabilities or SELinux labels";
            report.note(Item::general(Code::Records, text));
        }
        return;
    }
    if !xattrs && !made.xattr {
        // -z makes each kind only where the source had the program for it.
        let text = "the backup was made with lists of ACLs only: it has no lists of xattrs, file \
                    capabilities or SELinux labels";
        report.note(Item::general(Code::Records, text));
    }
    let (what, x) = if xattrs || made.xattr {
        ("xattr", true)
    } else {
        ("ACL", false)
    };
    let missing = |xattrs: Option<&Place>, acls: Option<&Place>| {
        if x { xattrs.is_none() } else { acls.is_none() }
    };
    for s in &media.sets {
        if missing(s.xattrs.as_ref(), s.acls.as_ref()) {
            let text =
                format!("the set's {what} list is missing, and the backup was made with them");
            report.incomplete(Item::general(Code::ListDamaged, text).in_set(s.number));
        }
    }
    if missing(media.big_xattrs.as_ref(), media.big_acls.as_ref())
        && media.bigs.iter().any(|b| !b.info.is_image())
    {
        let text =
            format!("the big files' {what} list is missing, and the backup was made with them");
        report.incomplete(Item::general(Code::ListDamaged, text));
    }
}

fn set(media: &Media, s: &SetFile, tools: &Tools, r: &mut Report, at: &mut dyn FnMut(u64)) {
    let n = s.number;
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
        .and_then(|mut reader| members(&mut *reader, n, listing.as_mut(), r, at));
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
    for (is_loss, item) in listing.iter().flat_map(|l| l.unseen(damaged)) {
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
                if let Some(why) = lost(&e, &mut links) {
                    r.incomplete(Item::about(Code::LinkTarget, e.path.bytes(), why).in_set(n));
                    continue;
                }
                count(&e, r);
                match &e.kind {
                    Kind::File => {
                        let bad = !file(reader, &e, n, r);
                        // Past the report's limit its links aren't listed
                        // either, so it needn't grow.
                        if bad && r.incomplete_list().unlisted() == 0 {
                            damaged.extend(e.file);
                        }
                    }
                    Kind::HardLink { to } => {
                        if e.file.is_some_and(|f| damaged.contains(&f)) {
                            let item = Item::same_file(Code::DataDamaged, &e.path, to);
                            r.incomplete(item.in_set(n));
                        }
                    }
                    _ => {}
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
fn file(reader: &mut dyn SetReader, e: &Entry, n: u32, r: &mut Report) -> bool {
    let mut sink = NullSink::default();
    let path = e.path.bytes();
    let end = reader.data(&mut sink);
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

fn big(media: &Media, b: &BigFile, tools: &Tools, r: &mut Report) {
    let path = no_slash(&b.info.name);
    if !b.info.is_image() {
        if let Err(e) = RelPath::clean(&b.info.name) {
            r.incomplete(Item::about(Code::BadName, path, e));
        }
    }
    if b.info.mode >> 12 == 0o04 {
        r.counts.dirs += 1;
        return;
    }
    r.counts.big_files += 1;
    let mut sink = NullSink::default();
    match slices::copy(media, b, tools, &mut sink) {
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
    /// Sorted: the line as a path below the root, the line itself where it
    /// can't be one, and whether the set has it.
    lines: Vec<(Vec<u8>, Line)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Line {
    Path,
    /// Without a slash at its start, as every path of Mondo's own has.
    Loose,
    Seen,
}

impl Listing {
    pub fn new(names: Vec<Vec<u8>>) -> Self {
        let line = |l: Vec<u8>| {
            let kind = if l.starts_with(b"/") {
                Line::Path
            } else {
                Line::Loose
            };
            (key(&l), kind)
        };
        let mut lines: Vec<_> = names.into_iter().map(line).collect();
        lines.sort_unstable();
        lines.dedup_by(|a, b| a.0 == b.0);
        Self { lines }
    }

    fn find(&self, name: &[u8]) -> Option<usize> {
        let key = key(name);
        self.lines.binary_search_by(|(l, _)| l.cmp(&key)).ok()
    }

    /// The set has NAME.
    pub fn see(&mut self, name: &[u8]) {
        if let Some(i) = self.find(name) {
            self.lines[i].1 = Line::Seen;
        }
    }

    /// What the set hasn't, for the report; true: it is a loss.  DAMAGED:
    /// the set couldn't be read to its end.
    pub fn unseen(&self, damaged: bool) -> impl Iterator<Item = (bool, Item)> + '_ {
        self.lines
            .iter()
            .filter(|(_, l)| *l != Line::Seen)
            .map(move |(name, l)| {
                let (loss, code, text) = if damaged {
                    let text = "it is listed, and wasn't found before the damage";
                    (true, Code::AfterDamage, text)
                } else if *l == Line::Loose {
                    let text = "part of a name with a newline in it, which Mondo can't back up";
                    (true, Code::NewlineName, text)
                } else if name.starts_with(b"dev/") {
                    let text = "a device that was gone when Mondo came to it";
                    (false, Code::DeviceGone, text)
                } else {
                    let text = "it is listed, and isn't in the set: gone or unreadable at the time";
                    (true, Code::NotInSet, text)
                };
                (loss, Item::about(code, name, text))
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
