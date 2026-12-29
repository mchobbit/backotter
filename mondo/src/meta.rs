//! Metadata that has to wait: attributes from Mondo's lists, ACLs by name
//! (the restored system's passwd has to be there first), default ACLs (a
//! file made after one would inherit it) and directories' times (every file
//! made in one changes them).

use crate::acl::{self, AclError};
use crate::entry::{AclEntry, RelPath, Time, Xattr, no_slash, show};
use crate::ids::Ids;
use crate::links::{Acls, Links};
use crate::lists::{AclBlock, AclList, ListError, XattrBlock, XattrList, unread};
use crate::media::{Media, Place};
use crate::report::{Code, Item, Report};
use crate::sys;
use crate::target::Target;
use crate::write::{Stopped, times_kept, unless_fatal, unless_full};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, Metadata};
use std::io::{self, BufRead};
use std::os::unix::fs::MetadataExt as _;
use std::rc::Rc;

/// The most memory `Later` takes, about four million directories.  What
/// doesn't fit is reported, each path, where the backup loses by it.
pub const LATER_MAX: usize = 512 << 20;

/// The most that `Later::missing` takes beside that, over a hundred thousand paths.
const MISSING_MAX: usize = 16 << 20;

/// About what one entry of `Later`'s maps and sets takes, without its path's
/// bytes.
const ENTRY_COST: usize = 96;

/// What waits for the run's end, and what later entries and the lists have to
/// know of what came before.
#[derive(Debug, Default)]
pub struct Later {
    /// A directory's atime and mtime.
    dirs: BTreeMap<RelPath, (Time, Time)>,
    /// Directories made for what is in them and not (yet) in the backup.
    made: BTreeSet<RelPath>,
    /// Paths that came more than once: the set the last one is from, `None`
    /// for the big files.
    replaced: BTreeMap<RelPath, Option<u32>>,
    /// Paths that a set should have had and hasn't, which is on the report.
    missing: BTreeSet<RelPath>,
    /// The files' names, and star's ACLs.
    links: Links,
    /// Of all but `links` and `missing`.
    cost: usize,
    missing_cost: usize,
}

impl Later {
    /// How much more it may take.
    fn room(&self) -> usize {
        LATER_MAX.saturating_sub(self.cost + self.links.cost())
    }

    /// Takes the room for an entry with PATH.  False, and none taken, when
    /// there isn't enough.
    fn reserve(&mut self, path: &RelPath) -> bool {
        let cost = path.bytes().len() + ENTRY_COST;
        let fits = cost <= self.room();
        if fits {
            self.cost += cost;
        }
        fits
    }

    /// A directory's atime and mtime.  False when it no longer fits.
    #[must_use]
    pub fn dir(&mut self, path: RelPath, atime: Time, mtime: Time) -> bool {
        let fits = self.dirs.contains_key(&path) || self.reserve(&path);
        if fits {
            self.dirs.insert(path, (atime, mtime));
        }
        fits
    }

    /// star's ACLs for PATH, or none.  False when they no longer fit.
    #[must_use]
    pub fn acls(&mut self, path: &RelPath, acls: Acls) -> bool {
        self.links.acls(path, acls, self.room())
    }

    /// PATH was made without the backup's metadata.  What doesn't fit goes
    /// unnoted: it's no loss of the backup's.
    pub fn parent_made(&mut self, path: RelPath) {
        if self.reserve(&path) {
            self.made.insert(path);
        }
    }

    /// PATH is now SET's: the lists of the sets before it are about another
    /// object.  False when it no longer fits.
    #[must_use]
    pub fn replaced(&mut self, path: &RelPath, set: Option<u32>) -> bool {
        let fits = self.replaced.contains_key(path) || self.reserve(path);
        if fits {
            self.replaced.insert(path.clone(), set);
        }
        fits
    }

    /// PATH is on the report as one that wasn't in its set.  What doesn't fit
    /// goes unnoted: then its attributes get a line of their own.  It takes no
    /// room from what is restored.
    pub fn missing(&mut self, path: RelPath) {
        let cost = self.missing_cost + path.bytes().len() + ENTRY_COST;
        if cost <= MISSING_MAX && self.missing.insert(path) {
            self.missing_cost = cost;
        }
    }

    /// Whether PATH in SET's lists is an object a later one replaced.
    fn is_gone(&self, path: &RelPath, set: Option<u32>) -> bool {
        self.replaced.get(path).is_some_and(|&last| last != set)
    }

    /// Drops what waits for PATH: another object takes its place, or the
    /// backup has the directory after all.  A file's ACLs still wait under
    /// its other names.
    pub fn forget(&mut self, path: &RelPath) {
        self.dirs.remove(path);
        self.made.remove(path);
        self.links.forget(path);
    }

    /// The names that later ones can be linked to.
    pub fn links(&self) -> &Links {
        &self.links
    }

    /// As `links`, for all that needs no room.
    pub fn links_mut(&mut self) -> &mut Links {
        &mut self.links
    }

    /// PATH was just made as FILE.
    pub fn is_now(&mut self, path: &RelPath, file: Option<u64>) {
        self.links.made(path, file, self.room());
    }

    /// PATH was just made as another name of TO.  False if that can't be
    /// remembered for an ACL that waits.
    #[must_use]
    pub fn linked(&mut self, path: &RelPath, to: &RelPath) -> bool {
        self.links.linked(path, to, self.room())
    }
}

/// The restored system's users and groups.  Read when they are first asked
/// for, since the backup's own files must be there by then, and once.
#[derive(Debug, Default)]
pub struct Names(Option<Ids>);

impl Names {
    fn get(&mut self, target: &mut Target, report: &mut Report) -> &Ids {
        // autoreviewed: original kept
        self.0.get_or_insert_with(|| {
            let ids = Ids::read(target);
            if let Some(e) = &ids.unread {
                // No loss by itself: an ACL that needs one says so.
                let text = format!("names in ACL lists can't be looked up: {e}");
                report.note(Item::general(Code::UnknownName, text));
            }
            ids
        })
    }
}

/// One set's (or the big files') attribute lists: xattrs first, then the
/// ACLs the xattr list didn't have.  `report.set` says whose they are.
///
/// # Errors
///
/// The run can't go on.
pub fn lists(
    target: &mut Target,
    media: &Media,
    xattrs: Option<&Place>,
    acls: Option<&Place>,
    later: &Later,
    names: &mut Names,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    if let Some(r) = open_list("xattr", media, xattrs, report) {
        let mut list = XattrList::new(r);
        while let Some(b) = next_usable("xattr", || list.block(), report) {
            xattr_block(target, &b, later, report)?;
        }
    }
    if let Some(r) = open_list("ACL", media, acls, report) {
        let mut list = AclList::new(r);
        let mut said = Said::new();
        while let Some(b) = next_usable("ACL", || list.block(), report) {
            let ids = names.get(target, report);
            acl_block(target, ids, &b, later, &mut said, report)?;
        }
    }
    Ok(())
}

/// The list at PLACE.  `None`: there is none, or it can't be opened, which is
/// then on the report.  WHAT is `xattr` or `ACL`.
fn open_list(
    what: &str,
    media: &Media,
    place: Option<&Place>,
    report: &mut Report,
) -> Option<impl BufRead + use<>> {
    // autorewritten
    media
        .list(place?)
        .inspect_err(|e| report.incomplete(unread(what, e)))
        .ok()
}

/// What BLOCK, a list's own `block`, gives next.  Damaged ones are reported and
/// passed over.  `None` at the list's end, or where it can't be read any further.
fn next_usable<B>(
    what: &str,
    mut block: impl FnMut() -> Result<Option<B>, ListError>,
    report: &mut Report,
) -> Option<B> {
    // autorewritten
    loop {
        let e = match block() {
            Ok(b) => return b,
            Err(e) => e,
        };
        let is_end = matches!(e, ListError::End(_));
        report.incomplete(e.item(what));
        if is_end {
            return None;
        }
    }
}

/// An object of the target a list names.
struct Found<'p> {
    dir: Rc<File>,
    name: &'p [u8],
    is: Metadata,
}

/// `None`: it isn't there or can't be looked at, which is on the report unless
/// ASIDE.  For a path that LATER knows as missing one line is enough, and the
/// report has it already.
fn find<'p>(
    target: &mut Target,
    path: &'p RelPath,
    later: &Later,
    aside: bool,
    report: &mut Report,
) -> Result<Option<Found<'p>>, Stopped> {
    // autorewritten
    let found = target.parent(path).and_then(|(dir, name)| {
        let is = sys::open_path(&dir, name)?.metadata()?;
        Ok(Found { dir, name, is })
    });
    let e = match found {
        Ok(found) => return Ok(Some(found)),
        Err(e) => unless_fatal(target, path, "looking at it", e)?,
    };
    let known = e.kind() == io::ErrorKind::NotFound && later.missing.contains(path);
    if aside || known {
        return Ok(None);
    }
    let text = format!("the backup has attributes for it, but it wasn't restored: {e}");
    if path.bytes().starts_with(b"dev/") {
        report.note(Item::about(Code::DeviceGone, path.bytes(), text));
    } else {
        report.incomplete(Item::about(Code::NoSuchPath, path.bytes(), text));
    }
    Ok(None)
}

/// PATH as a list has it.  `None`: it can't be one, and an item says why.
fn clean(path: &[u8], report: &mut Report) -> Option<RelPath> {
    RelPath::clean(path)
        .inspect_err(|e| report.incomplete(Item::about(Code::BadName, no_slash(path), e)))
        .ok()
}

/// The attributes a list has for one path.
fn xattr_block(
    target: &mut Target,
    b: &XattrBlock,
    later: &Later,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autoreviewed: original kept
    let Some(path) = clean(&b.path, report) else {
        return Ok(());
    };
    if later.is_gone(&path, report.set) {
        return Ok(());
    }
    let Some(at) = find(target, &path, later, b.attrs.is_empty(), report)? else {
        return Ok(());
    };
    remove_cut_names(target, &path, &at, &b.attrs, report)?;
    let on_xfs = target.mounts[target.mount_of(&path)].fstype == "xfs";
    for (attr, value) in &b.attrs {
        if [acl::ACCESS, acl::DEFAULT].contains(&attr.as_slice()) {
            set_acl(target, &path, &at, attr, value, report)?;
        } else if on_xfs && is_set_already(attr, &b.attrs) && has_acl(&at, attr) {
            report.counts.xattrs += 1;
        } else {
            set_attr(target, &path, &at, attr, value, report)?;
        }
    }
    Ok(())
}

/// On XFS: whether ATTR is a file's ACL in XFS's own form, which its other form
/// in the same list, ATTRS, has set.  Where that had to follow the mode, this
/// one would undo it: XFS takes it as it is and leaves the mode alone.
fn is_set_already(attr: &[u8], attrs: &[Xattr]) -> bool {
    attr == acl::XFS[0] && attrs.iter().any(|(a, _)| a == acl::ACCESS)
}

fn set_attr(
    target: &Target,
    path: &RelPath,
    at: &Found<'_>,
    attr: &[u8],
    value: &[u8],
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    match sys::set_xattr(&at.dir, at.name, attr, value) {
        Ok(()) => report.counts.xattrs += 1,
        Err(e) => attr_failed(target, path, "setting an attribute", e, &show(attr), report)?,
    }
    Ok(())
}

/// star can't tell `a=b` with the value `c` from `a` with `b=c`.  Where the
/// list, ATTRS, has the first and star gave the second, star's goes.
fn remove_cut_names(
    target: &Target,
    path: &RelPath,
    at: &Found<'_>,
    attrs: &[Xattr],
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    // Hardly any list has a name with a `=`: the other files needn't be asked
    // for theirs.
    if !attrs.iter().any(|(a, _)| a.contains(&b'=')) {
        return Ok(());
    }
    let has = match sys::list_xattrs(&at.dir, at.name) {
        Ok(names) => names,
        Err(e) => {
            let what = "those it has already can't be listed";
            return attr_failed(target, path, "listing its attributes", e, what, report);
        }
    };
    for cut in cut_of(attrs, has) {
        if let Err(e) = sys::remove_xattr(&at.dir, at.name, &cut) {
            let what = format!("{}, which it didn't have, can't be removed", show(&cut));
            attr_failed(target, path, "removing an attribute", e, &what, report)?;
        }
    }
    Ok(())
}

/// Those of the names in HAS that aren't listed and are a listed one up to
/// a `=` in it.  Sorted, since a hostile list has a great many `=`: one
/// lookup for each name the file has, and none for each `=`.
fn cut_of(attrs: &[Xattr], mut has: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let listed: BTreeSet<&[u8]> = attrs.iter().map(|(a, _)| a.as_slice()).collect();
    has.retain(|name| {
        let start = [name, &b"="[..]].concat();
        // Those that begin with START stand together, right where it would.
        let next = listed.range(start.as_slice()..).next();
        !listed.contains(name.as_slice()) && next.is_some_and(|n| n.starts_with(&start))
    });
    has
}

/// DOING something to PATH's attributes gave E.  That ends the run where
/// nothing more can be written; elsewhere it's on the report, after WHAT.
fn attr_failed(
    target: &Target,
    path: &RelPath,
    doing: &str,
    e: io::Error,
    what: &str,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    let e = unless_full(target, path, doing, e)?;
    let text = format!("{what}: {e}");
    report.incomplete(Item::about(Code::Xattr, path.bytes(), text));
    Ok(())
}

/// An error counts as no: setting the ACL then says what is wrong.
fn has_acl(at: &Found<'_>, attr: &[u8]) -> bool {
    matches!(sys::get_xattr(&at.dir, at.name, attr), Ok(Some(_)))
}

/// An ACL in the kernel's form.  An access ACL changes the mode, so that is
/// put back.  The two differ where one was changed between Mondo's list and
/// its archive; then the ACL's own entries follow the mode, and it isn't the
/// one listed any more: true, and it's on the report.
fn set_acl(
    target: &Target,
    path: &RelPath,
    at: &Found<'_>,
    attr: &[u8],
    value: &[u8],
    report: &mut Report,
) -> Result<bool, Stopped> {
    // autorewritten
    if let Err(e) = sys::set_xattr(&at.dir, at.name, attr, value) {
        let e = unless_full(target, path, "setting its ACL", e)?;
        let text = format!("{}: {e}", show(attr));
        report.incomplete(Item::about(Code::Acl, path.bytes(), text));
        return Ok(false);
    }
    let by_acl = match put_mode_back(at) {
        Ok(mode) => mode,
        Err(e) => {
            let e = unless_fatal(target, path, "setting its mode", e)?;
            let text = format!("changed by its ACL and can't be put back: {e}");
            report.incomplete(Item::about(Code::Mode, path.bytes(), text));
            return Ok(false);
        }
    };
    let archived = mode_of(&at.is);
    // Setuid and the like aren't the ACL's.
    let changed = (by_acl ^ archived) & 0o777 != 0;
    if changed {
        let text = format!(
            "the listed ACL gives it the mode {by_acl:04o}, and the archive has {archived:04o}: \
             the mode was kept, and the ACL changed to match it"
        );
        report.incomplete(Item::about(Code::Acl, path.bytes(), text));
    } else {
        report.counts.acls += 1;
    }
    Ok(changed)
}

/// Gives AT the mode again that it was found with, and returns the one its
/// new ACL had given it.
fn put_mode_back(at: &Found<'_>) -> io::Result<u32> {
    let now = sys::open_path(&at.dir, at.name)?.metadata()?;
    let (by_acl, archived) = (mode_of(&now), mode_of(&at.is));
    // chmod would follow a link.
    if by_acl != archived && !now.is_symlink() {
        sys::chmod(&at.dir, at.name, archived)?;
    }
    Ok(by_acl)
}

fn mode_of(m: &Metadata) -> u32 {
    m.mode() & 0o7777
}

/// Where an ACL of the list at hand couldn't be set as it is, by device,
/// inode and attribute, and the name that was said of: the file's other names
/// find an ACL there already.
type Said = HashMap<(u64, u64, &'static [u8]), RelPath>;

/// The ACLs a list has for one path, and a look at the owners it names.
fn acl_block(
    target: &mut Target,
    ids: &Ids,
    b: &AclBlock,
    later: &Later,
    said: &mut Said,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    let Some(path) = clean(&b.path, report) else {
        return Ok(());
    };
    if later.is_gone(&path, report.set) {
        return Ok(());
    }
    // The list has nearly every file: one with nothing but its mode and
    // owner loses nothing here when it isn't there.
    let nothing = acl::is_minimal(&b.access) && b.default.is_empty();
    let Some(at) = find(target, &path, later, nothing, report)? else {
        return Ok(());
    };
    compare_owners(ids, b, &path, &at, report);
    named_acls(target, ids, &path, &at, &b.access, &b.default, said, report)
}

/// Notes the owner and the group that have another number here than PATH's.
fn compare_owners(ids: &Ids, b: &AclBlock, path: &RelPath, at: &Found<'_>, report: &mut Report) {
    // autorewritten
    for (what, name, listed, is) in [
        ("owner", &b.owner, ids.user(&b.owner), at.is.uid()),
        ("group", &b.group, ids.group(&b.group), at.is.gid()),
    ] {
        if let Some(n) = listed.filter(|&n| n != is) {
            let text = format!(
                "the ACL list names the {what} {}, which is {n} here, and it has {is}: \
                 names are never used for owners",
                show(name)
            );
            report.note(Item::about(Code::OwnerNameDiffers, path.bytes(), text));
        }
    }
}

/// ACLs by name, each only where the xattr list hasn't given one: that has
/// the numbers.
#[allow(clippy::too_many_arguments)]
fn named_acls(
    target: &Target,
    ids: &Ids,
    path: &RelPath,
    at: &Found<'_>,
    access: &[AclEntry],
    default: &[AclEntry],
    said: &mut Said,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    for (attr, entries, nothing) in [
        (acl::ACCESS, access, acl::is_minimal(access)),
        (acl::DEFAULT, default, default.is_empty()),
    ] {
        if nothing {
            continue;
        }
        let object = (at.is.dev(), at.is.ino(), attr);
        if has_acl(at, attr) {
            if let Some(first) = said.get(&object).filter(|&first| first != path) {
                report.incomplete(Item::same_file(Code::Acl, path, first));
            }
            continue;
        }
        let value = match acl::to_kernel(entries, ids) {
            Ok(value) => value,
            Err(e) => {
                report.incomplete(acl_not_set(path, e, ids));
                continue;
            }
        };
        for (name, id) in acl::hinted(entries, ids) {
            let text = format!(
                "the restored system has no {}, which its ACL names; star's number for it, \
                 {id}, was used",
                show(name)
            );
            report.note(Item::about(Code::UnknownName, path.bytes(), text));
        }
        let changed = set_acl(target, path, at, attr, &value, report)?;
        // Past the report's limit the other names aren't listed
        // either, so it needn't grow.
        if changed && at.is.nlink() > 1 && report.incomplete_list().unlisted() == 0 {
            said.insert(object, path.clone());
        }
    }
    Ok(())
}

/// Why PATH's ACL wasn't set: E is what `to_kernel` gave with IDS.
fn acl_not_set(path: &RelPath, e: AclError, ids: &Ids) -> Item {
    // autorewritten
    let (code, why) = match e {
        AclError::Invalid(text) => (Code::Acl, text),
        AclError::Unknown(names) => {
            let some: Vec<String> = names.iter().take(8).map(|n| show(n)).collect();
            let more = if names.len() > 8 { " and others" } else { "" };
            let names = format!("{}{more}", some.join(", "));
            let why = match &ids.unread {
                Some(e) => format!("no number for {names} ({e})"),
                None => format!("the restored system has no {names}"),
            };
            (Code::UnknownName, why)
        }
    };
    Item::about(code, path.bytes(), format!("its ACL wasn't set: {why}"))
}

/// star's ACLs, then every directory's times, the deepest first.
///
/// # Errors
///
/// The run can't go on.
pub fn finish(
    target: &mut Target,
    later: &Later,
    names: &mut Names,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    for (acls, mut paths) in later.links.waiting() {
        let Some(path) = paths.next() else {
            continue;
        };
        let Some(at) = find(target, path, later, false, report)? else {
            continue;
        };
        let before = report.incomplete_list().items().len();
        stars_acls(target, path, &at, acls, names, report)?;
        let codes = report.codes_since(before);
        if !codes.is_empty() {
            other_names(target, path, paths, &at, &codes, report);
        }
    }
    for path in &later.made {
        let text = "not in the backup, made for what is in it, with root as its owner";
        report.note(Item::about(Code::ParentMade, path.bytes(), text));
    }
    // A directory sorts before what is in it, and the root before all.
    for (path, &(atime, mtime)) in later.dirs.iter().rev() {
        dir_times(target, path, atime, mtime, report)?;
    }
    Ok(())
}

/// What star had of PATH's ACLs, as attributes and by name.  One from Mondo's
/// lists is there already, and wins.
fn stars_acls(
    target: &mut Target,
    path: &RelPath,
    at: &Found<'_>,
    acls: &Acls,
    names: &mut Names,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autorewritten
    for (attr, value) in &acls.values {
        if has_acl(at, attr) {
            continue;
        }
        if acl::XFS.contains(&attr.as_slice()) {
            // The mode is as the source had it with this ACL.
            set_attr(target, path, at, attr, value, report)?;
        } else {
            set_acl(target, path, at, attr, value, report)?;
        }
    }
    let (access, default) = (&acls.access, &acls.default);
    if access.is_empty() && default.is_empty() {
        return Ok(()); // the restored system's names aren't needed for it
    }
    let ids = names.get(target, report);
    // Each object comes once here, with all its names.
    let mut said = Said::new();
    named_acls(target, ids, path, at, access, default, &mut said, report)
}

/// CODES have just been reported of PATH.  The same goes for each of OTHERS,
/// the file's other names, that still is one.
fn other_names<'p>(
    target: &mut Target,
    path: &RelPath,
    others: impl Iterator<Item = &'p RelPath>,
    at: &Found<'_>,
    codes: &[Code],
    report: &mut Report,
) {
    // autorewritten
    for other in others {
        let is = target
            .parent(other)
            .and_then(|(dir, name)| sys::open_path(&dir, name)?.metadata());
        if is.is_ok_and(|m| (m.dev(), m.ino()) == (at.is.dev(), at.is.ino())) {
            for &code in codes {
                report.incomplete(Item::same_file(code, other, path));
            }
        }
    }
}

/// PATH's times, if it's still a directory.
fn dir_times(
    target: &mut Target,
    path: &RelPath,
    atime: Time,
    mtime: Time,
    report: &mut Report,
) -> Result<(), Stopped> {
    // autoreviewed: original kept
    let done = target.parent(path).and_then(|(dir, name)| {
        let itself = sys::open_path(&dir, name)?;
        if !itself.metadata()?.is_dir() {
            return Err(io::Error::from_raw_os_error(sys::ENOTDIR));
        }
        sys::set_times(&dir, name, atime, mtime)?;
        itself.metadata()
    });
    match done {
        Ok(got) => times_kept(target, path, mtime, &got, report),
        Err(e) => {
            let e = unless_fatal(target, path, "setting its times", e)?;
            let text = format!("can't be set: {e}");
            report.incomplete(Item::about(Code::Times, path.bytes(), text));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acl::tests::acl;
    use crate::sys::testing::assert_linear;
    use crate::target::testing::{as_root, rel, target};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    impl Later {
        /// No room for anything from here on.
        pub(crate) fn fill_up(&mut self) {
            self.cost = LATER_MAX;
        }
    }

    #[test]
    fn what_no_longer_fits_is_said_so_not_dropped() {
        let mut l = Later {
            cost: LATER_MAX - 100,
            ..Later::default()
        };
        let p = |s: &[u8]| RelPath::clean(s).unwrap();
        assert!(l.dir(p(b"a"), Time::default(), Time::default()));
        assert!(!l.dir(p(b"b"), Time::default(), Time::default()));
        let acls = Acls {
            default: acl("u::7,g::0,o::0"),
            ..Acls::default()
        };
        assert!(!l.acls(&p(b"c"), acls));
        assert_eq!((l.dirs.len(), l.links.waiting().count()), (1, 0));
        // The same directory again takes no more.
        assert!(l.dir(p(b"a"), Time::default(), Time::default()));
    }

    /// Millions of paths that a damaged set hasn't leave the room for the rest.
    #[test]
    fn missing_paths_take_no_room_from_what_is_restored() {
        let mut l = Later::default();
        l.missing(rel("a"));
        l.missing(rel("a"));
        assert_eq!((l.missing_cost, l.room()), (97, LATER_MAX));
        l.missing_cost = MISSING_MAX - 100;
        l.missing(rel("much/too/long"));
        l.missing(rel("b"));
        l.missing(rel("c"));
        assert_eq!(l.missing, [rel("a"), rel("b")].into());
        assert_eq!(l.room(), LATER_MAX);
        // Those that fit no more take nothing from the others, nor the other way round.
        assert!(l.dir(rel("d"), Time::default(), Time::default()));
        l.missing_cost = 0;
        l.fill_up();
        l.missing(rel("c"));
        assert!(l.missing.contains(&rel("c")));
    }

    fn codes(r: &Report) -> (Vec<Code>, Vec<Code>) {
        let list = |l: &[Item]| l.iter().map(|i| i.code).collect();
        (
            list(r.incomplete_list().items()),
            list(r.note_list().items()),
        )
    }

    fn acls(path: &str, access: &str, default: &str) -> AclBlock {
        let list = |t: &str| if t.is_empty() { vec![] } else { acl(t) };
        AclBlock {
            path: path.as_bytes().to_vec(),
            owner: b"root".to_vec(),
            group: b"root".to_vec(),
            access: list(access),
            default: list(default),
        }
    }

    #[test]
    fn xfss_own_form_of_an_acl_does_not_undo_the_other() {
        let all = |names: &[&[u8]]| -> Vec<Xattr> {
            names.iter().map(|n| (n.to_vec(), Vec::new())).collect()
        };
        let [file, dir] = acl::XFS;
        let both = all(&[file, dir, acl::ACCESS, acl::DEFAULT]);
        assert!(is_set_already(file, &both));
        assert!(!is_set_already(dir, &both) && !is_set_already(b"user.a", &both));
        assert!(!is_set_already(file, &all(&[file, acl::DEFAULT])));
    }

    fn one_acl(target: &mut Target, ids: &Ids, b: &AclBlock, r: &mut Report) {
        acl_block(target, ids, b, &Later::default(), &mut Said::new(), r).unwrap();
    }

    #[test]
    fn acls_go_by_the_restored_systems_names_and_leave_the_mode() {
        let name = "meta::tests::acls_go_by_the_restored_systems_names_and_leave_the_mode";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = target(&t);
        let top = target.path.clone();
        fs::create_dir(top.join("etc")).unwrap();
        fs::write(top.join("etc/passwd"), "root:x:0:0\ndaemon:x:4242:1\n").unwrap();
        fs::write(top.join("etc/group"), "root:x:0:\n").unwrap();
        for n in ["f", "g", "h", "numbers"] {
            fs::write(top.join(n), b"").unwrap();
            let mode = fs::Permissions::from_mode(0o4640);
            fs::set_permissions(top.join(n), mode).unwrap();
        }
        fs::create_dir(top.join("d")).unwrap();
        let mut r = Report::default();
        let ids = Ids::read(&mut target);
        let get = |n: &str, a: &[u8]| {
            let dir = File::open(&top).unwrap();
            sys::get_xattr(&dir, n.as_bytes(), a).unwrap()
        };

        let mode = || fs::metadata(top.join("f")).unwrap().mode() & 0o7777;
        let b = acls("/f", "u::6,u:daemon:7,g::4,m::4,o::0", "");
        one_acl(&mut target, &ids, &b, &mut r);
        let v = get("f", acl::ACCESS).unwrap();
        assert_eq!(&v[12..20], [2, 0, 7, 0, 0x92, 0x10, 0, 0]);
        assert_eq!((mode(), codes(&r)), (0o4640, (vec![], vec![])));

        // The mask of the list is wider than the mode's group bits: the
        // mode is the archive's, and that this changes the ACL is a loss.
        let b = acls("/f", "u::6,u:7:7,g::4,m::7,o::0", "");
        let v = acl::to_kernel(&b.access, &ids).unwrap();
        let mut both = Report::default();
        let b = XattrBlock {
            path: b"f".to_vec(),
            attrs: vec![(acl::ACCESS.to_vec(), v.clone())],
        };
        xattr_block(&mut target, &b, &Later::default(), &mut both).unwrap();
        assert_ne!(get("f", acl::ACCESS).unwrap(), v);
        assert_eq!((mode(), codes(&both).0), (0o4640, vec![Code::Acl]));
        assert_eq!(both.counts.acls, 0);
        let text = &both.incomplete_list().items()[0].text;
        assert!(text.contains("4670") && text.contains("4640"), "{text}");

        // Three entries say something in a default ACL.
        let b = acls("d", "u::7,g::5,o::5", "u::7,g::0,o::0");
        one_acl(&mut target, &ids, &b, &mut r);
        assert!(get("d", acl::ACCESS).is_none());
        assert!(get("d", acl::DEFAULT).is_some());

        // A name that isn't there: not a part of it is set.
        let b = acls("g", "u::6,u:web:7,g::4,m::4,o::0", "");
        one_acl(&mut target, &ids, &b, &mut r);
        assert!(get("g", acl::ACCESS).is_none());
        // With star's number it is, and that is noted.
        let b = acls("h", "u::6,u:web:7:33,g::4,m::4,o::0", "");
        one_acl(&mut target, &ids, &b, &mut r);
        assert!(get("h", acl::ACCESS).is_some());
        let unknown = Code::UnknownName;
        assert_eq!(codes(&r), (vec![unknown], vec![unknown]));

        // The xattr list's numbers win over the ACL list's names.
        let value = acl::to_kernel(&acl("u::6,u:7:4,g::4,m::4,o::0"), &ids).unwrap();
        let b = XattrBlock {
            path: b"numbers".to_vec(),
            attrs: vec![(acl::ACCESS.to_vec(), value.clone())],
        };
        xattr_block(&mut target, &b, &Later::default(), &mut r).unwrap();
        let b = acls("numbers", "u::6,u:daemon:7,g::4,m::7,o::0", "");
        one_acl(&mut target, &ids, &b, &mut r);
        assert_eq!(get("numbers", acl::ACCESS), Some(value));
        assert_eq!(r.counts.acls, 4);

        // The owner by name is compared, never set.
        let mut b = acls("g", "u::6,g::4,o::0", "");
        b.owner = b"daemon".to_vec();
        one_acl(&mut target, &ids, &b, &mut r);
        assert_eq!(fs::metadata(top.join("g")).unwrap().uid(), 0);
        assert_eq!(codes(&r).1.last(), Some(&Code::OwnerNameDiffers));
    }

    #[test]
    fn a_listed_acl_that_was_changed_is_told_of_each_name() {
        let name = "meta::tests::a_listed_acl_that_was_changed_is_told_of_each_name";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = target(&t);
        let top = target.path.clone();
        fs::write(top.join("x"), b"").unwrap();
        fs::hard_link(top.join("x"), top.join("y")).unwrap();
        fs::set_permissions(top.join("x"), fs::Permissions::from_mode(0o644)).unwrap();
        let (ids, mut said, mut r) = (Ids::default(), Said::new(), Report::default());
        for n in ["x", "x", "y"] {
            let b = acls(n, "u::6,u:7:7,g::4,m::7,o::4", "");
            acl_block(&mut target, &ids, &b, &Later::default(), &mut said, &mut r).unwrap();
        }
        let items = r.incomplete_list().items().iter();
        let of: Vec<_> = items.map(|i| (i.code, i.path.clone().unwrap())).collect();
        assert_eq!(of, [(Code::Acl, b"x".to_vec()), (Code::Acl, b"y".to_vec())]);
    }

    #[test]
    fn names_are_looked_up_once_and_only_an_acl_that_needs_them_is_lost() {
        let name = "meta::tests::names_are_looked_up_once_and_only_an_acl_that_needs_them_is_lost";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = target(&t);
        let top = target.path.clone();
        fs::create_dir(top.join("etc")).unwrap();
        symlink("elsewhere", top.join("etc/passwd")).unwrap();
        fs::write(top.join("etc/group"), "adm:x:4:\n").unwrap();
        fs::write(top.join("f"), b"").unwrap();
        fs::set_permissions(top.join("f"), fs::Permissions::from_mode(0o640)).unwrap();
        let (mut names, mut r) = (Names::default(), Report::default());
        let mut one = |access: &str| {
            let ids = names.get(&mut target, &mut r);
            let b = acls("f", access, "");
            one_acl(&mut target, ids, &b, &mut r);
            codes(&r)
        };
        let note = vec![Code::UnknownName];
        for _ in 0..2 {
            assert_eq!(one("u::6,g::4,o::0"), (vec![], note.clone()));
        }
        // The other file is there.
        assert_eq!(one("u::6,g::4,g:adm:4,m::4,o::0"), (vec![], note.clone()));
        sys::remove_xattr(&File::open(&top).unwrap(), b"f", acl::ACCESS).unwrap();
        let lost = vec![Code::UnknownName];
        assert_eq!(one("u::6,u:web:4,g::4,m::4,o::0"), (lost, note));
        let text = &r.incomplete_list().items()[0].text;
        assert!(
            text.contains("web") && text.contains("/etc/passwd"),
            "{text}"
        );
    }

    #[test]
    fn attributes_reach_the_named_object_or_the_report() {
        let name = "meta::tests::attributes_reach_the_named_object_or_the_report";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = target(&t);
        let top = target.path.clone();
        let outside = t.0.join("outside");
        fs::write(&outside, b"").unwrap();
        fs::write(top.join("f"), b"").unwrap();
        symlink(&outside, top.join("l")).unwrap();
        let mut r = Report::default();
        let mut block = |path: &str, attrs: &[(&str, &str)]| {
            let own = |s: &str| s.as_bytes().to_vec();
            let b = XattrBlock {
                path: own(path),
                attrs: attrs.iter().map(|(a, v)| (own(a), own(v))).collect(),
            };
            xattr_block(&mut target, &b, &Later::default(), &mut r).unwrap();
        };
        // star split `user.a=b`, value `q`, at the wrong `=`.
        let dir = File::open(&top).unwrap();
        sys::set_xattr(&dir, b"f", b"user.a", b"b=q").unwrap();
        block("f", &[("user.a=b", "q"), ("user.c", "")]);
        block("l", &[("user.x", "1")]); // a link takes none
        block("gone", &[("user.x", "1")]);
        block("dev/gone", &[("user.x", "1")]);
        block("gone", &[]);
        block("../f", &[("user.x", "1")]);
        block("f", &[("nonsense", "1")]);
        let get = |a: &[u8]| sys::get_xattr(&dir, b"f", a).unwrap();
        assert_eq!(get(b"user.a"), None);
        assert_eq!(get(b"user.a=b").as_deref(), Some(&b"q"[..]));
        assert_eq!(get(b"user.c").as_deref(), Some(&b""[..]));
        let out = File::open(&t.0).unwrap();
        assert_eq!(sys::get_xattr(&out, b"outside", b"user.x").unwrap(), None);
        let want = [Code::Xattr, Code::NoSuchPath, Code::BadName, Code::Xattr];
        assert_eq!(codes(&r), (want.to_vec(), vec![Code::DeviceGone]));
        assert_eq!(r.counts.xattrs, 2);

        // What the report has as missing from its set has its line already.
        let mut later = Later::default();
        later.missing(rel("gone"));
        later.missing(rel("dev/gone"));
        let x = |n: &str| XattrBlock {
            path: n.into(),
            attrs: vec![(b"user.x".to_vec(), b"1".to_vec())],
        };
        for (n, more) in [("gone", 0), ("dev/gone", 0), ("gone2", 1), ("f/gone", 1)] {
            let before = codes(&r).0.len();
            later.missing(rel("f"));
            xattr_block(&mut target, &x(n), &later, &mut r).unwrap();
            assert_eq!((codes(&r).0.len() - before, codes(&r).1.len()), (more, 1));
        }
        // One that is there all the same, from another set, gets them.
        xattr_block(&mut target, &x("f"), &later, &mut r).unwrap();
        assert_eq!(get(b"user.x").as_deref(), Some(&b"1"[..]));
    }

    #[test]
    fn a_list_full_of_equals_signs_is_no_work_to_speak_of() {
        let own = |names: &[&str]| -> Vec<Vec<u8>> {
            names.iter().map(|n| n.as_bytes().to_vec()).collect()
        };
        let attrs = |names: &[&str]| -> Vec<Xattr> {
            own(names).into_iter().map(|n| (n, Vec::new())).collect()
        };
        let list = attrs(&["a=b=c", "d", "d=e", "f-", "f=g", "h"]);
        let has = own(&["a", "a=b", "a=b=c", "d", "f", "f=", "h", "x", "a="]);
        assert_eq!(cut_of(&list, has), own(&["a", "a=b", "f"]));

        // As many short names as a block can have, over and over.  With a
        // search for each `=` this took minutes.
        assert_linear(16_000, 160, &|names| {
            let list: Vec<Xattr> = (0..names).map(|_| (b"a.=".to_vec(), Vec::new())).collect();
            assert_eq!(cut_of(&list, own(&["a.", "b"])), own(&["a."]));
        });
    }

    #[test]
    fn directory_times_are_the_backups_whatever_was_made_in_them() {
        let name = "meta::tests::directory_times_are_the_backups_whatever_was_made_in_them";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = target(&t);
        let top = target.path.clone();
        fs::create_dir_all(top.join("a/b")).unwrap();
        fs::write(top.join("a/now-a-file"), b"").unwrap();
        let mut later = Later::default();
        let at = |sec| Time { sec, nsec: 9 };
        for (p, s) in [(".", 1), ("a", 2), ("a/b", 3), ("a/now-a-file", 4)] {
            assert!(later.dir(rel(p), at(s + 10), at(s)));
        }
        let access = acl("u::7,u:5:7,g::5,m::7,o::0");
        let value = acl::to_kernel(&access, &Ids::default()).unwrap();
        let named = Acls {
            access,
            ..Acls::default()
        };
        assert!(later.acls(&rel("a"), named));
        // Its mode is given by the ACL then.
        let mode = fs::Permissions::from_mode(0o770);
        fs::set_permissions(top.join("a"), mode).unwrap();
        let values = vec![(acl::DEFAULT.to_vec(), value)];
        let values = Acls {
            values,
            ..Acls::default()
        };
        assert!(later.acls(&rel("a/b"), values));
        let mut r = Report::default();
        let mut names = Names::default();
        finish(&mut target, &later, &mut names, &mut r).unwrap();
        for (p, s) in [("", 1), ("a", 2), ("a/b", 3)] {
            let m = fs::metadata(top.join(p)).unwrap();
            let got = (m.mtime(), m.mtime_nsec(), m.atime());
            assert_eq!(got, (s, 9, s + 10), "{p:?}");
        }
        assert_eq!(codes(&r), (vec![Code::Times], vec![]));
        assert_eq!(r.counts.acls, 2);
        let dir = File::open(top.join("a")).unwrap();
        assert!(sys::get_xattr(&dir, b"", acl::ACCESS).unwrap().is_some());
        assert!(sys::get_xattr(&dir, b"b", acl::DEFAULT).unwrap().is_some());
    }
}
