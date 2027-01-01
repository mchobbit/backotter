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
    use crate::gzip::tests::pack;
    use crate::media::{Medium, Records};
    use crate::report::LIST_MAX;
    use crate::sys::testing::assert_linear;
    use crate::target::testing::{Tmp, as_root, mount_tmpfs, rel, target};
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::PathBuf;

    impl Later {
        /// No room for anything from here on.
        pub(crate) fn fill_up(&mut self) {
            self.cost = LATER_MAX;
        }
    }

    const SOME_TIME: Time = Time { sec: 1, nsec: 0 };

    fn default_acl() -> Acls {
        Acls {
            default: acl("u::7,g::0,o::0"),
            ..Acls::default()
        }
    }

    #[test]
    fn what_no_longer_fits_is_said_so_not_dropped() {
        // autorewritten
        let mut l = Later {
            cost: LATER_MAX - 97,
            ..Later::default()
        };
        assert!(!l.dir(rel("ab"), SOME_TIME, SOME_TIME));
        assert_eq!((l.room(), l.dirs.len()), (97, 0));
        assert!(l.dir(rel("a"), SOME_TIME, SOME_TIME));
        assert_eq!(l.room(), 0);
        assert!(!l.dir(rel("b"), SOME_TIME, SOME_TIME));
        assert!(!l.replaced(&rel("b"), None));
        assert!(!l.acls(&rel("c"), default_acl()));
        assert!(l.acls(&rel("c"), Acls::default())); // none
        l.parent_made(rel("b"));
        assert_eq!((l.dirs.len(), l.replaced.len(), l.made.len()), (1, 0, 0));
        assert_eq!(l.links.waiting().count(), 0);
        // The same directory again takes no more, and the last times count.
        let later = Time { sec: 2, nsec: 3 };
        assert!(l.dir(rel("a"), SOME_TIME, later));
        assert_eq!((l.room(), l.dirs[&rel("a")]), (0, (SOME_TIME, later)));
    }

    #[test]
    fn all_that_waits_shares_one_limit() {
        // autorewritten
        let mut l = Later::default();
        l.parent_made(rel("ab"));
        assert!(l.replaced(&rel("abc"), Some(1)) && l.replaced(&rel("abc"), Some(2)));
        assert_eq!(l.room(), LATER_MAX - 98 - 99);
        l.is_now(&rel("f"), Some(7));
        assert!(l.links.cost() > 0);
        assert_eq!(l.room(), LATER_MAX - 98 - 99 - l.links.cost());
        l.fill_up();
        assert_eq!(l.room(), 0);
    }

    /// Millions of paths that a damaged set hasn't leave the room for the rest.
    #[test]
    fn missing_paths_take_no_room_from_what_is_restored() {
        // autorewritten
        let mut l = Later::default();
        l.missing(rel("a"));
        l.missing(rel("a"));
        assert_eq!((l.missing_cost, l.room()), (97, LATER_MAX));
        l.missing_cost = MISSING_MAX - 97;
        l.missing(rel("too/long"));
        l.missing(rel("b"));
        l.missing(rel("c"));
        assert_eq!(l.missing, [rel("a"), rel("b")].into());
        assert_eq!((l.missing_cost, l.room()), (MISSING_MAX, LATER_MAX));
        // Those that fit no more take nothing from the others, nor the other way round.
        assert!(l.dir(rel("d"), SOME_TIME, SOME_TIME));
        l.missing_cost = 0;
        l.fill_up();
        l.missing(rel("c"));
        assert!(l.missing.contains(&rel("c")));
    }

    #[test]
    fn a_replaced_path_is_only_the_last_sets() {
        let mut l = Later::default();
        let gone = |l: &Later| [Some(1), Some(2), None].map(|set| l.is_gone(&rel("f"), set));
        assert_eq!(gone(&l), [false; 3]);
        assert!(l.replaced(&rel("f"), Some(2)));
        assert_eq!(gone(&l), [true, false, true]);
        assert!(l.replaced(&rel("f"), None)); // a big file
        assert_eq!(gone(&l), [true, true, false]);
        assert!(!l.is_gone(&rel("g"), Some(1)));
    }

    #[test]
    fn a_forgotten_path_has_nothing_waiting_and_the_files_other_names_do() {
        // autorewritten
        let mut l = Later::default();
        for p in ["a", "b"] {
            assert!(l.dir(rel(p), SOME_TIME, SOME_TIME));
            l.parent_made(rel(p));
        }
        l.is_now(&rel("a"), Some(1));
        assert!(l.linked(&rel("b"), &rel("a")) && l.acls(&rel("a"), default_acl()));
        l.forget(&rel("a"));
        assert!(l.dirs.keys().eq([&rel("b")]) && l.made.iter().eq([&rel("b")]));
        assert!(l.links().has_acls(&rel("b")) && !l.links().has_acls(&rel("a")));
    }

    #[test]
    fn a_name_without_room_is_known_to_be_lacking() {
        // autorewritten
        let mut l = Later::default();
        l.is_now(&rel("a"), Some(1));
        l.is_now(&rel("b"), Some(2));
        assert!(l.linked(&rel("a2"), &rel("a")) && l.links().is_name(&rel("a2"), Some(1)));
        assert!(l.acls(&rel("a"), default_acl()) && !l.links_mut().lacks_some());
        l.fill_up();
        l.is_now(&rel("c"), Some(3));
        assert!(l.links().lacks_some() && !l.links().is_name(&rel("c"), Some(3)));
        // Only where an ACL waits is that a loss.
        assert!(!l.linked(&rel("a3"), &rel("a")) && l.linked(&rel("b2"), &rel("b")));
    }

    /// A target, and all that the functions here want beside it.
    struct World {
        target: Target,
        later: Later,
        ids: Ids,
        said: Said,
        report: Report,
    }

    impl World {
        fn new(t: &Tmp) -> Self {
            Self {
                target: target(t),
                later: Later::default(),
                ids: Ids::default(),
                said: Said::new(),
                report: Report::default(),
            }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.target.path.join(path)
        }

        fn file(&self, path: &str, mode: u32) {
            fs::write(self.at(path), b"").unwrap();
            self.chmod(path, mode);
        }

        fn dir(&self, path: &str, mode: u32) {
            fs::create_dir(self.at(path)).unwrap();
            self.chmod(path, mode);
        }

        fn chmod(&self, path: &str, mode: u32) {
            fs::set_permissions(self.at(path), fs::Permissions::from_mode(mode)).unwrap();
        }

        fn mode(&self, path: &str) -> u32 {
            fs::metadata(self.at(path)).unwrap().mode() & 0o7777
        }

        /// The directory PATH is in, and its name there.
        fn parent<'p>(&self, path: &'p str) -> (File, &'p [u8]) {
            let (dir, name) = path.rsplit_once('/').unwrap_or((".", path));
            (File::open(self.at(dir)).unwrap(), name.as_bytes())
        }

        fn get(&self, path: &str, attr: &[u8]) -> Option<Vec<u8>> {
            let (dir, name) = self.parent(path);
            sys::get_xattr(&dir, name, attr).unwrap()
        }

        fn set(&self, path: &str, attr: &[u8], value: &[u8]) {
            let (dir, name) = self.parent(path);
            sys::set_xattr(&dir, name, attr, value).unwrap();
        }

        fn remove(&self, path: &str, attr: &[u8]) {
            let (dir, name) = self.parent(path);
            sys::remove_xattr(&dir, name, attr).unwrap();
        }

        /// A block of the xattr list.
        fn xattrs(&mut self, path: &str, attrs: &[(&[u8], &[u8])]) {
            let attrs = attrs.iter().map(|(a, v)| (a.to_vec(), v.to_vec()));
            let b = XattrBlock {
                path: path.into(),
                attrs: attrs.collect(),
            };
            xattr_block(&mut self.target, &b, &self.later, &mut self.report).unwrap();
        }

        /// A block of the ACL list.
        fn acls(&mut self, path: &str, access: &str, default: &str) {
            self.acls_of("root", "root", path, access, default);
        }

        fn acls_of(&mut self, owner: &str, group: &str, path: &str, access: &str, default: &str) {
            // autorewritten
            let b = AclBlock {
                path: path.into(),
                owner: owner.into(),
                group: group.into(),
                access: entries(access),
                default: entries(default),
            };
            let (later, said, report) = (&self.later, &mut self.said, &mut self.report);
            acl_block(&mut self.target, &self.ids, &b, later, said, report).unwrap();
        }

        /// The lists with these names on MEDIA.  All that is said of them is said of
        /// their set.
        fn lists(
            &mut self,
            media: &Media,
            names: &mut Names,
            xattrs: Option<&str>,
            acls: Option<&str>,
        ) {
            // autorewritten
            let place = |name: &str| Place {
                medium: 0,
                rel: name.into(),
            };
            let (xattrs, acls) = (xattrs.map(place), acls.map(place));
            let (xattrs, acls) = (xattrs.as_ref(), acls.as_ref());
            let (target, later, report) = (&mut self.target, &self.later, &mut self.report);
            lists(target, media, xattrs, acls, later, names, report).unwrap();
            let (lost, notes) = (report.incomplete_list(), report.note_list());
            let mut items = lost.items().iter().chain(notes.items());
            assert!(items.all(|i| i.set == report.set));
        }

        fn finish(&mut self) {
            let mut names = Names::default();
            finish(&mut self.target, &self.later, &mut names, &mut self.report).unwrap();
        }

        /// The xattrs and ACLs counted since the last look, and all that came on
        /// the report, as `lines` has it.
        #[track_caller]
        fn check(&mut self, counts: (u64, u64), incomplete: &[&str], notes: &[&str]) {
            let set = self.report.set;
            let r = std::mem::take(&mut self.report);
            self.report.set = set;
            assert_eq!(lines(r.incomplete_list().items()), incomplete);
            assert_eq!(lines(r.note_list().items()), notes);
            assert_eq!((r.counts.xattrs, r.counts.acls), counts);
        }
    }

    /// The code, the path and the text of each.
    fn lines(items: &[Item]) -> Vec<String> {
        let path = |i: &Item| i.path.as_deref().map_or("-".into(), show);
        items
            .iter()
            .map(|i| format!("{} {}: {}", i.code.name(), path(i), i.text))
            .collect()
    }

    fn entries(text: &str) -> Vec<AclEntry> {
        if text.is_empty() { vec![] } else { acl(text) }
    }

    /// An ACL with numbers for names, as the kernel has it.
    fn kernel(text: &str) -> Vec<u8> {
        acl::to_kernel(&acl(text), &Ids::default()).unwrap()
    }

    #[test]
    fn attributes_reach_the_named_object_or_the_report() {
        // autorewritten
        let name = "meta::tests::attributes_reach_the_named_object_or_the_report";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        fs::write(t.0.join("outside"), b"").unwrap();
        w.file("f", 0o644);
        symlink(t.0.join("outside"), w.at("l")).unwrap();

        w.xattrs("/f", &[(b"user.a", b"1"), (b"user.b", b"")]);
        w.check((2, 0), &[], &[]);
        assert_eq!(w.get("f", b"user.a").as_deref(), Some(&b"1"[..]));
        assert_eq!(w.get("f", b"user.b").as_deref(), Some(&b""[..]));

        // A link takes none, and what it leads to gets none.
        w.xattrs("l", &[(b"user.x", b"1")]);
        let refused = "xattr l: user.x: Operation not permitted (os error 1)";
        w.check((0, 0), &[refused], &[]);
        let out = File::open(&t.0).unwrap();
        assert_eq!(sys::get_xattr(&out, b"outside", b"user.x").unwrap(), None);

        // One that is refused doesn't keep back the next.
        let odd = [(&b"odd\n"[..], &b"1"[..]), (b"user.c", b"1"), (b"", b"")];
        w.xattrs("f", &odd);
        let refused = [
            "xattr f: odd\\012: Operation not supported (os error 95)",
            "xattr f: : Numerical result out of range (os error 34)",
        ];
        w.check((1, 0), &refused, &[]);
        assert!(w.get("f", b"user.c").is_some());

        let x: [(&[u8], &[u8]); 1] = [(b"user.x", b"1")];
        w.xattrs("/../f", &x);
        w.xattrs("", &[]);
        let bad = [
            "bad_name ../f: a name with a \"..\" component",
            "bad_name : an empty name",
        ];
        w.check((0, 0), &bad, &[]);
        assert_eq!(w.get("f", b"user.x"), None);
    }

    #[test]
    fn a_path_that_was_not_restored_has_one_line_if_it_lost_something() {
        // autorewritten
        let name = "meta::tests::a_path_that_was_not_restored_has_one_line_if_it_lost_something";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o644);
        let x: [(&[u8], &[u8]); 1] = [(b"user.x", b"1")];
        let gone = "the backup has attributes for it, but it wasn't restored: \
                    No such file or directory (os error 2)";
        for path in ["gone", "dev", "device"] {
            w.xattrs(path, &x);
            w.check((0, 0), &[&format!("no_such_path {path}: {gone}")], &[]);
        }
        w.xattrs("dev/gone", &x);
        w.check((0, 0), &[], &[&format!("device_gone dev/gone: {gone}")]);
        w.xattrs("gone", &[]);
        w.check((0, 0), &[], &[]);

        // Nearly every file is in the ACL list, with no more than its mode.
        w.acls("gone", "u::6,g::4,o::0", "");
        w.check((0, 0), &[], &[]);
        w.acls("gone", "u::6,g::4,m::4,o::0", "");
        w.acls("gone", "u::6,g::4,o::0", "u::6,g::4,o::0");
        let line = format!("no_such_path gone: {gone}");
        w.check((0, 0), &[&line, &line], &[]);

        // What the report has as missing from its set has its line already.
        for path in ["gone", "dev/gone", "f", "f/gone"] {
            w.later.missing(rel(path));
        }
        w.xattrs("gone", &x);
        w.xattrs("dev/gone", &x);
        w.check((0, 0), &[], &[]);
        // Here it's more than that: a file is in the directory's place.
        w.xattrs("f/gone", &x);
        let line = "no_such_path f/gone: the backup has attributes for it, but it wasn't \
                    restored: Not a directory (os error 20)";
        w.check((0, 0), &[line], &[]);
        // One that is there all the same, from another set, gets them.
        w.xattrs("f", &x);
        w.check((1, 0), &[], &[]);
    }

    #[test]
    fn lists_of_a_set_before_the_last_one_are_about_another_object() {
        // autorewritten
        let name = "meta::tests::lists_of_a_set_before_the_last_one_are_about_another_object";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        assert!(w.later.replaced(&rel("f"), Some(2)) && w.later.replaced(&rel("gone"), Some(2)));
        for (set, counts) in [(Some(1), (0, 0)), (None, (0, 0)), (Some(2), (1, 1))] {
            w.report.set = set;
            w.xattrs("f", &[(b"user.x", b"1")]);
            w.acls("f", "u::6,u:7:4,g::4,m::4,o::0", "");
            w.check(counts, &[], &[]);
        }
        w.report.set = Some(1);
        w.xattrs("gone", &[(b"user.x", b"1")]);
        w.acls("gone", "u::6,u:7:4,g::4,m::4,o::0", "");
        w.check((0, 0), &[], &[]);
    }

    #[test]
    fn a_name_star_cut_at_the_wrong_equals_sign_goes() {
        // autorewritten
        let name = "meta::tests::a_name_star_cut_at_the_wrong_equals_sign_goes";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o644);
        w.set("f", b"user.a", b"b=q");
        w.set("f", b"user.stars", b"1");
        // Without a `=` in the list nothing was cut.
        w.xattrs("f", &[(b"user.ab", b"")]);
        assert!(w.get("f", b"user.a").is_some());
        w.xattrs("f", &[(b"user.a=b", b"q")]);
        w.check((2, 0), &[], &[]);
        assert_eq!(w.get("f", b"user.a"), None);
        assert_eq!(w.get("f", b"user.a=b").as_deref(), Some(&b"q"[..]));
        assert!(w.get("f", b"user.stars").is_some() && w.get("f", b"user.ab").is_some());
    }

    #[test]
    fn a_list_full_of_equals_signs_is_no_work_to_speak_of() {
        // autorewritten
        let own = |names: &[&str]| -> Vec<Vec<u8>> {
            names.iter().map(|n| n.as_bytes().to_vec()).collect()
        };
        let attrs = |names: &[&str]| -> Vec<Xattr> {
            own(names).into_iter().map(|n| (n, Vec::new())).collect()
        };
        let list = attrs(&["a=b=c", "d", "d=e", "f-", "f=g", "h"]);
        let has = own(&["a", "a=b", "a=b=c", "d", "f", "f=", "h", "x", "a="]);
        assert_eq!(cut_of(&list, has), own(&["a", "a=b", "f"]));
        // The order is the file's, and a `=` at the end is one too.
        let has = own(&["z", "f", "a"]);
        assert_eq!(cut_of(&attrs(&["a=", "z=1"]), has), own(&["z", "a"]));

        // As many short names as a block can have, over and over.  With a
        // search for each `=` this took minutes.
        assert_linear(16_000, 160, &|names| {
            let list: Vec<Xattr> = (0..names).map(|_| (b"a.=".to_vec(), Vec::new())).collect();
            assert_eq!(cut_of(&list, own(&["a.", "b"])), own(&["a."]));
        });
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

    /// Only XFS makes one form of the other, and only what is there needn't be
    /// set.  In a user namespace `trusted.*` is refused, which shows the try.
    #[test]
    fn xfss_own_form_of_an_acl_is_set_where_it_is_not_there_yet() {
        // autorewritten
        let name = "meta::tests::xfss_own_form_of_an_acl_is_set_where_it_is_not_there_yet";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let access = kernel("u::6,u:7:4,g::4,m::4,o::0");
        let own = acl::XFS[0];
        for (path, fs) in [("on-xfs", "xfs"), ("elsewhere", "tmpfs")] {
            w.target.mounts[0].fstype = fs.into();
            w.file(path, 0o640);
            w.xattrs(path, &[(acl::ACCESS, &access), (own, b"1")]);
            let set = u64::from(w.get(path, own).is_some());
            let refused =
                format!("xattr {path}: trusted.SGI_ACL_FILE: Operation not permitted (os error 1)");
            let refused: &[&str] = if set == 1 { &[] } else { &[&refused] };
            w.check((set, 1), refused, &[]);
        }
    }

    #[test]
    fn acls_go_by_the_restored_systems_names_and_leave_the_mode() {
        // autorewritten
        let name = "meta::tests::acls_go_by_the_restored_systems_names_and_leave_the_mode";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("etc", 0o755);
        fs::write(w.at("etc/passwd"), "root:x:0:0\ndaemon:x:4242:1\n").unwrap();
        fs::write(w.at("etc/group"), "root:x:0:\n").unwrap();
        w.ids = Ids::read(&mut w.target);
        for f in ["f", "g", "h"] {
            w.file(f, 0o4640);
        }
        w.dir("d", 0o755);

        w.acls("/f", "u::6,u:daemon:7,g::4,m::4,o::0", "");
        w.check((0, 1), &[], &[]);
        let v = w.get("f", acl::ACCESS).unwrap();
        assert_eq!(&v[12..20], [2, 0, 7, 0, 0x92, 0x10, 0, 0]);
        assert_eq!(w.mode("f"), 0o4640);

        // Three entries say something in a default ACL, and nothing in the other.
        w.acls("d", "u::7,g::5,o::5", "u::7,g::0,o::0");
        w.check((0, 1), &[], &[]);
        assert!(w.get("d", acl::ACCESS).is_none());
        assert_eq!(w.get("d", acl::DEFAULT), Some(kernel("u::7,g::0,o::0")));

        // A name that isn't there: not a part of it is set.
        w.acls("g", "u::6,u:web:7,g::4,m::4,o::0", "");
        let lost = "unknown_name g: its ACL wasn't set: the restored system has no web";
        w.check((0, 0), &[lost], &[]);
        assert!(w.get("g", acl::ACCESS).is_none());
        // With star's number it is, and that is noted.
        w.acls("h", "u::6,u:web:7:33,g::4,m::4,o::0", "");
        let note = "unknown_name h: the restored system has no web, which its ACL names; \
                    star's number for it, 33, was used";
        w.check((0, 1), &[], &[note]);
        assert_eq!(
            w.get("h", acl::ACCESS),
            Some(kernel("u::6,u:33:7,g::4,m::4,o::0"))
        );
    }

    #[test]
    fn the_first_eight_names_that_nobody_has_are_told() {
        // autorewritten
        let name = "meta::tests::the_first_eight_names_that_nobody_has_are_told";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        let eight = "u::6,u:a:4,u:b:4,u:c:4,u:d:4,u:e:4,u:f:4,g:g:4,g:h:4,g::4,m::4,o::0";
        let line = "unknown_name f: its ACL wasn't set: the restored system has no \
                    a, b, c, d, e, f, g, h";
        w.acls("f", eight, "");
        w.check((0, 0), &[line], &[]);
        w.acls("f", &format!("{eight},g:i:4"), "");
        w.check((0, 0), &[&format!("{line} and others")], &[]);
    }

    /// The access ACL comes first, and the default one whatever became of it.
    #[test]
    fn an_acl_that_cannot_be_set_is_a_loss_of_its_own() {
        // autorewritten
        let name = "meta::tests::an_acl_that_cannot_be_set_is_a_loss_of_its_own";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        w.dir("d", 0o750);
        w.acls("d", "u::7,u:7:5,g::5,o::0", "u::7,g::5,g::5,o::0");
        let invalid = [
            "acl d: its ACL wasn't set: not just one mask",
            "acl d: its ACL wasn't set: not just one entry for the group",
        ];
        w.check((0, 0), &invalid, &[]);
        w.acls("d", "u::7,u:7:5,g::5,o::0", "u::7,g::5,o::0");
        w.check((0, 1), &invalid[..1], &[]);
        assert!(w.get("d", acl::DEFAULT).is_some());

        // Only a directory takes a default ACL.
        w.acls("f", "u::6,u:7:4,g::4,m::4,o::0", "u::7,g::5,o::0");
        let refused = "acl f: system.posix_acl_default: Permission denied (os error 13)";
        w.check((0, 1), &[refused], &[]);
        w.xattrs("f", &[(acl::ACCESS, b"?"), (b"user.x", b"1")]);
        let refused = "acl f: system.posix_acl_access: Invalid argument (os error 22)";
        w.check((1, 0), &[refused], &[]);
        assert_eq!(w.mode("f"), 0o640);
    }

    #[test]
    fn the_xattr_lists_numbers_win_over_the_acl_lists_names() {
        // autorewritten
        let name = "meta::tests::the_xattr_lists_numbers_win_over_the_acl_lists_names";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("d", 0o750);
        let (access, default) = (
            kernel("u::7,u:7:4,g::5,m::5,o::0"),
            kernel("u::7,g::0,o::0"),
        );
        w.xattrs("d", &[(acl::ACCESS, &access), (acl::DEFAULT, &default)]);
        w.check((0, 2), &[], &[]);
        // Not even a name that nobody has is a loss then.
        w.acls("d", "u::7,u:web:7,g::5,m::7,o::0", "u::7,g::7,o::7");
        w.check((0, 0), &[], &[]);
        assert_eq!(w.get("d", acl::ACCESS), Some(access));
        assert_eq!(w.get("d", acl::DEFAULT), Some(default));
    }

    #[test]
    fn owners_by_name_are_compared_and_never_set() {
        // autorewritten
        let name = "meta::tests::owners_by_name_are_compared_and_never_set";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        w.dir("etc", 0o755);
        fs::write(w.at("etc/passwd"), "daemon:x:4242:1\n").unwrap();
        fs::write(w.at("etc/group"), "daemon:x:77:\n").unwrap();
        w.ids = Ids::read(&mut w.target);
        let minimal = "u::6,g::4,o::0";
        w.acls_of("daemon", "daemon", "f", minimal, "");
        let notes = [
            "owner_name_differs f: the ACL list names the owner daemon, which is 4242 here, \
             and it has 0: names are never used for owners",
            "owner_name_differs f: the ACL list names the group daemon, which is 77 here, \
             and it has 0: names are never used for owners",
        ];
        w.check((0, 0), &[], &notes);
        let is = fs::metadata(w.at("f")).unwrap();
        assert_eq!((is.uid(), is.gid()), (0, 0));
        // The same number, and names that nobody has.
        w.acls_of("0", "0", "f", minimal, "");
        w.acls_of("web", "adm", "f", minimal, "");
        w.check((0, 0), &[], &[]);
    }

    #[test]
    fn a_listed_acl_that_was_changed_is_told_of_each_name() {
        // autorewritten
        let name = "meta::tests::a_listed_acl_that_was_changed_is_told_of_each_name";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("x", 0o4644);
        fs::hard_link(w.at("x"), w.at("y")).unwrap();
        // The mask is wider than the mode's group bits: the mode is the
        // archive's, and that this changes the ACL is a loss.
        let listed = "u::6,u:7:7,g::4,m::7,o::4";
        let changed = |path: &str| {
            format!(
                "acl {path}: the listed ACL gives it the mode 4674, and the archive has 4644: \
                 the mode was kept, and the ACL changed to match it"
            )
        };
        let again = "acl y: it is the same file as /x, which has this on the report";
        for path in ["x", "x", "y"] {
            w.acls(path, listed, "");
        }
        w.check((0, 0), &[&changed("x"), again], &[]);
        let kept = kernel("u::6,u:7:7,g::4,m::4,o::4");
        assert_eq!(
            (w.mode("x"), w.get("x", acl::ACCESS)),
            (0o4644, Some(kept.clone()))
        );

        // From the xattr list, which has it for each name.
        for path in ["x", "y"] {
            w.xattrs(path, &[(acl::ACCESS, &kernel(listed))]);
            w.check((0, 0), &[&changed(path)], &[]);
        }
        assert_eq!((w.mode("x"), w.get("x", acl::ACCESS)), (0o4644, Some(kept)));

        // A file with one name needs no remembering, nor one whose ACL is as listed,
        // nor any once the report is full.
        w.said.clear();
        w.file("one", 0o4644);
        w.acls("one", listed, "");
        w.remove("x", acl::ACCESS);
        w.acls("x", "u::6,u:7:4,g::4,m::4,o::4", "");
        w.check((0, 1), &[&changed("one")], &[]);
        assert!(w.said.is_empty());
        w.remove("x", acl::ACCESS);
        let too_long = String::from_utf8(vec![b' '; LIST_MAX]).unwrap();
        w.report.incomplete(Item::general(Code::Acl, too_long));
        assert_eq!(w.report.incomplete_list().unlisted(), 1);
        w.acls("x", listed, "");
        w.acls("y", listed, "");
        w.check((0, 0), &[&changed("x")], &[]);
    }

    /// The same inode's two ACLs are told apart.
    #[test]
    fn what_was_said_of_one_acl_is_not_said_of_the_other() {
        // autorewritten
        let name = "meta::tests::what_was_said_of_one_acl_is_not_said_of_the_other";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("d", 0o750);
        let default = "u::7,g::5,o::0";
        w.set("d", acl::DEFAULT, &kernel(default));
        let is = fs::metadata(w.at("d")).unwrap();
        w.said.insert((is.dev(), is.ino(), acl::ACCESS), rel("a"));
        w.acls("d", "", default);
        w.check((0, 0), &[], &[]);
        w.said.insert((is.dev(), is.ino(), acl::DEFAULT), rel("b"));
        w.acls("d", "", default);
        let line = "acl d: it is the same file as /b, which has this on the report";
        w.check((0, 0), &[line], &[]);
    }

    #[test]
    fn setuid_and_the_like_are_put_back_and_are_not_the_acls() {
        // autorewritten
        let name = "meta::tests::setuid_and_the_like_are_put_back_and_are_not_the_acls";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o644);
        w.file("before", 0o5644);
        let at = Found {
            dir: Rc::new(w.parent("f").0),
            name: b"f",
            is: fs::metadata(w.at("before")).unwrap(),
        };
        assert!(!has_acl(&at, acl::ACCESS));
        for (listed, changed) in [("m::4,o::4", false), ("m::4,o::5", true)] {
            let value = kernel(&format!("u::6,u:7:4,g::4,{listed}"));
            let path = rel("f");
            let got = set_acl(&w.target, &path, &at, acl::ACCESS, &value, &mut w.report);
            assert_eq!((got.unwrap(), w.mode("f")), (changed, 0o5644));
        }
        assert!(has_acl(&at, acl::ACCESS) && !has_acl(&at, acl::DEFAULT));
        // One that is refused changed nothing.
        let (path, report) = (rel("f"), &mut w.report);
        let got = set_acl(&w.target, &path, &at, acl::ACCESS, b"?", report);
        assert_eq!((got.unwrap(), w.mode("f")), (false, 0o5644));
        let changed = "acl f: the listed ACL gives it the mode 5645, and the archive has 5644: \
                       the mode was kept, and the ACL changed to match it";
        let refused = "acl f: system.posix_acl_access: Invalid argument (os error 22)";
        w.check((0, 1), &[changed, refused], &[]);
    }

    #[test]
    fn a_file_system_that_takes_nothing_more_stops_the_run() {
        // autorewritten
        let name = "meta::tests::a_file_system_that_takes_nothing_more_stops_the_run";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        mount_tmpfs(&w.at("ro"), "ro");
        let at = Found {
            dir: Rc::new(w.parent("ro").0),
            name: b"ro",
            is: fs::metadata(w.at("ro")).unwrap(),
        };
        let why = "Read-only file system (os error 30) (the tmpfs file system mounted at / in \
                   the target)";
        let (path, access) = (rel("ro"), "u::7,u:0:4,g::5,m::5,o::5");
        let (ids, said, r) = (&w.ids, &mut w.said, &mut w.report);
        let end = set_attr(&w.target, &path, &at, b"user.x", b"", r);
        assert_eq!(
            end.unwrap_err().0,
            format!("/ro: setting an attribute: {why}")
        );
        let end = set_acl(&w.target, &path, &at, acl::ACCESS, &kernel(access), r);
        assert_eq!(end.unwrap_err().0, format!("/ro: setting its ACL: {why}"));
        let end = named_acls(&w.target, ids, &path, &at, &acl(access), &[], said, r);
        assert_eq!(end.unwrap_err().0, format!("/ro: setting its ACL: {why}"));
        w.check((0, 0), &[], &[]);

        for path in ["ro", "a"] {
            assert!(w.later.dir(rel(path), SOME_TIME, SOME_TIME));
        }
        let mut names = Names::default();
        let end = finish(&mut w.target, &w.later, &mut names, &mut w.report);
        assert_eq!(end.unwrap_err().0, format!("/ro: setting its times: {why}"));
        w.check((0, 0), &[], &[]);
    }

    /// It gives the same error as a full file system, and the target has room.
    #[test]
    fn a_value_too_long_for_its_file_stops_nothing() {
        // autorewritten
        let name = "meta::tests::a_value_too_long_for_its_file_stops_nothing";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        mount_tmpfs(&w.at("small"), "nr_inodes=4");
        let too_long = vec![0; 60_000];
        w.xattrs("small", &[(b"user.x", &too_long), (b"user.y", b"")]);
        let refused = "xattr small: user.x: No space left on device (os error 28)";
        w.check((1, 0), &[refused], &[]);
    }

    /// A medium with these files on it.
    fn medium(dir: PathBuf, files: &[(&str, &[u8])]) -> Media {
        // autorewritten
        fs::create_dir(&dir).unwrap();
        for (name, data) in files {
            fs::write(dir.join(name), data).unwrap();
        }
        Media {
            discs: vec![Medium { number: 1, dir }],
            serial: None,
            records: Records::default(),
            sets: Vec::new(),
            bigs: Vec::new(),
            missing_bigs: Vec::new(),
            short_lists: false,
            big_xattrs: None,
            big_acls: None,
            log: None,
            record_files: BTreeMap::new(),
            notes: Vec::new(),
        }
    }

    /// An ACL list where each of PATHS has the ACL that gives it the mode 0670.
    fn acl_list(paths: &[&str]) -> Vec<u8> {
        let acl = "user::rw-\nuser:8:rwx\ngroup::r--\nmask::rwx\nother::---\n";
        let block = |path| format!("# file: {path}\n# owner: root\n# group: root\n{acl}\n");
        pack(paths.iter().map(block).collect::<String>().as_bytes())
    }

    #[test]
    fn a_set_without_lists_has_nothing_to_report() {
        let name = "meta::tests::a_set_without_lists_has_nothing_to_report";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let media = medium(t.0.join("medium"), &[]);
        w.lists(&media, &mut Names::default(), None, None);
        w.check((0, 0), &[], &[]);
    }

    #[test]
    fn a_damaged_block_is_lost_and_no_other() {
        // autorewritten
        let name = "meta::tests::a_damaged_block_is_lost_and_no_other";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        let list = "# file: f\nuser.a=0x31\n\n# file: f\nuser.b=?\n\n# file: f\nuser.c=0x33\n\n";
        let media = medium(t.0.join("medium"), &[("xattrs", &pack(list.as_bytes()))]);
        w.report.set = Some(3);
        w.lists(&media, &mut Names::default(), Some("xattrs"), None);
        let damaged = "list_damaged f: in the xattr list: the value of user.b makes no sense";
        w.check((2, 0), &[damaged], &[]);
        assert!(w.get("f", b"user.a").is_some() && w.get("f", b"user.c").is_some());
    }

    #[test]
    fn the_xattr_list_is_used_before_the_acl_list() {
        // autorewritten
        let name = "meta::tests::the_xattr_list_is_used_before_the_acl_list";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        let numbers = kernel("u::6,u:7:4,g::4,m::4,o::0");
        let hex = numbers
            .iter()
            .fold(String::new(), |s, b| format!("{s}{b:02x}"));
        let xattrs = pack(format!("# file: f\nsystem.posix_acl_access=0x{hex}\n\n").as_bytes());
        let files: [(&str, &[u8]); 2] = [("xattrs", &xattrs), ("acls", &acl_list(&["f"]))];
        let media = medium(t.0.join("medium"), &files);
        w.report.set = Some(3);
        let mut names = Names::default();
        w.lists(&media, &mut names, Some("xattrs"), Some("acls"));
        w.check((0, 1), &[], &[]);
        assert_eq!(w.get("f", acl::ACCESS), Some(numbers));
    }

    #[test]
    fn what_a_list_changed_is_told_of_the_other_names_it_has() {
        // autorewritten
        let name = "meta::tests::what_a_list_changed_is_told_of_the_other_names_it_has";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("x", 0o640);
        fs::hard_link(w.at("x"), w.at("y")).unwrap();
        let media = medium(t.0.join("medium"), &[("acls", &acl_list(&["x", "y"]))]);
        w.report.set = Some(3);
        let mut names = Names::default();
        w.lists(&media, &mut names, None, Some("acls"));
        let changed = "acl x: the listed ACL gives it the mode 0670, and the archive has 0640: \
                       the mode was kept, and the ACL changed to match it";
        let same = "acl y: it is the same file as /x, which has this on the report";
        w.check((0, 0), &[changed, same], &[]);
        // Another list finds ACLs there, and it wasn't the one that changed them.
        w.lists(&media, &mut names, None, Some("acls"));
        w.check((0, 0), &[], &[]);
    }

    #[test]
    fn only_an_acl_list_needs_the_systems_names() {
        // autorewritten
        let name = "meta::tests::only_an_acl_list_needs_the_systems_names";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("etc", 0o755);
        symlink("elsewhere", w.at("etc/passwd")).unwrap();
        w.file("f", 0o670);
        let xattrs = pack(b"# file: f\nuser.a=0x31\n\n");
        let files: [(&str, &[u8]); 2] = [("xattrs", &xattrs), ("acls", &acl_list(&["f"]))];
        let media = medium(t.0.join("medium"), &files);
        w.report.set = Some(3);
        let mut names = Names::default();
        w.lists(&media, &mut names, Some("xattrs"), None);
        w.check((1, 0), &[], &[]);
        w.lists(&media, &mut names, None, Some("acls"));
        let note = "unknown_name -: names in ACL lists can't be looked up: /etc/passwd: \
                    not a regular file";
        w.check((0, 1), &[], &[note]);
    }

    #[test]
    fn a_list_that_cannot_be_read_does_not_keep_back_the_other() {
        // autorewritten
        let name = "meta::tests::a_list_that_cannot_be_read_does_not_keep_back_the_other";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        let media = medium(t.0.join("medium"), &[]);
        w.report.set = Some(3);
        w.lists(&media, &mut Names::default(), Some("gone"), Some("gone"));
        let unread = "list can't be read: No such file or directory (os error 2)";
        let both = ["xattr", "ACL"].map(|l| format!("list_damaged -: the {l} {unread}"));
        w.check((0, 0), &[&both[0], &both[1]], &[]);
    }

    #[test]
    fn a_list_is_used_to_where_it_is_lost() {
        // autorewritten
        let name = "meta::tests::a_list_is_used_to_where_it_is_lost";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.file("f", 0o640);
        let mut cut = pack(b"# file: f\nuser.d=0x34\n\n");
        cut.truncate(cut.len() - 8);
        let media = medium(t.0.join("medium"), &[("cut", &cut)]);
        w.report.set = Some(3);
        w.lists(&media, &mut Names::default(), Some("cut"), Some("cut"));
        assert!(w.get("f", b"user.d").is_some());
        let ends = lines(w.report.incomplete_list().items());
        assert_eq!(ends.len(), 3, "{ends:?}");
        assert!(ends[0].starts_with("list_damaged -: the rest of the xattr list is lost: "));
        assert!(ends[1].starts_with("list_damaged f: in the ACL list: "));
        assert!(ends[2].starts_with("list_damaged -: the rest of the ACL list is lost: "));
    }

    #[test]
    fn names_are_looked_up_once_and_only_an_acl_that_needs_them_is_lost() {
        // autorewritten
        let name = "meta::tests::names_are_looked_up_once_and_only_an_acl_that_needs_them_is_lost";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("etc", 0o755);
        symlink("elsewhere", w.at("etc/passwd")).unwrap();
        fs::write(w.at("etc/group"), "adm:x:4:\n").unwrap();
        w.file("f", 0o640);
        let mut names = Names::default();
        for _ in 0..2 {
            names.get(&mut w.target, &mut w.report);
        }
        let note = "unknown_name -: names in ACL lists can't be looked up: /etc/passwd: \
                    not a regular file";
        w.check((0, 0), &[], &[note]);
        // Not even what is there now.
        fs::remove_file(w.at("etc/passwd")).unwrap();
        fs::write(w.at("etc/passwd"), "web:x:33:33\n").unwrap();
        let ids = names.get(&mut w.target, &mut w.report);
        assert_eq!((ids.user(b"web"), ids.group(b"adm")), (None, Some(4)));

        symlink("elsewhere", w.at("etc/passwd2")).unwrap();
        fs::rename(w.at("etc/passwd2"), w.at("etc/passwd")).unwrap();
        w.ids = Ids::read(&mut w.target);
        w.acls("f", "u::6,g::4,o::0", "");
        w.check((0, 0), &[], &[]);
        // The other file is there.
        w.acls("f", "u::6,g::4,g:adm:4,m::4,o::0", "");
        w.check((0, 1), &[], &[]);
        w.remove("f", acl::ACCESS);
        w.acls("f", "u::6,u:web:4,g::4,m::4,o::0", "");
        let lost = "unknown_name f: its ACL wasn't set: no number for web (/etc/passwd: \
                    not a regular file)";
        w.check((0, 0), &[lost], &[]);
    }

    #[test]
    fn directory_times_are_the_backups_whatever_was_made_in_them() {
        // autorewritten
        let name = "meta::tests::directory_times_are_the_backups_whatever_was_made_in_them";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        // Its mode is given by the ACL that waits.
        w.dir("a", 0o770);
        w.dir("a/b", 0o755);
        w.file("a/now-a-file", 0o644);
        let at = |sec| Time { sec, nsec: 9 };
        for (p, s) in [(".", 1), ("a", 2), ("a/b", 3), ("a/now-a-file", 4)] {
            assert!(w.later.dir(rel(p), at(s + 10), at(s)));
        }
        let access = "u::7,u:5:7,g::5,m::7,o::0";
        let named = Acls {
            access: acl(access),
            ..default_acl()
        };
        assert!(w.later.acls(&rel("a"), named));
        let values = Acls {
            values: vec![(acl::DEFAULT.to_vec(), kernel(access))],
            ..Acls::default()
        };
        assert!(w.later.acls(&rel("a/b"), values));
        w.finish();
        let line = "times a/now-a-file: can't be set: Not a directory (os error 20)";
        w.check((0, 3), &[line], &[]);
        for (p, s) in [("", 1), ("a", 2), ("a/b", 3)] {
            let m = fs::metadata(w.at(p)).unwrap();
            let got = (m.mtime(), m.mtime_nsec(), m.atime(), m.atime_nsec());
            assert_eq!(got, (s, 9, s + 10, 9), "{p:?}");
        }
        assert_ne!(fs::metadata(w.at("a/now-a-file")).unwrap().mtime(), 4);
        assert_eq!(w.get("a", acl::ACCESS), Some(kernel(access)));
        assert_eq!(w.get("a", acl::DEFAULT), Some(kernel("u::7,g::0,o::0")));
        assert_eq!(w.get("a/b", acl::DEFAULT), Some(kernel(access)));
    }

    #[test]
    fn the_end_has_acls_then_made_directories_then_the_deepest_times() {
        // autorewritten
        let name = "meta::tests::the_end_has_acls_then_made_directories_then_the_deepest_times";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("d", 0o755);
        for path in ["b", "a/b", "a", "c"] {
            assert!(w.later.dir(rel(path), SOME_TIME, SOME_TIME));
        }
        let no_time = Time {
            sec: 1,
            nsec: 1_000_000_000,
        };
        assert!(w.later.dir(rel("d"), SOME_TIME, no_time));
        w.later.parent_made(rel("m/n"));
        w.later.parent_made(rel("m"));
        for path in ["gone", "known"] {
            assert!(w.later.acls(&rel(path), default_acl()));
        }
        w.later.missing(rel("known"));
        // Whose first name is gone is not looked for under the next.
        assert!(w.later.linked(&rel("d"), &rel("gone")));
        w.finish();
        assert_eq!(w.get("d", acl::DEFAULT), None);
        let gone = "No such file or directory (os error 2)";
        let times = |p| format!("times {p}: can't be set: {gone}");
        let lines = [
            &format!(
                "no_such_path gone: the backup has attributes for it, but it wasn't restored: {gone}"
            )[..],
            "times d: can't be set: Invalid argument (os error 22)",
            &times("c"),
            &times("b"),
            &times("a/b"),
            &times("a"),
        ];
        let made = "not in the backup, made for what is in it, with root as its owner";
        let notes = ["m", "m/n"].map(|p| format!("parent_made {p}: {made}"));
        w.check((0, 0), &lines, &[&notes[0], &notes[1]]);
    }

    #[test]
    fn stars_acls_are_only_for_what_the_lists_left_without() {
        // autorewritten
        let name = "meta::tests::stars_acls_are_only_for_what_the_lists_left_without";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        // Names aren't looked up before an ACL has one.
        w.dir("etc", 0o755);
        symlink("elsewhere", w.at("etc/passwd")).unwrap();
        w.dir("d", 0o750);
        let (lists, stars) = ("u::7,u:7:5,g::5,m::5,o::0", "u::7,u:8:5,g::5,m::5,o::0");
        w.set("d", acl::ACCESS, &kernel(lists));
        let waits = |access: &str| Acls {
            access: entries(access),
            values: [acl::ACCESS, acl::DEFAULT]
                .map(|attr| (attr.to_vec(), kernel(stars)))
                .into(),
            ..Acls::default()
        };
        assert!(w.later.acls(&rel("d"), waits("")));
        w.finish();
        w.check((0, 1), &[], &[]);
        assert_eq!(w.get("d", acl::ACCESS), Some(kernel(lists)));
        assert_eq!(w.get("d", acl::DEFAULT), Some(kernel(stars)));

        // For two objects they are read once.
        w.dir("e", 0o750);
        assert!(w.later.acls(&rel("d"), waits(stars)) && w.later.acls(&rel("e"), default_acl()));
        w.finish();
        let note = "unknown_name -: names in ACL lists can't be looked up: /etc/passwd: \
                    not a regular file";
        w.check((0, 1), &[], &[note]);
        assert_eq!(w.get("d", acl::ACCESS), Some(kernel(lists)));
        assert!(w.get("e", acl::DEFAULT).is_some());
    }

    /// In a user namespace `trusted.*` is refused, which shows how it was tried.
    #[test]
    fn stars_acls_in_xfss_form_are_set_as_attributes() {
        // autorewritten
        let name = "meta::tests::stars_acls_in_xfss_form_are_set_as_attributes";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        w.dir("d", 0o750);
        let acls = Acls {
            values: acl::XFS.map(|attr| (attr.to_vec(), b"1".to_vec())).into(),
            ..Acls::default()
        };
        assert!(w.later.acls(&rel("d"), acls));
        w.finish();
        if acl::XFS.iter().all(|attr| w.get("d", attr).is_some()) {
            w.check((2, 0), &[], &[]);
        } else {
            let refused = ["FILE", "DEFAULT"].map(|form| {
                format!("xattr d: trusted.SGI_ACL_{form}: Operation not permitted (os error 1)")
            });
            w.check((0, 0), &[&refused[0], &refused[1]], &[]);
        }
    }

    #[test]
    fn what_a_file_lost_is_told_of_the_names_it_still_has() {
        // autorewritten
        let name = "meta::tests::what_a_file_lost_is_told_of_the_names_it_still_has";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut w = World::new(&t);
        for path in ["x", "fine", "replaced"] {
            w.file(path, 0o640);
        }
        for (path, to) in [("z", "x"), ("y", "x"), ("fine2", "fine")] {
            fs::hard_link(w.at(to), w.at(path)).unwrap();
        }
        let lossy = Acls {
            access: acl("u::6,u:web:4,g::4,m::4,o::0"),
            values: vec![
                (acl::ACCESS.to_vec(), b"?".to_vec()),
                (acl::DEFAULT.to_vec(), b"?".to_vec()),
            ],
            ..Acls::default()
        };
        assert!(w.later.acls(&rel("x"), lossy));
        for path in ["z", "replaced", "gone", "y"] {
            assert!(w.later.linked(&rel(path), &rel("x")));
        }
        let kept = Acls {
            access: acl("u::6,u:7:4,g::4,m::4,o::0"),
            ..Acls::default()
        };
        assert!(w.later.acls(&rel("fine"), kept) && w.later.linked(&rel("fine2"), &rel("fine")));
        // It was there before, and is told of already where it has to be.
        w.report
            .incomplete(Item::about(Code::Mode, b"x", "said before"));
        w.finish();
        let same = "it is the same file as /x, which has this on the report";
        let lines = [
            "mode x: said before",
            "acl x: system.posix_acl_access: Invalid argument (os error 22)",
            "acl x: system.posix_acl_default: Invalid argument (os error 22)",
            "unknown_name x: its ACL wasn't set: the restored system has no web",
            &format!("acl z: {same}"),
            &format!("unknown_name z: {same}"),
            &format!("acl y: {same}"),
            &format!("unknown_name y: {same}"),
        ];
        w.check((0, 1), &lines, &[]);
    }
}
