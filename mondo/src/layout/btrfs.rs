//! What is in a btrfs: its subvolumes, which of them is at each mount point, and
//! which is the default one.  docs/design/mondo-layout.md, "btrfs".

use super::conf::Cmdline;
use super::fdisk::{Disk, Part, PartKind};
use super::flow::{self, Flow, Spot};
use super::fs::{self, bytes};
use super::make::{Words, Work};
use super::mkfs::{self, Counted};
use super::refuse::{self, GRUB_LINES, command_lines, files_at};
use super::tables::{FstabLine, Mounted, unescape};
use super::{Facts, Found, Level, NotUnderstood, OpenKind, Whence, refs, volumes};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const KIND: &str = "btrfs";
/// The ID of the tree that is there without any subvolume, and of the first
/// subvolume that somebody makes.
pub(super) const TOP: u64 = 5;
const FIRST: u64 = 256;
/// `load` passes over so many IDs in a row, so that a subvolume gets its old one.
const GAP: u64 = 4096;
/// It makes and deletes one for each: more than so many in all take too long.
const BURNT: u64 = 16 * GAP;
/// The kernel gives a subvolume none from here on: these bits are a quota group's level
/// (`create_subvol` in fs/btrfs/ioctl.c).
const NO_ID: u64 = 1 << 48;

const LOG: &str = "mount in Mondo's log";
const FSTAB: &str = "/etc/fstab";
/// As `refuse::command_lines` calls that of the log.
const RUNNING: &str = "the kernel command line";

/// mkfs.btrfs makes none on less, with 16 KiB nodes and its metadata twice (7.3, run).
pub(super) const LEAST: u64 = 109 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Subvolume {
    /// `None` where no record has it: then it gets the next free one.
    pub id: Option<u64>,
    /// From the top level, without a slash at either end.
    pub path: String,
}

/// What is in the btrfs on one device.
#[derive(Debug, Clone, Default)]
pub(super) struct Tree {
    pub device: String,
    /// In the order they are made in.
    pub subvolumes: Vec<Subvolume>,
    /// The ID of the default one.
    pub default: u64,
    /// What `mount` in the log shows of it, where nothing hid it: where, and which
    /// subvolume.
    pub shown: BTreeMap<String, String>,
    /// The same of what was hidden, by a mount on top of it or above.
    pub hidden: Vec<(String, String)>,
    /// The same of fstab.
    pub listed: BTreeMap<String, String>,
    /// Of `shown` what fstab doesn't have, and `load` mounts again.
    pub by_hand: Vec<String>,
    /// And what `load` doesn't mount, since its files go to the same place through the
    /// mount named.
    pub through: BTreeMap<String, String>,
    /// And the same, since the subvolume has its files at the other place named: those
    /// from here become plain files.
    pub twice: BTreeMap<String, String>,
    /// Whether a record has the top level mounted, where Mondo reads it.
    pub top: bool,
    /// Of `listed` what `load` doesn't mount where something is mounted by hand: a
    /// `noauto` line whose place had nothing.
    pub left: BTreeSet<String>,
    /// And where the backup has nothing of it, but at a place by hand.
    unheld: BTreeSet<String>,
    /// Of `listed` what `load` is told that something was mounted there: else it would leave
    /// it, and then not make the subvolume, or not mount a line without `noauto`, which
    /// `unpack` looks for.
    forced: BTreeSet<String>,
    /// Subvolumes that `load` wouldn't make, and that aren't in `subvolumes` for it.
    pub unmade: Vec<String>,
    /// Of these the snapshots of Timeshift's, of which the backup has nothing.
    gone: Vec<String>,
    /// What the backup has from each place.
    pub flows: Vec<Flow>,
    /// Of `twice` the places that have all that the backup has of a subvolume, and that a
    /// point tells of.
    pub only: BTreeSet<String>,
}

impl Tree {
    fn spot(&self, path: &str) -> Spot {
        Spot {
            on: self.device.clone(),
            path: path.into(),
        }
    }

    fn flow(&self, at: &str) -> Option<&Flow> {
        self.flows.iter().find(|f| f.at == trim(at))
    }

    /// Those that have files of the subvolume PATH, first the ones where they were counted.
    fn from(&self, path: &str) -> impl Iterator<Item = &Flow> {
        let own = Some(self.spot(path));
        let counted = self.flows.iter().filter(|f| f.files == Some(true));
        let all = counted.chain(self.flows.iter().filter(|f| f.files.is_none()));
        all.filter(move |f| f.from == own)
    }

    /// Those to the top of the subvolume PATH, with files or without.
    fn into(&self, path: &str) -> impl Iterator<Item = &Flow> {
        let own = Some(self.spot(path));
        self.flows.iter().filter(move |f| f.to == own)
    }

    /// Whether SPOT is the top level or a subvolume here, or another file system.
    fn is_top(&self, spot: &Spot) -> bool {
        let mut all = self.subvolumes.iter();
        spot.path.is_empty() || (spot.on == self.device && all.any(|s| s.path == spot.path))
    }

    /// Whether the files of F become plain files, in a directory of what is above.
    fn plain(&self, f: &Flow) -> bool {
        f.to.as_ref().is_none_or(|to| !self.is_top(to))
    }
}

/// What a mount says of its subvolume: the ID, the path, both, or nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Which {
    id: Option<u64>,
    path: Option<String>,
}

impl Which {
    fn nothing(&self) -> bool {
        self.id.is_none() && self.path.is_none()
    }

    /// The top level is known by either.
    fn whole(self) -> Self {
        let top = |p: &String| p.is_empty();
        match (self.id, &self.path) {
            (Some(TOP), None) => Self {
                path: Some(String::new()),
                ..self
            },
            (None, Some(p)) if top(p) => Self {
                id: Some(TOP),
                ..self
            },
            _ => self,
        }
    }
}

/// `/@home/` is `@home`, and `/` nothing: the top level.  `None`: no btrfs has that.
fn clean(text: &str) -> Option<String> {
    let path = unescape(text).filter(|p| !p.is_empty())?;
    let parts = path.split('/').filter(|p| !matches!(*p, "" | "."));
    let parts: Vec<&str> = parts.collect();
    let ok = path.len() < 4096 && parts.iter().all(|p| *p != ".." && p.len() <= 255);
    ok.then(|| parts.join("/"))
}

/// What OPTIONS, fstab's or the command line's, say.  The last of two counts, as
/// for the kernel.  `None`: that isn't understood.
fn named(options: &str) -> Option<Which> {
    let mut out = Which::default();
    for o in options.split(',') {
        if let Some(p) = o.strip_prefix("subvol=") {
            out.path = Some(clean(p)?);
        } else if let Some(n) = o.strip_prefix("subvolid=") {
            let id = n.parse().ok()?;
            out.id = Some(if id == 0 { TOP } else { id });
        }
    }
    Some(out.whole())
}

/// OPTIONS, those of a line of fstab for a btrfs, as `load` needs them, or `None` if they
/// are that: of two `subvol=` the kernel takes the last one and `load` the first, and only
/// the kernel takes `./@home` for `@home`, and the ID 0 for the top level.
pub(super) fn for_load(options: &str) -> Option<String> {
    let words = || options.split(',').enumerate();
    let is_last = |i: usize, key: &str| !words().any(|(j, w)| j > i && w.starts_with(key));
    let one = |(i, w): (usize, &str)| {
        if let Some(p) = w.strip_prefix("subvol=") {
            return is_last(i, "subvol=")
                .then(|| tidy(p).map_or(w.into(), |p| "subvol=".to_string() + &p));
        }
        if let Some(n) = w.strip_prefix("subvolid=") {
            let top = n.parse() == Ok(0);
            let new = || {
                if top {
                    format!("subvolid={TOP}")
                } else {
                    w.into()
                }
            };
            return is_last(i, "subvolid=").then(new);
        }
        Some(w.to_string())
    };
    let new: Vec<String> = words().filter_map(one).collect();
    Some(new.join(",")).filter(|n| n != options)
}

/// The path TEXT, as fstab has it, without what `load` doesn't clean, if it has that.
fn tidy(text: &str) -> Option<String> {
    const ESCAPED: [(char, &str); 4] = [
        ('\\', "\\134"),
        (' ', "\\040"),
        ('\t', "\\011"),
        (',', "\\054"),
    ];
    let own = clean(text)?;
    let read = unescape(text)?;
    if read
        .trim_start_matches("<FS_TREE>/")
        .trim_start_matches('/')
        == own
    {
        return None;
    }
    let mut new = if text.starts_with('/') || own.is_empty() {
        format!("/{own}")
    } else {
        own
    };
    for (c, by) in ESCAPED {
        new = new.replace(c, by);
    }
    Some(new)
}

/// Whether OPTIONS name two subvolumes in the same way.
pub(super) fn names_two(options: &str) -> bool {
    let all = |key: &str| options.split(',').filter(|w| w.starts_with(key)).count();
    all("subvol=") > 1 || all("subvolid=") > 1
}

/// What OPTIONS as `mount` lists them say.  The kernel has the path last, so that a
/// comma can be a part of it; after it come only the words that `mount` keeps for
/// itself.
fn listed(options: &str) -> Which {
    const OWN: [&str; 6] = ["x-", "X-", "user=", "uhelper=", "helper=", "comment="];
    let own = |w: &&str| !["user", "_netdev"].contains(w) && !OWN.iter().any(|o| w.starts_with(o));
    let options = format!(",{options}");
    let (before, path) = options
        .split_once(",subvol=")
        .map_or((&options[..], None), |(b, p)| (b, Some(p)));
    let mut out = named(before).unwrap_or_default();
    if let Some(path) = path {
        let mut words = path.split(',');
        let mut text = words.next().unwrap_or_default().to_string();
        for w in words.take_while(own) {
            text.push(',');
            text.push_str(w);
        }
        // The kernel's begins with a slash.
        out.path = clean(&text).filter(|_| text.starts_with('/'));
    }
    out.whole()
}

/// A subvolume as people know it.
fn called(path: &str) -> String {
    if path.is_empty() {
        "the top level".into()
    } else {
        show(path.as_bytes())
    }
}

/// `subvolume @home`, or `the top level`.
pub(crate) fn the(path: &str) -> String {
    if path.is_empty() {
        called(path)
    } else {
        format!("the subvolume {}", called(path))
    }
}

/// What the records say of the subvolumes of one btrfs.
struct Seen<'a> {
    /// The lines of fstab that mount it, one for each place.
    lines: Vec<(&'a FstabLine, Which)>,
    /// What `mount` shows, where nothing hid it.
    mounts: BTreeMap<&'a str, Which>,
    /// And what was hidden.
    under: Vec<(&'a str, Which)>,
    /// The words of the loader's files, if `/` is on it: only those that name one.
    loaders: Vec<(String, Which)>,
    /// How many of them are no more than the first of their file.
    first: usize,
    /// The loader's files and entries for `/` that name none: with these the kernel takes
    /// the default one.
    bare: Vec<String>,
    /// And those that the machine was running with.  `None`: not known.
    running: Option<Which>,
    /// The ID of each path.
    ids: BTreeMap<String, u64>,
    /// The paths that no record has, only their IDs.
    nameless: BTreeSet<String>,
}

impl<'a> Seen<'a> {
    fn of(work: &Work<'a>, name: &str) -> Result<Self, Refusal> {
        let facts = work.facts;
        let (mut mounts, mut under) = (BTreeMap::new(), Vec::new());
        for (m, seen) in facts
            .mounts
            .here()
            .into_iter()
            .flatten()
            .zip(flow::visible(facts))
        {
            if is_own(work, m, name) {
                let which = listed(&m.options);
                if seen {
                    mounts.insert(m.target.as_str(), which);
                } else {
                    under.push((m.target.as_str(), which));
                }
            }
        }
        let mut lines: Vec<(&FstabLine, Which)> = Vec::new();
        for l in facts.fstab.here().into_iter().flatten() {
            let own = l.file.starts_with('/') && refuse::type_agrees(&l.fstype, KIND);
            let at = || mounted(work, name).any(|m| m.target == l.file);
            let there = || refs::hardware(&l.spec) && at();
            let own = own && (refs::is_on(work, &l.spec, name) || there());
            if !own || lines.iter().any(|(o, _)| o.file == l.file) {
                continue;
            }
            let odd = || NotUnderstood {
                what: FSTAB.into(),
                line: l.line,
                text: l.options.clone(),
            };
            lines.push((l, named(&l.options).ok_or_else(odd)?));
        }
        let root = mounts.contains_key("/") || lines.iter().any(|(l, _)| l.file == "/");
        let (mut loaders, mut running) = (Vec::new(), None);
        let (mut first, mut bare) = (0, Vec::new());
        if root {
            running = facts.cmdline.here().map(|_| Which::default());
            for Line { what, c, entry } in all_lines(work, name) {
                let flags = c.iter().filter(|(k, _)| k == "rootflags");
                let flags = flags.filter_map(|(_, v)| v.as_ref()).next_back();
                let named_one = flags.is_some_and(|f| f.contains("subvol") || f.contains('$'));
                if entry != Entry::No && !named_one && is_for(work, &c, name) == Some(true) {
                    bare.push(what.clone());
                }
                let Some(flags) = flags else {
                    continue;
                };
                // `$` is GRUB's or the shell's to fill in.
                if flags.contains('$') {
                    continue;
                }
                let odd = || NotUnderstood {
                    what: what.clone(),
                    line: 0,
                    text: format!("rootflags={flags}"),
                };
                let which = named(flags).ok_or_else(odd)?;
                if what == RUNNING {
                    running = Some(which);
                } else if !which.nothing() {
                    loaders.push((what, which));
                    first += usize::from(entry != Entry::Later);
                }
            }
        }
        let mut seen = Self {
            lines,
            mounts,
            under,
            loaders,
            first,
            bare,
            running,
            ids: BTreeMap::new(),
            nameless: BTreeSet::new(),
        };
        seen.number(&work.called(name))?;
        Ok(seen)
    }

    /// Every record that says something, and what.
    fn all(&self) -> Vec<(String, Which)> {
        let mounts = self
            .mounts
            .values()
            .chain(self.under.iter().map(|(_, w)| w));
        let mounts = mounts.map(|w| (LOG.to_string(), w.clone()));
        let lines = self.lines.iter().map(|(_, w)| (FSTAB.into(), w.clone()));
        let running = self.running.iter().map(|w| (RUNNING.into(), w.clone()));
        let loaders = self.loaders.iter().cloned();
        mounts.chain(lines).chain(running).chain(loaders).collect()
    }

    /// Finds the ID of each path, and a path for each ID.  ON is the device.
    fn number(&mut self, on: &str) -> Result<(), Refusal> {
        let top = (String::new(), (TOP, "btrfs itself".to_string()));
        let mut ids: BTreeMap<String, (u64, String)> = BTreeMap::from([top]);
        for (by, w) in self.all() {
            let odd = |n: &u64| !(FIRST..NO_ID).contains(n) && *n != TOP;
            if let Some(id) = w.id.filter(odd) {
                let text = format!(
                    "{by} isn't understood: it has subvolid={id} for the btrfs on {on}, and no \
                     subvolume has an ID below {FIRST}, or from {NO_ID} on"
                );
                return Err(Refusal::new("not_understood", text));
            }
            let (Some(id), Some(path)) = (w.id, w.path) else {
                continue;
            };
            let other = ids.iter().find(|(p, (n, _))| (**p == path) != (*n == id));
            if let Some((p, (n, before))) = other {
                let of = |p: &str, n: u64| format!("{} with the ID {n}", called(p));
                let what = format!("a subvolume of the btrfs on {on}");
                let (a, b) = (of(p, *n), of(&path, id));
                return Err(fs::disagree(&what, (&a, before), (&b, &by), None));
            }
            ids.entry(path).or_insert((id, by));
        }
        self.ids = ids.into_iter().map(|(p, (id, _))| (p, id)).collect();
        // For `/` one record can have the path and another the ID.
        let known = |id: u64| self.ids.values().any(|n| *n == id);
        let loaders = self.loaders.iter().take(self.first);
        let mut root: Vec<&Which> = loaders.map(|(_, w)| w).collect();
        root.extend(
            self.lines
                .iter()
                .filter(|(l, _)| l.file == "/")
                .map(|l| &l.1),
        );
        root.extend(self.mounts.get("/"));
        let bare = root.iter().filter(|w| w.path.is_none());
        let bare: BTreeSet<u64> = bare.filter_map(|w| w.id).filter(|n| !known(*n)).collect();
        let paths = root.iter().filter(|w| w.id.is_none());
        let paths: BTreeSet<&String> = paths.filter_map(|w| w.path.as_ref()).collect();
        if let ([id], [path]) = (
            &bare.iter().copied().collect::<Vec<_>>()[..],
            &paths.iter().map(|p| (*p).clone()).collect::<Vec<_>>()[..],
        ) {
            if !self.ids.contains_key(path) {
                self.ids.insert(path.clone(), *id);
            }
        }
        for (_, w) in self.all() {
            let (Some(id), None) = (w.id, w.path) else {
                continue;
            };
            if !self.ids.values().any(|n| *n == id) {
                let path = format!("subvolid-{id}");
                self.ids.insert(path.clone(), id);
                self.nameless.insert(path);
            }
        }
        Ok(())
    }

    /// The path that W means.
    fn path(&self, w: &Which) -> Option<String> {
        let by_id = |id: u64| {
            let mut all = self.ids.iter();
            all.find(|(_, n)| **n == id).map(|(p, _)| p.clone())
        };
        w.path.clone().or_else(|| by_id(w.id?))
    }

    /// The subvolume that `mount` shows at TARGET.
    fn shown(&self, target: &str) -> Option<String> {
        self.path(self.mounts.get(target)?)
    }

    fn line(&self, file: &str) -> Option<&Which> {
        self.lines
            .iter()
            .find(|(l, _)| l.file == file)
            .map(|l| &l.1)
    }

    /// Whether a command line names the subvolume of `/`.
    fn flagged(&self) -> bool {
        !self.loaders.is_empty() || self.running.as_ref().is_some_and(|w| !w.nothing())
    }

    /// The first of `bare`, for people.
    fn some_bare(&self) -> String {
        const MOST: usize = 3;
        let more = self.bare.len().saturating_sub(MOST);
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        let some: Vec<&str> = self.bare.iter().take(MOST).map(String::as_str).collect();
        some.join(", ") + &more
    }
}

/// Whether a command line is that of an entry of the loader's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// It was in force, or it is a setting that others are made with.
    No,
    /// A file's own, or that of its first entry.
    First,
    /// Of an entry further down in GRUB's menu.
    Later,
}

struct Line<'a> {
    what: String,
    c: Cow<'a, Cmdline>,
    entry: Entry,
}

/// Whether the command line C is for `/` on NAME.  `None`: it doesn't say.
fn is_for(work: &Work<'_>, c: &Cmdline, name: &str) -> Option<bool> {
    let root = c.iter().filter(|(k, _)| k == "root");
    let root = root.filter_map(|(_, v)| v.as_ref()).next_back()?;
    (!root.contains('$')).then(|| refs::is_on(work, root, name))
}

/// Every command line for `/` on NAME: those of `command_lines`, and those of all entries
/// in GRUB's menu.  That can have another system's too, in lines that somebody wrote.
fn all_lines<'a>(work: &Work<'a>, name: &str) -> Vec<Line<'a>> {
    let facts = work.facts;
    let one = |(what, c): (String, Cow<'a, Cmdline>)| {
        let setting = what == RUNNING || what.starts_with(GRUB_LINES[0]);
        let entry = if setting { Entry::No } else { Entry::First };
        Line { what, c, entry }
    };
    let mut all: Vec<Line<'a>> = command_lines(facts).into_iter().map(one).collect();
    for (path, g) in &facts.grub_cfg {
        let entries = g.here().into_iter().flat_map(|g| &g.entries);
        for (title, c) in entries.filter(|(_, c)| is_for(work, c, name) == Some(true)) {
            all.push(Line {
                what: format!(
                    "the entry {} in /{}",
                    show(title.as_bytes()),
                    refuse::slashless(path)
                ),
                c: Cow::Borrowed(c),
                entry: Entry::Later,
            });
        }
    }
    all
}

/// Whether M is the btrfs on the device NAME.
fn is_own(work: &Work<'_>, m: &Mounted, name: &str) -> bool {
    m.fstype == KIND && work.device(&m.source).as_deref() == Some(name)
}

/// `mount`'s lines for the device NAME.
fn mounted<'a>(work: &Work<'a>, name: &str) -> impl Iterator<Item = &'a Mounted> {
    let all = work.facts.mounts.here().into_iter().flatten();
    all.filter(move |m| is_own(work, m, name))
}

/// Whether L names another file system than the one on NAME, which can have been mounted by
/// hand on top of it.
pub(super) fn others(work: &Work<'_>, name: &str, l: &FstabLine) -> bool {
    let mut rows = work.facts.mountlist.here().into_iter().flatten();
    rows.any(|r| work.device(&r.device).is_some_and(|d| d != name) && fs::names(l, r))
}

/// What another line of fstab for the btrfs on NAME has after TAG: that of a place where
/// `mount` shows it, or any where the machine had no other btrfs.  `None` too where two
/// lines say different things.
pub(super) fn named_by(work: &Work<'_>, name: &str, tag: &str) -> Option<String> {
    let facts = work.facts;
    let rows = facts.mountlist.here()?.iter();
    let one = rows.filter(|r| fs::format_of(facts, r) == KIND).count() == 1;
    let mounts = facts.mounts.here().into_iter().flatten();
    let mut known = mounts.filter(|m| m.fstype == KIND);
    let one = one && known.all(|m| work.device(&m.source).as_deref() == Some(name));
    let lines = facts.fstab.here().into_iter().flatten();
    let own = lines
        .filter(|l| l.fstype == KIND && (one || mounted(work, name).any(|m| m.target == l.file)))
        .filter(|l| !others(work, name, l));
    let all: BTreeSet<String> = own.filter_map(|l| refs::tag(&l.spec, tag)).collect();
    let mut all = all.into_iter();
    all.next().filter(|_| all.next().is_none())
}

/// WHY says that a btrfs is on more than one device.
pub(super) fn several(why: &str) -> Refusal {
    let text = format!(
        "a btrfs is on more than one device, which `bko-mondo layout` can't make yet: {why}"
    );
    Refusal::new(KIND, text)
}

/// Whether some record has another device than NAME for the btrfs on it, whose
/// places by fstab are LINES.
///
/// # Errors
///
/// One has.
fn one_device(work: &Work<'_>, name: &str, seen: &Seen<'_>) -> Result<(), Refusal> {
    let facts = work.facts;
    let other = |d: &str| work.device(d).as_deref() != Some(name);
    // Only one that is given with others is named so.
    let given = |options: &str| {
        let all = options.split(',').filter_map(|o| o.strip_prefix("device="));
        let mut all = all.filter(|d| other(d));
        all.next().map(|d| show(d.as_bytes()))
    };
    let by = |what: &str, at: &str, d: &str| {
        let text = format!("{what} has {at} with device={d}");
        Err(several(&text))
    };
    for (l, _) in &seen.lines {
        if let Some(d) = given(&l.options) {
            return by(FSTAB, &show(l.file.as_bytes()), &d);
        }
    }
    for m in mounted(work, name) {
        if let Some(d) = given(&m.options) {
            return by(LOG, &show(m.target.as_bytes()), &d);
        }
    }
    let there = |target: &str| mounted(work, name).any(|m| m.target == target);
    let at = |target: &str| seen.line(target).is_some() || there(target);
    if at("/") {
        for Line { what, c, .. } in all_lines(work, name) {
            let flags = c.iter().filter(|(k, _)| k == "rootflags");
            let mut flags = flags.filter_map(|(_, v)| v.as_ref());
            if let Some(d) = flags.find_map(|v| given(v)) {
                return by(&what, "/", &d);
            }
        }
    }
    // The kernel has the name of whichever it found last, and Mindi that of another.
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts.map(|m| (LOG, &m.source, &m.target, &m.fstype));
    let df = facts.df.here().into_iter().flatten();
    let df = df.map(|d| ("df in Mondo's log", &d.device, &d.target, &d.kind));
    let mut all = mounts.chain(df);
    // One with a btrfs of its own is none of this one's, also where it is left out.
    let rows = || facts.mountlist.here().into_iter().flatten();
    let rows = || rows().filter(|r| fs::format_of(facts, r) == KIND);
    let ids = |d: &str| {
        let d = volumes::one_name(d);
        let mut rows = rows().filter(|r| volumes::one_name(&r.device) == d);
        rows.find_map(|r| r.id.clone())
    };
    let id = rows().filter(|r| !other(&r.device));
    let id = id.into_iter().find_map(|r| r.id.as_deref());
    let own = |d: &str| {
        let c = work.device(d).and_then(|n| work.contents.get(&n));
        c.is_some_and(|c| c.kind == KIND)
            || ids(d).is_some_and(|new| id.is_some_and(|id| id != new))
    };
    let other = |d: &str| other(d) && !own(d);
    let odd = all.find(|(_, d, target, kind)| *kind == KIND && at(target) && other(d));
    odd.map_or(Ok(()), |(what, d, target, _)| {
        Err(several(&format!(
            "{} is on {} by mountlist.txt, and on {} by {what}",
            show(target.as_bytes()),
            work.called(name),
            show(d.as_bytes())
        )))
    })
}

/// The subvolume of `/`, and what says so; with the loaders that name another one.
type Root = (Option<(String, String)>, Vec<(String, String)>);

/// Which subvolume is `/`: by fstab, else by what was mounted, else by what the
/// loader's files say.
fn root(seen: &Seen<'_>) -> Result<Root, Refusal> {
    let Some(line) = seen.line("/") else {
        return Ok((None, Vec::new()));
    };
    let loaders = seen.loaders.iter();
    let loaders: Vec<(String, String)> = loaders
        .filter_map(|(what, w)| Some((what.clone(), seen.path(w)?)))
        .collect();
    let sure = seen
        .path(line)
        .map(|p| (p, FSTAB.to_string()))
        .or_else(|| Some((seen.shown("/")?, format!("`{LOG}`"))));
    let known = sure.is_some();
    let running = || Some((seen.path(seen.running.as_ref()?)?, RUNNING.to_string()));
    let first = || loaders.first().map(|(what, p)| (p.clone(), what.clone()));
    let Some((path, by)) = sure.or_else(running).or_else(first) else {
        return Ok((None, Vec::new()));
    };
    let others = loaders.iter().filter(|(_, p)| *p != path);
    let others: Vec<(String, String)> = others.cloned().collect();
    // It would start with a subvolume that has no files.
    if let Some((what, other)) = others.first() {
        if others.len() == loaders.len() || !known {
            let (a, b) = (the(&path), the(other));
            return Err(fs::disagree(
                "the subvolume of /",
                (&a, &by),
                (&b, what),
                None,
            ));
        }
    }
    Ok((Some((path, by)), others))
}

/// How the default subvolume was found.
struct Default {
    path: String,
    level: Level,
    why: String,
}

const NOT_RECORDED: &str = "Mondo doesn't record which one it was";

/// The default subvolume, if a line of fstab names none: what a mount of it shows.  ON is
/// the device.
fn unnamed(seen: &Seen<'_>, root: Option<&str>, on: &str) -> Result<Option<Default>, Refusal> {
    let bare = seen.lines.iter().filter(|(_, w)| w.nothing());
    let bare: Vec<&str> = bare.map(|(l, _)| l.file.as_str()).collect();
    let quiet = seen.running.as_ref().is_some_and(Which::nothing);
    let mut found: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    for at in &bare {
        let (path, sure) = if *at == "/" {
            let shown = seen.shown("/").is_some();
            (root.map(Into::into), shown && quiet && !seen.flagged())
        } else {
            (seen.shown(at), true)
        };
        if let Some(path) = path {
            let one = found.entry(path).or_insert((at, sure));
            one.1 |= sure;
        }
    }
    if let [(a, (x, _)), (b, (y, _)), ..] = &found.iter().collect::<Vec<_>>()[..] {
        let text = format!(
            "{FSTAB} names no subvolume of the btrfs on {on} for {} and {}, but they were {} and \
             {}: that can't be made yet, as only one of these can be the default subvolume",
            show(x.as_bytes()),
            show(y.as_bytes()),
            the(a),
            the(b)
        );
        return Err(Refusal::new("btrfs", text));
    }
    let start = Level::Start;
    if let Some((path, (at, sure))) = found.into_iter().next() {
        let (at, is) = (show(at.as_bytes()), the(&path));
        let (level, why) = if sure {
            let why = format!(
                "{NOT_RECORDED}.  {is} was at {at}, though neither {FSTAB} nor the kernel command \
                 line names one for it: so it was the default one when that was mounted, but it can \
                 have been changed since"
            );
            (Level::Differs, why)
        } else if seen.flagged() && seen.bare.is_empty() {
            let why = format!(
                "{NOT_RECORDED}.  {FSTAB} names none for {at}, where {is} was, and `load` mounts \
                 it by that"
            );
            (Level::Differs, why)
        } else {
            let none = if seen.bare.is_empty() {
                "no record names one for it".into()
            } else {
                format!("{FSTAB} names none for it, nor does {}", seen.some_bare())
            };
            let why = format!("{NOT_RECORDED}.  {at} was {is}, and {none}");
            (start, why)
        };
        // An entry that names none starts with the default one.
        let (level, why) = if seen.bare.is_empty() || level == start {
            (level, why)
        } else if root == Some(&path[..]) {
            (start, why)
        } else {
            let more = "names none for / either, and with that the kernel looks for / there";
            (start, format!("{why}.  {} {more}", seen.some_bare()))
        };
        return Ok(Some(Default { path, level, why }));
    }
    if !bare.is_empty() {
        let list: Vec<String> = bare.iter().map(|b| show(b.as_bytes())).collect();
        let why = format!(
            "{NOT_RECORDED}.  {FSTAB} names none for {}, and nothing in the backup says what was \
             there; a new btrfs has the top level",
            list.join(", ")
        );
        return Ok(Some(Default {
            path: String::new(),
            level: if bare.contains(&"/") {
                start
            } else {
                Level::Differs
            },
            why,
        }));
    }
    Ok(None)
}

/// The default subvolume, which an entry of the loader or a line of fstab that names none
/// gets.  ON is the device.
fn default(seen: &Seen<'_>, root: Option<&str>, on: &str) -> Result<Default, Refusal> {
    if let Some(found) = unnamed(seen, root, on)? {
        return Ok(found);
    }
    let start = Level::Start;
    let quiet = seen.running.as_ref().is_some_and(Which::nothing);
    if let Some(path) = root.filter(|_| !seen.bare.is_empty()) {
        let why = format!(
            "{NOT_RECORDED}.  / is {}, and {} doesn't name it: with that the kernel most \
             likely found it as the default one",
            the(path),
            seen.some_bare()
        );
        return Ok(Default {
            path: path.into(),
            level: start,
            why,
        });
    }
    if let Some(path) = root.filter(|p| quiet && seen.shown("/").as_deref() == Some(*p)) {
        let why = format!(
            "{NOT_RECORDED}.  / was {}, and the kernel command line that the machine was running \
             with doesn't name it, so it was most likely the default one",
            the(path)
        );
        return Ok(Default {
            path: path.into(),
            level: if seen.flagged() {
                Level::Differs
            } else {
                start
            },
            why,
        });
    }
    if let Some(path) = root.filter(|_| !seen.flagged()) {
        let why = format!(
            "{NOT_RECORDED}.  {FSTAB} has {} for /, but no kernel command line in the backup \
             names it, so the kernel most likely found it as the default one",
            the(path)
        );
        return Ok(Default {
            path: path.into(),
            level: start,
            why,
        });
    }
    Ok(Default {
        path: String::new(),
        level: Level::Differs,
        why: format!("{NOT_RECORDED}; a new btrfs has this one"),
    })
}

/// Fills `work.trees`, one for each btrfs.
///
/// # Errors
///
/// It is on several devices, or what the records say of it can't be true or can't
/// be made.
pub(super) fn plan(work: &mut Work<'_>) -> Result<(), Refusal> {
    let all = work.contents.iter().filter(|(_, c)| c.kind == KIND);
    let names: Vec<String> = all.map(|(n, _)| n.clone()).collect();
    if names.is_empty() {
        return Ok(());
    }
    let all: Result<Vec<One<'_>>, Refusal> = names.iter().map(|n| one(work, n)).collect();
    let mut all = all?;
    let mut trees: Vec<Tree> = all
        .iter_mut()
        .map(|o| std::mem::take(&mut o.tree))
        .collect();
    by_hand(work, &mut trees);
    // Only now: a gap is wider without a snapshot in it that `load` doesn't make.
    let most = format!("{GAP} IDs in a row");
    for (o, t) in all.iter().zip(&trees) {
        let on = work.called(&t.device);
        let mut other = other_ids(&t.subvolumes).iter();
        if let Some(why) = other.find_map(|s| by_id(&o.seen, s, &on, &most)) {
            return Err(why);
        }
    }
    commas(work, &trees)?;
    let flows = flow::all(work, &trees);
    trees.iter_mut().zip(flows).for_each(|(t, f)| t.flows = f);
    work.trees = trees;
    for (i, o) in all.iter().enumerate() {
        say(work, i, o);
    }
    let counted = mkfs::btrfs(work, &names)?;
    alone(work, &counted);
    lost(work);
    again(work);
    swap_files(work);
    env_block(work);
    Ok(())
}

/// One btrfs, and what is to be said of it.
struct One<'a> {
    tree: Tree,
    seen: Seen<'a>,
    /// Its places by fstab, in the order of the lines.
    lines: Vec<(String, String)>,
    root: Option<String>,
    /// The loader's files that name another subvolume than `root`.
    loaders: Vec<(String, String)>,
    default: Default,
    /// Whether the ID of the default subvolume is a new one.
    new_id: bool,
}

/// Why S can't be made with another ID than its old one: something goes by that.  MOST is
/// what `load` passes over.
fn by_id(seen: &Seen<'_>, s: &Subvolume, on: &str, most: &str) -> Option<Refusal> {
    let id = s.id?;
    let all = seen.all().into_iter();
    let mut all = all.filter(|(by, w)| by != LOG && by != RUNNING && w.id == s.id);
    let (by, _) = all.next()?;
    let text = format!(
        "{by} names {} of the btrfs on {on} by its ID, {id}, and that can't be given to a new \
         one: bko-holt passes over {most} at most",
        the(&s.path)
    );
    Some(Refusal::new("btrfs", text))
}

/// Takes the IDs from those of ALL, in the order of their IDs, for which `load` would have
/// to pass over too many.  Refuses that where something goes by one, and for DEFAULT.
fn ids(seen: &Seen<'_>, all: &mut [Subvolume], default: u64, on: &str) -> Result<(), Refusal> {
    let first = too_many(all);
    for s in &mut all[first..] {
        let most = format!("{BURNT} IDs in all here");
        if let Some(why) = by_id(seen, s, on, &most) {
            return Err(why);
        }
        if s.id == Some(default) {
            let text = format!(
                "{}, which has to be the default subvolume of the btrfs on {on}, had the ID \
                 {default}, and that can't be given to a new one: bko-holt passes over {most} \
                 at most",
                the(&s.path)
            );
            return Err(Refusal::new("btrfs", text));
        }
        s.id = None;
    }
    Ok(())
}

/// The btrfs on the device NAME.
fn one<'a>(work: &Work<'a>, name: &str) -> Result<One<'a>, Refusal> {
    let on = work.called(name);
    let mut seen = Seen::of(work, name)?;
    one_device(work, name, &seen)?;
    let (root, loaders) = root(&seen)?;
    let root = root.map(|(p, _)| p);
    let default = default(&seen, root.as_deref(), &on)?;
    // `load` finds the default one by its ID.
    let mut new_id = false;
    if !seen.ids.contains_key(&default.path) {
        let free = (FIRST..=u64::MAX).find(|n| !seen.ids.values().any(|m| m == n));
        seen.ids.insert(default.path.clone(), free.unwrap_or(FIRST));
        new_id = true;
    }
    let default_id = seen.ids[&default.path];

    let shown: BTreeMap<String, String> = seen
        .mounts
        .keys()
        .filter_map(|t| Some(((*t).to_string(), seen.shown(t)?)))
        .collect();
    let lines: Vec<(String, String)> = seen
        .lines
        .iter()
        .map(|(l, w)| {
            let path = seen.path(w).unwrap_or_else(|| {
                let own = root.clone().filter(|_| l.file == "/");
                own.unwrap_or_else(|| default.path.clone())
            });
            (l.file.clone(), path)
        })
        .collect();
    let hidden = seen.under.iter();
    let hidden: Vec<(String, String)> = hidden
        .filter_map(|(at, w)| Some(((*at).to_string(), seen.path(w)?)))
        .collect();
    let paths = lines.iter().map(|(_, p)| p).chain(shown.values());
    let paths = paths.chain(hidden.iter().map(|(_, p)| p));
    let paths = paths.chain(&root).chain([&default.path]);
    let paths: BTreeSet<&String> = paths.filter(|p| !p.is_empty()).collect();
    let mut subvolumes: Vec<Subvolume> = paths
        .into_iter()
        .map(|p| Subvolume {
            id: seen.ids.get(p).copied(),
            path: p.clone(),
        })
        .collect();
    subvolumes.sort_by_key(|s| (s.id.unwrap_or(u64::MAX), s.path.clone()));
    ids(&seen, &mut subvolumes, default_id, &on)?;
    subvolumes.sort_by_key(|s| (s.id.unwrap_or(u64::MAX), s.path.clone()));

    let mut shown_top = shown.iter().filter(|(_, p)| p.is_empty());
    let mut named_top = seen.lines.iter().filter(|(_, w)| w.id == Some(TOP));
    let top = if work.facts.mounts.here().is_some() {
        shown_top.any(|(at, _)| !in_run(work.facts, at))
    } else {
        named_top.any(|(l, _)| !in_run(work.facts, &l.file))
    };
    let tree = Tree {
        device: name.into(),
        top,
        subvolumes,
        default: default_id,
        shown,
        hidden,
        listed: lines.iter().cloned().collect(),
        ..Tree::default()
    };
    Ok(One {
        tree,
        seen,
        lines,
        root,
        loaders,
        default,
        new_id,
    })
}

/// Says all of ONE, number I.
fn say(work: &mut Work<'_>, i: usize, one: &One<'_>) {
    let tree = work.trees[i].clone();
    if let Some(c) = work.contents.get_mut(&tree.device) {
        // One that was only mounted by hand goes by a place that it has for the restore.
        if tree.listed.is_empty() && !c.mount.as_ref().is_some_and(|at| tree.by_hand.contains(at)) {
            let away = c
                .mount
                .as_ref()
                .is_some_and(|at| !tree.shown.contains_key(at));
            c.mount = tree
                .by_hand
                .first()
                .cloned()
                .or(c.mount.take().filter(|_| !away));
        }
        let first = c.mount.clone();
        let more = one.lines.iter().map(|(at, _)| at.clone());
        c.more = more.filter(|at| Some(at) != first.as_ref()).collect();
    }
    let on = work.called(&tree.device);
    values(work, i, &tree, &one.seen);
    say_default(work, i, &tree, &one.default, one.new_id);
    say_names(work, i, &tree, &one.seen.nameless);
    let moved = say_differs(work, i, &tree, &one.lines);
    say_loaders(work, &on, one.root.as_deref(), &one.loaders);
    say_unmade(work, i, &tree);
    say_empty(work, i, &tree, &one.lines, &moved);
}

/// Those of ALL from the first on that doesn't get its ID from `load`: it numbers them from
/// 256 on, and makes and deletes one for each ID that it passes over.  Behind a gap that is
/// too wide for that each one gets another ID.
fn other_ids(all: &[Subvolume]) -> &[Subvolume] {
    let mut next = FIRST;
    let first = all.iter().position(|s| {
        let Some(id) = s.id else { return false };
        let far = id < next || id - next > GAP;
        next = id.saturating_add(1);
        far
    });
    &all[first.unwrap_or(all.len())..]
}

/// How many of ALL get their old IDs before `load` had to pass over too many for the next
/// one.
fn too_many(all: &[Subvolume]) -> usize {
    let (mut next, mut burnt) = (FIRST, 0);
    let last = all.iter().position(|s| {
        let Some(id) = s.id else { return false };
        burnt += Some(id.saturating_sub(next))
            .filter(|n| *n <= GAP)
            .unwrap_or(0);
        next = id.saturating_add(1);
        burnt > BURNT
    });
    last.unwrap_or(all.len())
}

/// A mount point, without a slash at the end, and the subvolume there.
type At = (String, String);

/// What `load` does with a subvolume that somebody mounted at a place that no line of
/// fstab has.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    Mount,
    /// Nothing, as the mount named shows it at this very place.
    Through(String),
    /// Nothing, as the backup has its files from the place named too.
    Twice(String),
}

/// As `trim` in holt/src/load/unlisted.rs.
pub(super) fn trim(place: &str) -> &str {
    match place.trim_end_matches('/') {
        "" => "/",
        p => p,
    }
}

/// Whether the place AT is DIR or below it.
pub(super) fn is_below(at: &str, dir: &str) -> bool {
    dir == "/" || at == dir || (at.starts_with(dir) && at[dir.len()..].starts_with('/'))
}

/// Whether the subvolume PATH is OUTER, or somewhere in it: `under` in
/// holt/src/load/unlisted.rs.  The top level is empty, so `/`, which only a layout that
/// somebody edited can have, holds nothing.
pub(super) fn is_in(path: &str, outer: &str) -> bool {
    outer.is_empty() || (outer != "/" && is_below(path, outer))
}

/// The places where the subvolume PATH shows through one of MOUNTS that has it inside, and
/// which: the innermost first.  Not where another one of POINTS is on top of it.
fn shown_at(mounts: &[At], path: &str, points: &BTreeSet<String>) -> Vec<(String, String)> {
    let outer = mounts.iter().filter(|(_, o)| o != path && is_in(path, o));
    let mut outer: Vec<&At> = outer.collect();
    outer.sort_by_key(|(_, o)| std::cmp::Reverse(o.len()));
    let place = |(at, o): &At| {
        let rest = path[o.len()..].trim_start_matches('/');
        (format!("{}/{rest}", at.trim_end_matches('/')), at.clone())
    };
    let hidden = |(place, at): &(String, String)| {
        let mut all = points.iter();
        all.any(|p| p != at && is_below(p, at) && is_below(place, p))
    };
    outer
        .into_iter()
        .map(place)
        .filter(|p| !hidden(p))
        .collect()
}

/// What is mounted for the restore, and what the backup has.
#[derive(Default)]
struct Plan {
    /// Of one btrfs, what `load` mounts by fstab.
    mounts: Vec<At>,
    /// The same by lines that don't call it a btrfs, such as those with `auto`: there it
    /// doesn't see what is inside.
    others: Vec<At>,
    /// Of these, what the backup has files from.
    held: BTreeSet<String>,
    /// All mount points, also of other file systems.
    points: BTreeSet<String>,
}

impl Plan {
    /// What `load` does with ALL, in the order of their places: `unlisted_btrfs` in
    /// holt/src/load/unlisted.rs.  What it mounts is added to `mounts`.
    fn ways(&mut self, all: &[At]) -> Vec<Way> {
        self.held.extend(all.iter().map(|(at, _)| at.clone()));
        self.points.extend(all.iter().map(|(at, _)| at.clone()));
        self.points
            .extend(self.mounts.iter().map(|(at, _)| at.clone()));
        all.iter().map(|one| self.way(one)).collect()
    }

    fn way(&mut self, (at, path): &At) -> Way {
        let mut points = self.points.clone();
        points.remove(at);
        let shown = shown_at(&self.mounts, path, &points);
        if let Some((_, by)) = shown.iter().find(|(place, _)| place == at) {
            return Way::Through(by.clone());
        }
        let same = self.mounts.iter().chain(&self.others);
        let mut same = same.filter(|(_, p)| p == path);
        if let Some((first, _)) = same.find(|(m, _)| self.held.contains(m)) {
            return Way::Twice(first.clone());
        }
        let mut shown = shown.into_iter();
        if let Some((place, _)) = shown.find(|(_, by)| self.held.contains(by)) {
            return Way::Twice(place);
        }
        self.mounts.push((at.clone(), path.clone()));
        Way::Mount
    }
}

/// Whether L is a `noauto` line that wasn't mounted, as far as the layout can say it: its
/// list of mounts has nothing at that place, of any device that it has.  `load` leaves it out
/// where the layout says what the backup was made of, but not where the boot loader is.
/// `unmounted_kind` in holt/src/load/unlisted.rs, which leaves out one without `noauto` too:
/// for those see `forced`.
pub(super) fn idle(work: &Work<'_>, l: &FstabLine) -> bool {
    let has = |o: &str| l.options.split(',').any(|x| x == o);
    if !has("noauto") || has("x-systemd.automount") {
        return false;
    }
    let at = trim(&l.file);
    let boot = ["/boot", "/efi"].contains(&at) || at.starts_with("/boot/");
    let mut mounts = work.facts.mounts.here().into_iter().flatten();
    !boot && !mounts.any(|m| trim(&m.target) == at && work.device(&m.source).is_some())
}

/// Whether the log's list of mounts is whole.  One without `/` can't be.
fn whole_list(facts: &Facts) -> bool {
    let mounts = facts.mounts.here();
    mounts.is_some_and(|m| m.iter().any(|m| m.target == "/"))
}

/// What fstab doesn't have of the log's mounts, for all TREES.  `load` mounts those that
/// `storage.backup_sources` has, but not each; and one that it doesn't mount must not be
/// there, or `unpack` would look for it in vain.
fn by_hand(work: &Work<'_>, trees: &mut [Tree]) {
    let facts = work.facts;
    let lines = || facts.fstab.here().into_iter().flatten();
    let lines = || lines().filter(|l| l.file.starts_with('/'));
    let places: BTreeSet<String> = lines().map(|l| trim(&l.file).to_string()).collect();
    // One that a line has is the line's.
    let mut kept: Vec<Vec<At>> = Vec::new();
    for t in &*trees {
        let shown = t.shown.iter().map(|(at, p)| (trim(at), at, p));
        let shown = shown.filter(|(at, raw, _)| !places.contains(*at) && files_at(facts, raw) > 0);
        kept.push(
            shown
                .map(|(at, _, p)| (at.to_string(), p.clone()))
                .collect(),
        );
    }
    let all = kept.clone();
    let whole = whole_list(facts);
    for (t, all) in trees.iter_mut().zip(&all) {
        for (at, path) in &t.listed {
            let there = mounted(work, &t.device).any(|m| trim(&m.target) == trim(at));
            let line = lines().find(|l| l.file == *at);
            if whole && line.is_some_and(|l| idle(work, l)) {
                if slot(path).is_some() {
                    t.forced.insert(at.clone());
                    t.unheld.insert(at.clone());
                } else {
                    t.left.insert(at.clone());
                }
            }
            let nothing = (whole && !there) || files_at(facts, at) == 0;
            if at != "/" && nothing && all.iter().any(|(_, p)| is_in(p, path)) {
                t.unheld.insert(at.clone());
                if line.is_some_and(|l| l.options.split(',').all(|o| o != "noauto")) {
                    t.forced.insert(at.clone());
                }
            }
        }
    }
    let plan = |t: &Tree, kept: &[Vec<At>]| {
        let some = kept.iter().any(|k| !k.is_empty());
        let of = |l: &(&String, &String)| !some || !t.left.contains(l.0);
        let mounts = t.listed.iter().filter(of);
        let held = mounts.clone().filter(|(at, _)| !t.unheld.contains(*at));
        let more = kept.iter().flatten().map(|(at, _)| at.clone());
        let named = |at: &str| lines().any(|l| l.file == at && l.fstype == KIND);
        let (own, others) = mounts.partition(|(at, _)| named(at));
        let all = |all: Vec<(&String, &String)>| {
            let one = |(at, p): (&String, &String)| (trim(at).to_string(), p.clone());
            all.into_iter().map(one).collect()
        };
        Plan {
            held: held.map(|(at, _)| trim(at).to_string()).collect(),
            mounts: all(own),
            others: all(others),
            points: places.iter().cloned().chain(more).collect(),
        }
    };
    // What isn't mounted hides nothing, and then others can be reached.
    loop {
        let next = trees.iter().zip(&kept).map(|(t, own)| {
            let ways = plan(t, &kept).ways(own);
            let own = own.iter().zip(ways).filter(|(_, w)| *w == Way::Mount);
            own.map(|(at, _)| at.clone()).collect::<Vec<At>>()
        });
        let next: Vec<Vec<At>> = next.collect();
        if next == kept {
            break;
        }
        kept = next;
    }
    for ((t, own), all) in trees.iter_mut().zip(&kept).zip(&all) {
        let mut plan = plan(t, &kept);
        plan.ways(own);
        for (at, path) in all.iter().filter(|a| !own.contains(a)) {
            match plan.way(&(at.clone(), path.clone())) {
                Way::Through(by) => drop(t.through.insert(at.clone(), by)),
                Way::Twice(first) => drop(t.twice.insert(at.clone(), first)),
                // `verify` finds it if that isn't so.
                Way::Mount => t.by_hand.push(at.clone()),
            }
        }
        t.by_hand.extend(own.iter().map(|(at, _)| at.clone()));
    }
    if kept.iter().all(Vec::is_empty) {
        for t in &mut *trees {
            t.left.clear();
        }
    }
    // What the backup was made of, as `load` has it.
    let none = trees.iter().flat_map(|t| t.left.iter().chain(&t.unheld));
    let none: BTreeSet<&str> = none.map(|at| trim(at)).collect();
    let held = places.iter().filter(|at| !none.contains(at.as_str()));
    let held = held.chain(kept.iter().flatten().map(|(at, _)| at));
    let held: BTreeSet<String> = held.cloned().collect();
    for (t, own) in trees.iter_mut().zip(&kept) {
        let mut plan = plan(t, &kept);
        plan.ways(own);
        unmade(t, &plan.mounts, &held);
    }
}

/// `load` mounts what no line of fstab has with `subvol=`, and with a comma in the name
/// that fails when the disks are empty already.
fn commas(work: &Work<'_>, trees: &[Tree]) -> Result<(), Refusal> {
    for t in trees {
        let all = t
            .by_hand
            .iter()
            .filter_map(|at| Some((at, t.shown.get(at)?)));
        let mut odd = all.filter(|(_, p)| p.contains(','));
        if let Some((at, path)) = odd.next() {
            let text = format!(
                "{} of the btrfs on {} was mounted at {}, but not by {FSTAB}, and bko-holt can't \
                 mount one with a comma in its name",
                the(path),
                work.called(&t.device),
                show(at.as_bytes())
            );
            return Err(Refusal::new("btrfs", text));
        }
    }
    Ok(())
}

/// Mondo saves nothing of /run, whatever is mounted there: only a list of the user's (`-J`)
/// can have files there.
fn in_run(facts: &Facts, at: &str) -> bool {
    is_below(at, "/run") && files_at(facts, at) == 0
}

/// The snapshot of Snapper's that the subvolume PATH is, or is in.
fn slot(path: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(i) = path[from..].find(".snapshots/") {
        let i = from + i;
        from = i + ".snapshots/".len();
        let (number, rest) = path[from..].split_once('/')?;
        let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        let own = i == 0 || path[..i].ends_with('/');
        if own && digits && (rest == "snapshot" || rest.starts_with("snapshot/")) {
            return Some(&path[..from + number.len() + "/snapshot".len()]);
        }
    }
    None
}

/// Whether PATH is that of a snapshot of Timeshift's: `timeshift_snapshot` in
/// holt/src/load/commands.rs.
pub(super) fn timeshift(path: &str) -> bool {
    let rest = path.strip_prefix("timeshift-btrfs/snapshots/");
    let parts = rest.and_then(|r| r.split_once('/'));
    parts.is_some_and(|(name, sub)| !name.is_empty() && sub.starts_with('@') && !sub.contains('/'))
}

/// Takes from T the snapshots of Snapper's that `load` doesn't mount: it would leave them
/// to a restore from a repository of restic's, which makes them there (`plan_among` in
/// holt/src/load/shared.rs).  And those of Timeshift's that aren't in the backup: `load`,
/// with MOUNTS, makes none that is empty.  Something is mounted at each of POINTS.
fn unmade(t: &mut Tree, mounts: &[At], points: &BTreeSet<String>) {
    let empty = |s: &Subvolume| {
        let there = mounts.iter().any(|(_, p)| *p == s.path);
        let is = timeshift(&s.path) && !there && s.id != Some(t.default);
        is && shown_at(mounts, &s.path, points).is_empty()
    };
    let (gone, all) = t.subvolumes.iter().cloned().partition(empty);
    t.subvolumes = all;
    let gone: Vec<Subvolume> = gone;
    t.gone = gone.into_iter().map(|s| s.path).collect();
    let listed = t.listed.iter().filter(|(at, _)| !t.left.contains(*at));
    let hand = t.by_hand.iter().filter_map(|at| t.shown.get(at));
    let mounted: BTreeSet<&String> = listed.map(|(_, p)| p).chain(hand).collect();
    let gone = |s: &Subvolume| {
        let own = slot(&s.path).filter(|_| s.id != Some(t.default));
        own.is_some_and(|own| !mounted.iter().any(|m| is_below(m, own)))
    };
    let (gone, all) = t.subvolumes.iter().cloned().partition(gone);
    t.subvolumes = all;
    let gone: Vec<Subvolume> = gone;
    t.unmade = gone.into_iter().map(|s| s.path).collect();
}

fn path_of(i: usize, what: &str) -> String {
    format!("/storage/btrfs/{i}/{what}")
}

/// Where the values of TREE, number I, are from.
fn values(work: &mut Work<'_>, i: usize, tree: &Tree, seen: &Seen<'_>) {
    work.marks
        .value(path_of(i, "uuid"), Whence::Derived, "the file system's own");
    for (j, s) in tree.subvolumes.iter().enumerate() {
        if seen.nameless.contains(&s.path) {
            continue;
        }
        let of = |w: &Which| seen.path(w).as_ref() == Some(&s.path);
        let hidden = tree.hidden.iter().map(|(_, p)| p);
        let logged = tree.shown.values().chain(hidden).any(|p| *p == s.path);
        let line = seen.lines.iter().any(|(_, w)| of(w));
        let at = path_of(i, &format!("subvolumes/{j}/path"));
        let by: &[&'static str] = if logged && line { &["mount"] } else { &[] };
        if line {
            work.marks.checked(at, Whence::File, FSTAB, by);
        } else if logged {
            work.marks.value(at, Whence::Log, LOG);
        } else {
            let mut all = seen.loaders.iter().filter(|(_, w)| of(w));
            let from = all.next().map_or(RUNNING, |(what, _)| what);
            work.marks.value(at, Whence::File, from);
        }
    }
}

fn say_default(work: &mut Work<'_>, i: usize, tree: &Tree, d: &Default, new_id: bool) {
    let at = path_of(i, "default_subvolume/id");
    let on = work.called(&tree.device);
    let mut paths = vec![at];
    let new = if new_id {
        let own = tree.subvolumes.iter().position(|s| s.path == d.path);
        paths.extend(own.map(|j| path_of(i, &format!("subvolumes/{j}/id"))));
        ", a new number"
    } else {
        ""
    };
    let risk = if d.level == Level::Start {
        "if it was another one, the kernel or its initramfs looks for / in the wrong subvolume"
    } else {
        "a mount that names no subvolume shows other files than on the old machine.  `btrfs \
         subvolume set-default` changes it, also later"
    };
    let words = Words {
        what: format!(
            "the default subvolume of the btrfs on {on}: {} (ID {}{new})",
            called(&d.path),
            tree.default
        ),
        why: d.why.clone(),
        risk: risk.into(),
        level: Some(d.level),
        ..Words::default()
    };
    let from = if tree.default == TOP {
        (Whence::Default, "mkfs.btrfs")
    } else {
        (Whence::Derived, "where / was")
    };
    work.marks.guess("btrfs_default", paths, from, words);
}

/// Subvolumes that every record names by the ID alone.
fn say_names(work: &mut Work<'_>, i: usize, tree: &Tree, nameless: &BTreeSet<String>) {
    let all = tree.subvolumes.iter().enumerate();
    let all: Vec<_> = all.filter(|(_, s)| nameless.contains(&s.path)).collect();
    if all.is_empty() {
        return;
    }
    let paths = all.iter();
    let paths = paths.map(|(j, _)| path_of(i, &format!("subvolumes/{j}/path")));
    let paths = paths.collect();
    let list: Vec<&str> = all.iter().map(|(_, s)| s.path.as_str()).collect();
    let words = Words {
        what: format!(
            "the names of subvolumes on {}: {}",
            work.called(&tree.device),
            list.join(", ")
        ),
        why: "every record that has them has only their IDs, which they get again".into(),
        risk: "what names one by its old name doesn't find it.  `mv` renames it, also later".into(),
        ..Words::default()
    };
    let from = (Whence::Derived, super::make::MADE_UP);
    work.marks.guess("btrfs_names", paths, from, words);
}

/// What becomes of the files that the backup has of the subvolume PATH from another place
/// than AT.
fn elsewhere(tree: &Tree, path: &str, at: &str) -> Option<String> {
    let show = |f: &Flow| show(f.at.as_bytes());
    if let Some(f) = tree.from(path).find(|f| f.stays()) {
        return Some(format!("gets its files from {}", show(f)));
    }
    if let Some(f) = tree.from(path).find(|f| tree.plain(f)) {
        return Some(format!(
            "has its files in the backup from {}, where they become plain files",
            show(f)
        ));
    }
    let f = tree.from(path).find(|f| f.at != trim(at))?;
    let to = f.to.as_ref().filter(|to| to.on == tree.device);
    Some(format!(
        "has its files in the backup from {}, and they go into {}",
        show(f),
        to.map_or("another file system".into(), |to| called(&to.path))
    ))
}

/// ALL as people write a list, the first few of them.
fn list(all: &[String]) -> String {
    const MOST: usize = 5;
    match all {
        [first @ .., last] if !first.is_empty() && all.len() <= MOST => {
            format!("{} and {last}", first.join(", "))
        }
        all if all.len() > MOST => format!("{} and more", all[..MOST].join(", ")),
        all => all.join(", "),
    }
}

/// That more goes into the subvolume TO than what the backup has from AT.
fn mixed(tree: &Tree, to: &str, at: &str) -> String {
    let own = tree.flow(at);
    if own.is_none_or(|f| f.files == Some(false)) {
        return String::new();
    }
    let own = own.and_then(|f| f.from.as_ref());
    let some = |f: &&Flow| f.files == Some(true) || (f.files.is_none() && f.stays());
    let all = tree.into(to).filter(some);
    let all = all.filter(|f| f.at != trim(at) && f.from.as_ref() != own);
    let all: Vec<String> = all.map(|f| show(f.at.as_bytes())).collect();
    if all.is_empty() {
        return String::new();
    }
    format!(
        ".  What the backup has from {} goes into {} too, so that the files are mixed there: of \
         two with one name the one that comes later in the backup stays",
        list(&all),
        called(to)
    )
}

/// What the files of FROM were in: a subvolume of TREE's, or another file system.
fn source(work: &Work<'_>, tree: &Tree, from: &Spot) -> String {
    if from.on == tree.device {
        let outer = tree.subvolumes.iter().map(|s| s.path.as_str());
        let outer = outer.filter(|p| is_below(&from.path, p));
        let outer = outer.max_by_key(|p| p.len()).unwrap_or("");
        return if tree.is_top(from) {
            the(&from.path)
        } else {
            format!("a directory of {}", the(outer))
        };
    }
    if work.contents.contains_key(&from.on) {
        work.called(&from.on)
    } else {
        show(from.on.as_bytes())
    }
}

/// What becomes of the subvolume PATH, whose place AT the files of another one go into.
fn own(tree: &Tree, path: &str, at: &str) -> String {
    match elsewhere(tree, path, at) {
        Some(text) => format!("{} {text}", called(path)),
        None => format!("what was in {} isn't in the backup", called(path)),
    }
}

/// And of the one that was at AT.
fn was(tree: &Tree, path: &str, at: &str) -> String {
    match elsewhere(tree, path, at) {
        Some(text) => format!("{} {text}", called(path)),
        None => format!("{} doesn't get its files back", called(path)),
    }
}

/// Where a subvolume shows in what is mounted for the restore, and the backup has other
/// files from there: that one, and the texts.  Not at a place of LINES, those of fstab, that
/// is mounted itself.  Adds to MOVED those that are concerned.
fn nested<'a>(
    work: &Work<'_>,
    tree: &'a Tree,
    lines: &[(String, String)],
    moved: &mut BTreeSet<String>,
) -> Vec<(&'a String, String, String)> {
    let on = work.called(&tree.device);
    let mut all = Vec::new();
    let line = |f: &Flow| {
        let mut lines = lines.iter().filter(|(at, _)| !tree.left.contains(at));
        lines.any(|(at, _)| trim(at) == f.at)
    };
    let nested = tree.flows.iter().filter(|f| !f.stays() && !line(f));
    for f in nested.filter(|f| f.files == Some(true)) {
        let (Some(from), Some(to)) = (&f.from, &f.to) else {
            continue;
        };
        if to.on != tree.device || !tree.is_top(to) {
            continue;
        }
        moved.insert(to.path.clone());
        let same = from.on == tree.device;
        let what = format!(
            "the files that the backup has from {} were {} {}, and go into {} of the btrfs on \
             {on}, which is there for the restore",
            show(f.at.as_bytes()),
            if same { "in" } else { "on" },
            source(work, tree, from),
            the(&to.path)
        );
        let mut risk = own(tree, &to.path, &f.at);
        if same && tree.is_top(from) {
            moved.insert(from.path.clone());
            risk = format!("{risk}, and {}", was(tree, &from.path, &f.at));
        }
        all.push((&to.path, what, risk + &mixed(tree, &to.path, &f.at)));
    }
    all
}

/// Where the backup has files that go into another subvolume than they were in: where
/// fstab, with LINES, has another one, and where one shows in what is mounted for the
/// restore.  Returns those that are concerned.
fn say_differs(
    work: &mut Work<'_>,
    i: usize,
    tree: &Tree,
    lines: &[(String, String)],
) -> BTreeSet<String> {
    let facts = work.facts;
    let whole = whole_list(facts);
    let on = work.called(&tree.device);
    let mut moved = BTreeSet::new();
    let mut all = Vec::new();
    for (at, now) in lines {
        let shown = show(at.as_bytes());
        let go = format!("the files that the backup has from {shown} go into that");
        let there = mounted(work, &tree.device).any(|m| m.target == *at);
        if let Some(before) = tree.shown.get(at).filter(|p| *p != now) {
            moved.extend([before.clone(), now.clone()]);
            let what = format!(
                "{shown} was {} of the btrfs on {on}, and {FSTAB} has {} there: {go}",
                the(before),
                the(now)
            );
            let risk = format!("{}, and {}", own(tree, now, at), was(tree, before, at));
            all.push((now, what, risk + &mixed(tree, now, at)));
            continue;
        }
        // What `load` doesn't mount leaves the files where they were.
        let some = whole && !tree.left.contains(at) && files_at(facts, at) > 0;
        let flow = tree.flow(at).filter(|f| some && !f.stays());
        let Some((flow, from)) = flow.and_then(|f| Some((f, f.from.as_ref()?))) else {
            continue;
        };
        moved.insert(now.clone());
        let has = format!("{FSTAB} has {}", the(now));
        let (what, risk) = if flow.by == trim(at) {
            let before = source(work, tree, from);
            let what = if there {
                format!("{shown} was {before}, on top of the btrfs on {on}, and {has} there: {go}")
            } else {
                format!("{shown} was {before}, and {has} of the btrfs on {on} there: {go}")
            };
            (what, own(tree, now, at))
        } else if there {
            let by = show(flow.by.as_bytes());
            let what = format!(
                "what was mounted at {by} hid {shown}, and {has} of the btrfs on {on} there: {go}"
            );
            (
                what,
                format!("they were in that, and {}", own(tree, now, at)),
            )
        } else {
            let what = format!(
                "nothing of the btrfs on {on} was mounted at {shown}, and {has} there: {go}"
            );
            (
                what,
                format!(
                    "they were in the file system above, and {}",
                    own(tree, now, at)
                ),
            )
        };
        let risk = match from {
            f if f.on == tree.device && tree.is_top(f) && f.path != *now => {
                moved.insert(f.path.clone());
                format!("{risk}, and {}", was(tree, &f.path, at))
            }
            _ => risk,
        };
        all.push((now, what, risk + &mixed(tree, now, at)));
    }
    all.extend(nested(work, tree, lines, &mut moved));
    for (now, what, risk) in all {
        let words = Words {
            what,
            why: format!("the restored system mounts what {FSTAB} says, and so does `load`"),
            risk,
            ..Words::default()
        };
        let own = tree.subvolumes.iter().position(|s| s.path == *now);
        let own = own.map(|j| path_of(i, &format!("subvolumes/{j}/path")));
        let from = (Whence::File, FSTAB);
        let paths = own.into_iter().collect();
        work.marks
            .open("subvolume_differs", OpenKind::Guess, paths, from, words);
    }
    moved
}

/// OTHERS are loader's files that name another subvolume than ROOT for `/`.
fn say_loaders(work: &mut Work<'_>, on: &str, root: Option<&str>, others: &[(String, String)]) {
    let (Some(root), Some(_)) = (root, others.first()) else {
        return;
    };
    let one = |(what, path): &(String, String)| format!("{what} has {}", the(path));
    let list: Vec<String> = others.iter().take(5).map(one).collect();
    let more = if others.len() > list.len() {
        ", and more"
    } else {
        ""
    };
    let words = Words {
        what: format!(
            "/ is {} of the btrfs on {on}, but not for each entry of the boot menu: {}{more}",
            the(root),
            list.join(", ")
        ),
        why: "the records name more than one for /, and the files go into one".into(),
        risk: "an entry with another one finds no system there: choose one that has this one"
            .into(),
        level: Some(Level::Start),
        ..Words::default()
    };
    let from = (Whence::File, "the loader's files");
    work.marks
        .left_out("subvolume_differs", Vec::new(), from, words);
}

/// Subvolumes that the records name and that come back as directories.
fn say_unmade(work: &mut Work<'_>, i: usize, tree: &Tree) {
    if tree.unmade.is_empty() {
        return;
    }
    let all: Vec<String> = tree.unmade.iter().map(|p| called(p)).collect();
    let words = Words {
        what: format!(
            "on {} these snapshots come back as directories with their files, not as \
             subvolumes: {}",
            work.called(&tree.device),
            all.join(", ")
        ),
        why: "they are where Snapper makes its own, nothing in /etc/fstab mounts them, and \
              bko-holt makes such ones only from a repository of restic's"
            .into(),
        risk: "Snapper doesn't find them, and their files take their room once more".into(),
        ..Words::default()
    };
    let from = (Whence::Log, LOG);
    let paths = vec![path_of(i, "subvolumes")];
    work.marks.left_out("subvolume_differs", paths, from, words);
}

/// Why the subvolume PATH, which was mounted at AT or is to be there, gets none of its
/// files, and what to do.  LATER is where the backup has some of it, which become plain
/// files.
fn why_empty(
    facts: &Facts,
    tree: &Tree,
    path: &str,
    at: &str,
    later: Option<&Flow>,
) -> [String; 2] {
    let show = |at: &str| show(at.as_bytes());
    // Its places for the restore, first one that was another's during the backup.
    let mut places: Vec<&Flow> = tree.into(path).collect();
    places.sort_by_key(|f| f.stays());
    let first = places.first();
    let by = first.filter(|f| !f.stays() && !f.by.is_empty());
    if let Some(later) = later {
        let from = show(&later.at);
        let why = match (by, first) {
            (Some(f), _) => format!(
                "its own place, {}, was hidden during the backup by what was mounted at {}, and \
                 what the backup has of it from {from} becomes plain files there",
                show(&f.at),
                show(&f.by)
            ),
            (None, Some(f)) => format!(
                "the backup has nothing from {}, and what it has of it from {from} becomes plain \
                 files there",
                show(&f.at)
            ),
            (None, None) => {
                format!("what the backup has of it from {from} becomes plain files there")
            }
        };
        // Of what hid it: nobody counts the files of a directory.
        let rest = by.filter(|f| f.files.is_none()).map_or(String::new(), |f| {
            format!(
                ".  If that had a directory where {} is, its files go into this subvolume",
                show(&f.at)
            )
        });
        let risk = "nothing is gone, but the restored system looks for these files elsewhere: \
                    then move them";
        return [why + &rest, risk.into()];
    }
    let hidden = tree.hidden.iter().find(|(_, p)| p == path);
    let hidden = hidden.filter(|_| !tree.shown.values().any(|p| p == path));
    if let Some((at, _)) = hidden {
        let by = tree.flow(at).map_or(at, |f| &f.by);
        let why = format!(
            "it was hidden during the backup by what was mounted at {}, so the backup has \
             nothing of it",
            show(by)
        );
        return [why, fs::LOST.into()];
    }
    let known = facts.mounts.here().is_some();
    if known && !tree.shown.values().any(|p| p == path) {
        let there = tree.flow(at).is_some_and(|f| f.by == trim(at));
        if !there {
            let why = "it wasn't mounted during the backup, so the backup has nothing of it";
            return [why.into(), fs::LOST.into()];
        }
    }
    let (why, risk) = fs::why_empty(facts, at);
    [why, risk.into()]
}

/// Subvolumes that are made, and of which the backup has nothing.  MOVED were told
/// of before.
fn say_empty(
    work: &mut Work<'_>,
    i: usize,
    tree: &Tree,
    lines: &[(String, String)],
    moved: &BTreeSet<String>,
) {
    let facts = work.facts;
    let mut all = Vec::new();
    let made = tree.subvolumes.iter().enumerate();
    let made = made.map(|(j, s)| (Some(j), s.path.as_str()));
    let gone = tree.gone.iter().map(|p| (None, p.as_str()));
    for (j, path) in made.chain([(None, "")]).chain(gone) {
        let own = |(_, p): &(&String, &String)| *p == path;
        let shown = tree.shown.iter().filter(own).map(|(at, _)| at);
        // Nobody looks for the top level's files in /run: `lost` has them.
        let shown = shown.filter(|at| !path.is_empty() || !in_run(facts, at));
        let hidden = tree.hidden.iter().map(|(at, p)| (at, p));
        let hidden = hidden.filter(own).map(|(at, _)| at);
        let listed = lines.iter().map(|(at, p)| (at, p));
        let listed = listed.filter(own).map(|(at, _)| at);
        let Some(at) = shown.chain(hidden).chain(listed).next() else {
            continue;
        };
        let mine: Vec<&Flow> = tree.from(path).collect();
        let later = mine.first().copied();
        if mine.iter().any(|f| f.stays()) {
            continue;
        }
        if j.is_none() && !path.is_empty() {
            let why = "it is a snapshot of Timeshift's that nothing mounts for the restore, and \
                       bko-holt makes no empty one";
            let risk = elsewhere(tree, path, "").map(|t| format!("{} {t}", called(path)));
            let risk = risk.unwrap_or_else(|| fs::LOST.into());
            all.push((j, path, at.clone(), why.into(), risk));
            continue;
        }
        // One of them is told of here or was before; more are second copies.
        if let Some(f) = mine.iter().find(|f| tree.plain(f)) {
            work.trees[i].only.insert(f.at.clone());
        }
        if !moved.contains(path) {
            let [why, risk] = why_empty(facts, tree, path, at, later);
            all.push((j, path, at.clone(), why, risk));
        }
    }
    for (j, path, at, why, risk) in all {
        let on = format!("{} ({})", work.called(&tree.device), show(at.as_bytes()));
        let gone = tree.gone.iter().any(|p| p == path);
        let words = Words {
            what: match j {
                Some(_) => format!("{on} gets a new, empty subvolume {}", called(path)),
                None if gone => format!("{on} doesn't get the subvolume {}", called(path)),
                None => format!("{on} is made, but its top level stays empty"),
            },
            why,
            risk,
            ..Words::default()
        };
        let whole = if gone { "subvolumes" } else { "uuid" };
        let paths = vec![path_of(
            i,
            &j.map_or(whole.into(), |j| format!("subvolumes/{j}")),
        )];
        let from = (Whence::File, FSTAB);
        work.marks.left_out("mount_empty", paths, from, words);
    }
}

/// Whether PART is the name of a partition on DISK: `sda1` or `nvme0n1p1`.
fn is_part_of(part: &str, disk: &str) -> bool {
    let rest = part.strip_prefix(disk).unwrap_or_default();
    let rest = rest.strip_prefix('p').unwrap_or(rest);
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

/// The disks, partitions and volumes that nothing in the backup says anything of, and that
/// a btrfs could have been on as well.  Their type says little: btrfs asks for none.
/// `None`: the log's list of disks is missing.
fn unknown_devices(work: &Work<'_>) -> Option<Vec<String>> {
    /// No file system is there, or only a FAT.
    const NEVER: [&str; 4] = [
        "EFI System",
        "BIOS boot",
        "PowerPC PReP boot",
        "Microsoft reserved",
    ];
    let facts = work.facts;
    let disks = facts.fdisk.here().filter(|d| !d.is_empty())?;
    let mounts = facts.mounts.here().into_iter().flatten().map(|m| &m.source);
    let df = facts.df.here().into_iter().flatten().map(|d| &d.device);
    let swaps = facts.swaps.here().into_iter().flatten().map(|s| &s.path);
    let rows = facts.mountlist.here().into_iter().flatten();
    let pvs = facts.lvm_commands.here().into_iter().flat_map(|c| &c.pvs);
    let used: BTreeSet<Cow<'_, str>> = mounts
        .chain(df)
        .chain(swaps)
        .chain(rows.map(|r| &r.device))
        .chain(pvs)
        .map(|d| volumes::unlinked(d))
        .collect();
    let content = |device: &str| {
        let name = work.device(device);
        name.is_some_and(|n| work.contents.contains_key(&n))
    };
    let none = |device: &str| !used.contains(device) && !content(device);
    // LVM's file has the name that a PV had when it was written.
    let groups = facts.lvm_backups.values().filter_map(Found::here);
    let hints = groups.flat_map(|t| t.group.arr_at(&["physical_volumes"]));
    let hints: BTreeSet<&str> = hints.filter_map(|p| p.get_str("device_hint")).collect();
    let number = |p: &Part| {
        p.device
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse()
    };
    let can = |d: &Disk, p: &Part| match &p.kind {
        PartKind::Mbr(t) => match t {
            // Others are in it, if there are any.
            0x05 | 0x0f | 0x85 => !d.parts.iter().any(|p| number(p).is_ok_and(|n: u32| n > 4)),
            // An ESP, and what GRUB is in on a PowerPC.
            0xef | 0x41 => false,
            0x8e => !hints.contains(&p.device[..]),
            _ => true,
        },
        PartKind::Gpt(n) if n == "Linux LVM" => !hints.contains(&p.device[..]),
        PartKind::Gpt(n) => !NEVER.contains(&&n[..]),
    };
    let odd = |name: &str| {
        let not = ["dm-", "loop", "zram", "md", "sr", "ram", "fd", "mtd"];
        !not.iter().any(|n| name.starts_with(n))
    };
    let mut out = Vec::new();
    for d in disks {
        let name = d.device.strip_prefix("/dev/").unwrap_or(&d.device);
        if !odd(name) {
            continue;
        }
        if d.parts.is_empty() && none(&d.device) {
            out.push(show(name.as_bytes()));
        }
        let parts = d.parts.iter().filter(|p| can(d, p) && none(&p.device));
        out.extend(parts.map(|p| show(p.device.trim_start_matches("/dev/").as_bytes())));
    }
    // What that list lacks the kernel's own can have.
    let listed: BTreeSet<&str> = disks
        .iter()
        .flat_map(|d| d.parts.iter().map(|p| &p.device).chain([&d.device]))
        .map(|d| d.strip_prefix("/dev/").unwrap_or(d))
        .collect();
    let all = || facts.partitions.here().into_iter().flatten();
    for (name, kib) in all() {
        let whole = all().any(|(n, _)| n != name && is_part_of(n, name));
        let new = !listed.contains(&name[..]) && odd(name) && none(&format!("/dev/{name}"));
        // An extended partition has 1 KiB there.
        if new && !whole && *kib > 1 {
            out.push(show(name.as_bytes()));
        }
    }
    Some(out)
}

/// That the device of each btrfs is its only one: where the log can't show that it
/// was.  COUNTED is what `df` has of each.
fn alone(work: &mut Work<'_>, counted: &BTreeMap<String, Counted>) {
    const SEVERAL: &str = "a btrfs can be on several devices, and no record would say so";
    let less = |t: &Tree| match counted.get(&t.device) {
        Some(Counted::Less(total, had)) => Some((*total, *had)),
        _ => None,
    };
    let mut all: Vec<usize> = (0..work.trees.len()).collect();
    let mut why = match unknown_devices(work) {
        Some(none) if none.is_empty() => {
            all.retain(|i| less(&work.trees[*i]).is_some());
            SEVERAL.into()
        }
        Some(some) => format!(
            "{SEVERAL}.  There was something that nothing in the backup knows: {}",
            some.join(", ")
        ),
        None => format!("{SEVERAL} but the log's list of disks, which is missing or can't be used"),
    };
    if all.is_empty() {
        return;
    }
    for (t, (total, had)) in work.trees.iter().filter_map(|t| Some((t, less(t)?))) {
        why = format!(
            "{why}.  `df` in Mondo's log counts {} KiB on {}, which had {} KiB: the btrfs was \
             smaller than that, or it had everything twice, on two devices",
            total / 1024,
            work.called(&t.device),
            had / 1024
        );
    }
    let on = all.iter().map(|i| work.called(&work.trees[*i].device));
    let on: Vec<String> = on.collect();
    let paths = all.iter().map(|i| path_of(*i, "devices")).collect();
    let words = Words {
        what: format!("the btrfs on {} is made on that alone", on.join(", ")),
        why,
        risk: "if there was another device, the files may not fit on this one, and nothing is on \
               two disks any more"
            .into(),
        ..Words::default()
    };
    let from = (Whence::Record, "mountlist.txt");
    work.marks.guess("btrfs_devices", paths, from, words);
}

/// What of a btrfs no record of Mondo's has.
fn lost(work: &mut Work<'_>) {
    let mut parts = Vec::new();
    let mut paths = Vec::new();
    // Where nothing showed the top level.
    let mut beside = Vec::new();
    for (i, t) in work.trees.iter().enumerate() {
        paths.push(path_of(i, "subvolumes"));
        paths.push(path_of(i, "quota_enabled"));
        paths.push(path_of(i, "qgroups"));
        let on = work.called(&t.device);
        let own = t.subvolumes.iter().map(|s| {
            let id = s.id.map(|id| format!(" (ID {id})")).unwrap_or_default();
            called(&s.path) + &id
        });
        let own: Vec<String> = own.collect();
        let mut text = if own.is_empty() {
            format!("on {on} no subvolume is made")
        } else {
            format!("on {on} only these subvolumes are made: {}", own.join(", "))
        };
        let new = t.subvolumes.iter().filter(|s| s.id.is_none());
        let mut new: Vec<String> = new.map(|s| called(&s.path)).collect();
        let other = other_ids(&t.subvolumes).iter();
        let other = other.filter(|s| s.id.is_some());
        new.extend(other.map(|s| called(&s.path)));
        if !new.is_empty() {
            text = format!("{text}, with new IDs for {}", new.join(", "));
        }
        parts.push(text);
        if !t.top {
            beside.push(on);
        }
    }
    let beside = if beside.is_empty() {
        String::new()
    } else {
        format!(
            ".  Nor are the files that lay beside the subvolumes, in the top level itself, since \
             no record has that mounted on {}: such as those in Timeshift's directory \
             timeshift-btrfs",
            beside.join(", ")
        )
    };
    let words = Words {
        what: format!(
            "{}.  Any other one that could be reached from / comes back as a directory with its \
             files, a snapshot as one more copy of them; one that couldn't isn't in the \
             backup{beside}",
            parts.join("; ")
        ),
        why: "Mondo saves files, and records no subvolumes; these are the ones that something \
              mounts"
            .into(),
        risk: "gone are snapshots as such, and which subvolumes were read-only, quotas, settings \
               such as `chattr +C`, and what files shared.  Snapper, Docker or `btrfs send` don't \
               find what they made"
            .into(),
        ..Words::default()
    };
    let from = (Whence::Record, super::make::NO_RECORD);
    work.marks.left_out("btrfs_lost", paths, from, words);
}

/// What was mounted by hand, and what the backup has two times.
fn again(work: &mut Work<'_>) {
    let facts = work.facts;
    let mut notes = Vec::new();
    for t in &work.trees {
        let on = work.called(&t.device);
        for (at, path) in t.shown.iter().map(|(at, p)| (trim(at), p)) {
            let by_hand = t.by_hand.iter().any(|b| b == at);
            let text = if by_hand {
                "`load` mounts it there for the restore, so that its files go into it, and the \
                 restored system doesn't.  If only a directory of it was there, its files come \
                 out too high up in it: no record tells the two apart"
                    .to_string()
            } else if let Some(by) = t.through.get(at) {
                format!(
                    "that is its own place, where it is there through {} too, and its files go \
                     into it by that",
                    show(by.as_bytes())
                )
            } else {
                continue;
            };
            notes.push((
                "mounted_by_hand",
                format!(
                    "{} of the btrfs on {on} was mounted at {}, but not by {FSTAB}: {text}",
                    the(path),
                    show(at.as_bytes())
                ),
            ));
        }
        // What is mounted for the restore too, as it was.
        let stays = |at: &str, path: &str| t.from(path).any(|f| f.at == trim(at) && f.stays());
        let of = |at: &String| t.by_hand.iter().any(|b| b == trim(at)) || t.listed.contains_key(at);
        let all = t.shown.iter().filter(|(at, p)| of(at) && stays(at, p));
        let all: Vec<At> = all
            .map(|(at, p)| (trim(at).to_string(), p.clone()))
            .collect();
        for one in all.iter().filter(|(at, _)| files_at(facts, at) > 0) {
            let (at, path) = one;
            let again = |(o, p): &&At| {
                // Of two that are the same one is enough.
                let same = p == path && o > at;
                let mut inner =
                    shown_at(std::slice::from_ref(one), p, &BTreeSet::new()).into_iter();
                same || inner.any(|(place, _)| place != *o && stays(&place, p))
            };
            let others = all.iter().filter(again);
            let others: Vec<String> = others.map(|(o, _)| show(o.as_bytes())).collect();
            if !others.is_empty() {
                notes.push((
                    "mounted_twice",
                    format!(
                        "{} of the btrfs on {on}, at {}, has what is at {} too: the backup has \
                         these files twice, and they are restored twice, to the same place",
                        the(path),
                        show(at.as_bytes()),
                        others.join(", ")
                    ),
                ));
            }
        }
    }
    for (code, text) in notes {
        work.marks.note(code, text);
    }
}

/// GRUB from 2.14 on notes what its grubenv can't hold in the first MiB of a btrfs,
/// where no file is, and grubenv says so.  A new btrfs has nothing there, and GRUB would
/// complain at each start.
fn env_block(work: &mut Work<'_>) {
    /// What `load` writes one for.
    const PLACE: &str = "512+1";
    let facts = work.facts;
    let block = match &facts.env_block {
        Found::Here(block) => Some(block),
        Found::Bad(_) => None,
        Found::Absent => return,
    };
    let Some(name) = holds(work, "/boot/grub/grubenv").cloned() else {
        return;
    };
    let made = block.is_some_and(|b| b == PLACE);
    let Some(c) = work.contents.get_mut(&name).filter(|c| c.kind == KIND) else {
        return;
    };
    c.env_block = made;
    let on = work.called(&name);
    let (what, why) = match block {
        Some(_) if made => (
            format!("GRUB's own block in the btrfs on {on} is made empty"),
            "grubenv says that there is one, and Mondo saves files alone".to_string(),
        ),
        Some(b) => (
            format!("GRUB's own block in the btrfs on {on} isn't made"),
            format!(
                "grubenv has it at {}, and bko-holt makes one at {PLACE} alone",
                show(b.as_bytes())
            ),
        ),
        None => (
            format!("GRUB's own block in the btrfs on {on} isn't made, if there was one"),
            "grubenv, which says so, can't be read".into(),
        ),
    };
    let risk = if made {
        "gone is what GRUB noted there at a start, such as the entry for the next one"
    } else {
        "GRUB can complain at each start that its environment block is invalid"
    };
    let words = Words {
        what,
        why,
        risk: risk.into(),
        ..Words::default()
    };
    let at = work.path(&name);
    let paths = vec![format!("{at}/content/grub_env_block")];
    let from = (Whence::Record, super::make::NO_RECORD);
    work.marks.left_out("grub_env", paths, from, words);
}

/// The device that the file PATH of the restored system is on.
fn holds<'w>(work: &'w Work<'_>, path: &str) -> Option<&'w String> {
    let mut best: Option<(&String, usize)> = None;
    let mut add = |name, at: &str| {
        let at = at.trim_end_matches('/');
        let in_it = path.strip_prefix(at).is_some_and(|r| r.starts_with('/'));
        if in_it && best.is_none_or(|(_, n)| at.len() > n) {
            best = Some((name, at.len()));
        }
    };
    for (name, c) in &work.contents {
        c.mounts().for_each(|at| add(name, at));
    }
    for t in &work.trees {
        t.by_hand.iter().for_each(|at| add(&t.device, at));
    }
    best.map(|b| b.0)
}

/// Swap files on a btrfs: the kernel takes one only with an attribute that no archive
/// has.
fn swap_files(work: &mut Work<'_>) {
    let facts = work.facts;
    let file = |p: &&String| p.starts_with('/') && !p.starts_with("/dev/");
    let lines = facts.fstab.here().into_iter().flatten();
    let lines = lines.filter(|l| l.fstype == "swap").map(|l| &l.spec);
    let used = facts.swaps.here().into_iter().flatten();
    let used = used.filter(|s| s.kind == "file").map(|s| &s.path);
    let all: BTreeSet<&String> = lines.chain(used).filter(file).collect();
    let on = |p: &&String| {
        let name = holds(work, p);
        name.is_some_and(|n| work.contents[n].kind == KIND)
    };
    let all = all.into_iter().filter(on);
    let all: Vec<String> = all.map(|p| show(p.as_bytes())).collect();
    if all.is_empty() {
        return;
    }
    let words = Words {
        what: format!(
            "the swap file {} comes back, but can't be used as it is",
            all.join(", ")
        ),
        why: "it is on btrfs, where the kernel takes a swap file only with the attribute \
              `chattr +C`, and no archive has that"
            .into(),
        risk: "the restored system has no swap there, and says so when it starts.  Then delete \
               the file and make it anew: `btrfs filesystem mkswapfile --size SIZE FILE`"
            .into(),
        ..Words::default()
    };
    let from = (Whence::File, FSTAB);
    work.marks.left_out("swap_file", Vec::new(), from, words);
}

/// `storage.btrfs`.
pub(super) fn section(work: &Work<'_>) -> Vec<Value> {
    let one = |t: &Tree| {
        let c = &work.contents[&t.device];
        let subvolumes = t.subvolumes.iter().map(|s| {
            let mut o = Obj::new();
            o.put_some("id", s.id);
            o.set("path", s.path.as_str()).build()
        });
        let profile = |p: &str| vec![p.to_string()];
        let profiles = Obj::new()
            .set("data", profile(c.data))
            .set("metadata", profile("dup"))
            .set("system", profile("dup"));
        Obj::new()
            .set("uuid", c.uuid.as_str())
            .set("devices", vec![t.device.as_str()])
            .set("allocation_profiles", profiles)
            .set("subvolumes", subvolumes.collect::<Vec<Value>>())
            .set("default_subvolume", Obj::new().set("id", t.default))
            .build()
    };
    work.trees.iter().map(one).collect()
}

/// Whether some subvolume is mounted for the restore that fstab doesn't have: only
/// then the layout says what the backup was made of.
pub(super) fn some_by_hand(work: &Work<'_>) -> bool {
    work.trees.iter().any(|t| !t.by_hand.is_empty())
}

/// What `load` must know of the mount of the btrfs on NAME at TARGET, where it has
/// one to make that fstab doesn't have: the subvolume, as the kernel calls it.  By
/// fstab first: the files go where the restored system looks for them.
pub(super) fn root_at(work: &Work<'_>, name: &str, target: &str) -> Option<String> {
    let tree = work.trees.iter().find(|t| t.device == name)?;
    let path = tree.listed.get(target).or_else(|| tree.shown.get(target));
    let none = |p: &String| tree.unmade.contains(p) || tree.gone.contains(p);
    let path = path.filter(|p| some_by_hand(work) && !none(p))?;
    Some(format!("/{path}"))
}

/// Of what fstab mounts, all that isn't at one of PLACES, those of the log's mounts: device,
/// place and options.  `load` goes by the layout's list of mounts where something was
/// mounted by hand.
pub(super) fn not_shown(
    work: &Work<'_>,
    places: &BTreeSet<String>,
) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    if !some_by_hand(work) {
        return out;
    }
    for l in work.facts.fstab.here().into_iter().flatten() {
        let mut all = work.contents.iter();
        let own = all.find(|(_, c)| c.kind != "swap" && c.is_at(&l.file));
        let there = places.contains(&l.file);
        // Without files it wasn't mounted.
        let left = l.options.split(',').any(|o| o == "noauto");
        let left = left && files_at(work.facts, &l.file) == 0;
        let Some((name, _)) = own.filter(|_| !there) else {
            continue;
        };
        let tree = work.trees.iter().find(|t| t.device == *name);
        let of =
            |has: fn(&Tree) -> &BTreeSet<String>| tree.is_some_and(|t| has(t).contains(&l.file));
        if of(|t| &t.forced) || !(left || of(|t| &t.left) || of(|t| &t.unheld)) {
            let options = tree.and_then(|_| for_load(&l.options));
            let options = options.unwrap_or_else(|| l.options.clone());
            out.push((name.clone(), l.file.clone(), options));
        }
    }
    out
}

/// `storage.backup_sources`: of MOUNTS, the layout's, those by fstab that the backup has
/// files from, and the subvolumes mounted by hand.  With it `load` mounts these for the
/// restore too, so that their files don't go into the subvolume above.
pub(super) fn sources(work: &Work<'_>, mounts: &[Value]) -> Vec<Value> {
    if !some_by_hand(work) {
        return Vec::new();
    }
    let text = |m: &Value, k: &str| m.get_str(k).unwrap_or_default().to_string();
    let own = |m: &Value| {
        let (name, at) = (text(m, "device"), text(m, "target"));
        match work.trees.iter().find(|t| t.device == name) {
            Some(t) if t.listed.contains_key(&at) => !t.unheld.contains(&at),
            Some(t) => t.by_hand.contains(&at),
            None => work.contents.get(&name).is_some_and(|c| c.is_at(&at)),
        }
    };
    let one = |m: &Value| {
        let at = text(m, "target");
        Obj::new()
            .set("path", at.as_str())
            .set("from", at.as_str())
            .set("device", text(m, "device"))
            .set("fstype", text(m, "fstype"))
            .set("source", text(m, "source"))
            .set("subvol", m.get("root").cloned())
            .build()
    };
    // Of several at one place the last is on top.
    let mut last: BTreeMap<&str, usize> = BTreeMap::new();
    let all: Vec<&Value> = mounts.iter().filter(|m| own(m)).collect();
    for (i, m) in all.iter().enumerate() {
        last.insert(m.get_str("target").map_or("", trim), i);
    }
    let on_top = |(i, _): &(usize, &&Value)| last.values().any(|l| l == i);
    let all = all.iter().enumerate().filter(on_top);
    all.map(|(_, m)| one(m)).collect()
}

/// Whether `load` doesn't mount L, a line of LAYOUT's fstab: where the layout says what was
/// mounted by hand it leaves out a `noauto` line that wasn't mounted, and the backup has
/// nothing of it.  `unmounted_kind` in holt/src/load/unlisted.rs would leave out one without
/// `noauto` too, but the layout's list of mounts has each of those (`not_shown`).
pub(crate) fn passed_over(layout: &Value, l: &Value) -> bool {
    let sources = layout.arr_at(&["storage", "backup_sources"]);
    let options = l.get_str("options").unwrap_or_default();
    let has = |o: &str| options.split(',').any(|x| x == o);
    if sources.is_empty() || !has("noauto") || has("x-systemd.automount") {
        return false;
    }
    let at = trim(l.get_str("file").unwrap_or_default());
    let is = |v: &Value, k: &str| v.get_str(k).is_some_and(|f| trim(f) == at);
    let mut rows = layout.arr_at(&["storage", "mounts"]).iter();
    let mut esps = layout.arr_at(&["boot", "esps"]).iter();
    let esp = esps.any(|e| e.get_str("device") == l.get_str("resolves_to"));
    let boot = at == "/boot" || at.starts_with("/boot/") || at == "/efi" || esp;
    !boot && !rows.any(|m| is(m, "target")) && !sources.iter().any(|s| is(s, "path"))
}

/// The places in LAYOUT's `storage.backup_sources` for the btrfs with CONTENT on the device
/// NAME that no line of fstab has and that `load` wouldn't mount, so that `unpack` would
/// look for them in vain.
pub(super) fn not_mounted(layout: &Value, name: &str, content: &Value) -> Vec<String> {
    let lines = layout.arr_at(&["storage", "fstab"]).iter();
    let sources = layout.arr_at(&["storage", "backup_sources"]).iter();
    let place = |v: &Value, k: &str| {
        let at = v.get_str(k).filter(|p| p.starts_with('/'));
        at.map(|p| trim(p).to_string())
    };
    let listed: BTreeSet<String> = lines.clone().filter_map(|l| place(l, "file")).collect();
    let own = |v: &&Value, k: &str| v.get_str(k) == Some(name);
    let at = |v: &Value, k: &str| Some((place(v, k)?, wanted(layout, content, v)?));
    let mut plan = Plan {
        points: listed.clone(),
        ..Plan::default()
    };
    for l in lines.filter(|l| own(l, "resolves_to") && !passed_over(layout, l)) {
        let is = l.get_str("type") == Some(KIND);
        let to = if is {
            &mut plan.mounts
        } else {
            &mut plan.others
        };
        to.extend(at(l, "file"));
    }
    plan.points
        .extend(sources.clone().filter_map(|s| place(s, "path")));
    let sources = sources.filter(|s| own(s, "device"));
    plan.held
        .extend(sources.clone().filter_map(|s| place(s, "path")));
    let mut all: Vec<At> = sources.filter_map(|s| at(s, "path")).collect();
    all.retain(|(at, _)| !listed.contains(at));
    all.sort();
    let ways = plan.ways(&all);
    let not = all.into_iter().zip(ways).filter(|(_, w)| *w != Way::Mount);
    not.map(|((at, _), _)| at).collect()
}

/// The subvolume that L, a line of LAYOUT's fstab or one mounted by hand, shows of the
/// btrfs with CONTENT.  `None`: the layout doesn't say.
pub(crate) fn wanted(layout: &Value, content: &Value, l: &Value) -> Option<String> {
    if let Some(root) = l.get_str("subvol") {
        return clean(root);
    }
    let uuid = content.get_str("uuid")?;
    let mut all = layout.arr_at(&["storage", "btrfs"]).iter();
    let own = all.find(|b| b.get_str("uuid") == Some(uuid))?;
    let which = named(l.get_str("options")?)?;
    if let Some(path) = which.path {
        return Some(path);
    }
    let id = which
        .id
        .or_else(|| own.at(&["default_subvolume", "id"])?.as_u64())?;
    if id == TOP {
        return Some(String::new());
    }
    let mut all = own.arr_at(&["subvolumes"]).iter();
    let one = all.find(|s| s.get_u64("id") == Some(id))?;
    one.get_str("path").map(Into::into)
}

/// The size of the device NAME, as a btrfs counts it.
pub(super) fn whole(work: &Work<'_>, name: &str) -> u64 {
    bytes(work, name) / 4096 * 4096
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::fdisk::TableKind;
    use super::super::gather::fixture;
    use super::super::testing::*;
    use super::super::{Facts, Found, facts};
    use super::*;

    pub(in super::super) const ROOTFS: (&str, &str, &str) = (
        "/",
        "defaults,subvol=@rootfs",
        "subvolid=256,subvol=/@rootfs",
    );
    const HOME: (&str, &str, &str) = ("/home", "subvol=@home", "subvolid=257,subvol=/@home");

    fn which(id: Option<u64>, path: Option<&str>) -> Which {
        Which {
            id,
            path: path.map(Into::into),
        }
    }

    /// The kernel command line of F, in GRUB's menu and as it was running, with MORE.
    fn flags(f: &mut Facts, more: &str) {
        let line = format!("root=UUID={ROOT} {more} ro quiet");
        for cfg in f.grub_cfg.values_mut() {
            here(cfg).cmdline = cmdline(&line);
        }
        f.cmdline = Found::Here(cmdline(&line));
    }

    /// The subvolumes in V, with their IDs, and the ID of the default one.
    fn tree(v: &Value) -> (Vec<(Option<u64>, String)>, u64) {
        let b = at(v, "/storage/btrfs/0");
        let all = b.arr_at(&["subvolumes"]).iter();
        let one = |s: &Value| (s.get_u64("id"), s.get_str("path").unwrap().to_string());
        let id = b.at(&["default_subvolume", "id"]).unwrap().as_u64();
        (all.map(one).collect(), id.unwrap())
    }

    fn ids(all: &[(u64, &str)]) -> Vec<(Option<u64>, String)> {
        let one = |(n, p): &(u64, &str)| (Some(*n).filter(|n| *n > 0), (*p).to_string());
        all.iter().map(one).collect()
    }

    /// The level of V's point CODE.
    fn level<'a>(v: &'a Value, code: &str) -> &'a str {
        told(v, code, "level")
    }

    #[test]
    fn options_name_a_subvolume_by_path_or_id() {
        for (text, id, path) in [
            ("defaults", None, None),
            ("subvol=@home", None, Some("@home")),
            ("noatime,subvol=/@home/,x", None, Some("@home")),
            ("subvol=/", Some(5), Some("")),
            ("subvolid=0", Some(5), Some("")),
            ("subvolid=5", Some(5), Some("")),
            ("subvolid=257", Some(257), None),
            ("subvolid=257,subvol=@a", Some(257), Some("@a")),
            // The last one counts.
            ("subvol=a,subvol=b", None, Some("b")),
            ("subvol=a\\040b//c/.", None, Some("a b/c")),
        ] {
            assert_eq!(named(text), Some(which(id, path)), "{text}");
        }
        for text in ["subvol=", "subvol=a/../b", "subvolid=x", "subvolid=-1"] {
            assert_eq!(named(text), None, "{text}");
        }
        for (text, id, path) in [
            ("rw,subvolid=5,subvol=/", Some(5), Some("")),
            ("rw,subvolid=256,subvol=/a,b", Some(256), Some("a,b")),
            ("rw,subvolid=256,subvol=/a,x-y=1", Some(256), Some("a")),
            ("rw,relatime", None, None),
            // Only the ID, by an old kernel.
            ("rw,subvolid=300", Some(300), None),
        ] {
            assert_eq!(listed(text), which(id, path), "{text}");
        }
    }

    /// As Debian's and Fedora's installers make it.
    #[test]
    fn the_subvolumes_that_something_mounts_come_back_with_their_ids() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let v = made(&f, &[]);
        assert_eq!(tree(&v), (ids(&[(256, "@rootfs"), (257, "@home")]), 5));
        assert_eq!(level(&v, "btrfs_default"), "differs");
        let want = ["btrfs_default", "btrfs_features", "btrfs_lost"];
        let open = open(&v);
        assert!(want.iter().all(|c| open.contains(c)), "{open:?}");
        assert!(!open.contains(&"btrfs_devices") && !open.contains(&"mount_empty"));
        let b = at(&v, "/storage/btrfs/0");
        assert_eq!(b.get("devices").unwrap().compact(), r#"["vda3"]"#);
        assert_eq!(b.get_str("uuid"), Some(ROOT));
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        assert_eq!(c.get_u64("total_bytes"), Some(27_551_744 * 512));
        // Nothing is said of mounts that `load` makes by fstab alone.
        assert_eq!(v.arr_at(&["storage", "backup_sources"]).len(), 0);
        assert!(at(&v, "/storage/mounts/0").get("root").is_none());
        let lost = told(&v, "btrfs_lost", "what");
        assert!(
            lost.contains("only these subvolumes are made: @rootfs (ID 256), @home (ID 257)."),
            "{lost}"
        );
        assert!(lost.contains("comes back as a directory with its files, a snapshot as one more"));
        // Files in the top level itself, which nothing mounts, are gone too.
        let beside = "Nor are the files that lay beside the subvolumes, in the top level itself";
        assert!(lost.contains(beside), "{lost}");
        let top = ("/mnt/top", "", "subvolid=5,subvol=/");
        for places in [
            &[("/", "defaults", top.2), HOME][..],
            &[ROOTFS, top],
            &[ROOTFS, ("/top", "subvol=/", top.2)],
        ] {
            let v = made(&on_btrfs(places), &[]);
            assert!(!told(&v, "btrfs_lost", "what").contains(beside));
        }

        // Fedora has `home` first: the order is that of the IDs.
        let v = made(
            &on_btrfs(&[
                ("/", "subvol=root", "subvolid=257,subvol=/root"),
                ("/home", "subvol=home", "subvolid=256,subvol=/home"),
            ]),
            &[],
        );
        assert_eq!(tree(&v).0, ids(&[(256, "home"), (257, "root")]));
    }

    /// Without the log there are no IDs, and nothing goes by them.
    #[test]
    fn without_ids_they_get_new_ones() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let v = made(&no_log(f), &[]);
        assert_eq!(tree(&v), (ids(&[(0, "@home"), (0, "@rootfs")]), 5));
        assert!(told(&v, "btrfs_lost", "what").contains("with new IDs for @home, @rootfs"));
        // The one that is the default one is found by its ID.
        let mut f = on_btrfs(&[("/", "defaults", "subvolid=300,subvol=/@/x"), HOME]);
        let v = made(&f, &[]);
        assert_eq!(tree(&v), (ids(&[(257, "@home"), (300, "@/x")]), 300));
        flags(&mut f, "rootflags=subvol=@/x");
        let v = made(&no_log(f), &[]);
        assert_eq!(tree(&v), (ids(&[(256, "@/x"), (0, "@home")]), 256));
        let what = told(&v, "btrfs_default", "what");
        assert!(what.ends_with("@/x (ID 256, a new number)"), "{what}");
    }

    #[test]
    fn a_path_and_an_id_are_brought_together() {
        // The log has both.
        let f = on_btrfs(&[
            ("/", "subvolid=256", "subvolid=256,subvol=/@"),
            ("/home", "subvolid=300", "subvolid=300,subvol=/@home"),
        ]);
        let v = made(&f, &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@"), (300, "@home")]));
        assert!(!open(&v).contains(&"btrfs_names"));
        // Without it `/` has its path from GRUB's menu, and the other gets a name.
        let mut f = no_log(f);
        flags(&mut f, "rootflags=subvol=@");
        f.cmdline = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@"), (300, "subvolid-300")]));
        assert!(told(&v, "btrfs_names", "what").ends_with("subvolid-300"));
        assert_eq!(level(&v, "btrfs_names"), "differs");
    }

    #[test]
    fn records_that_contradict_each_other_are_refused() {
        // One ID, two paths, and one path, two IDs.
        for listed in ["subvolid=256,subvol=@other", "subvolid=257,subvol=@rootfs"] {
            let f = on_btrfs(&[("/", listed, ROOTFS.2)]);
            refused(
                &f,
                &[],
                "records_disagree",
                "a subvolume of the btrfs on vda3",
            );
        }
        refused(
            &on_btrfs(&[("/", "subvolid=7x", ROOTFS.2)]),
            &[],
            "not_understood",
            "subvolid=7x",
        );
        // The number of a tree that isn't a subvolume.
        let f = on_btrfs(&[("/", "subvol=@rootfs", "subvolid=56,subvol=/@rootfs")]);
        let text = "mount in Mondo's log isn't understood: it has subvolid=56";
        refused(&f, &[], "not_understood", text);
        // GRUB's menu starts another one than fstab mounts.
        let mut f = on_btrfs(&[ROOTFS]);
        flags(&mut f, "rootflags=subvol=@old");
        refused(&f, &[], "records_disagree", "the subvolume of /");
    }

    #[test]
    fn a_loader_with_more_than_one_root_is_told_of() {
        let mut f = on_btrfs(&[ROOTFS]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let mut other = f.grub_cfg.values().next().unwrap().clone();
        here(&mut other).cmdline = cmdline(&format!("root=UUID={ROOT} rootflags=subvol=@snap/1"));
        f.loader_entries = BTreeMap::from([("old.conf".into(), other)]);
        let v = made(&f, &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs")]));
        let what = told(&v, "subvolume_differs", "what");
        let want = "/ is the subvolume @rootfs of the btrfs on vda3, but not for each entry of the \
                    boot menu: /boot/loader/entries/old.conf has the subvolume @snap/1";
        assert_eq!(what, want);
        assert_eq!(level(&v, "subvolume_differs"), "start");
    }

    /// Which one is the default decides whether a mount without `subvol=` finds its files.
    #[test]
    fn the_default_one_is_what_a_mount_without_a_name_showed() {
        let shown = "subvolid=256,subvol=/@rootfs";
        // The kernel found `/` by it: nobody named one.
        let f = on_btrfs(&[("/", "defaults", shown)]);
        let v = made(&f, &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (256, "start"));
        assert!(told(&v, "btrfs_default", "why").contains("can have been changed since"));
        // Without the kernel's words it can be that these named it.
        let mut f = on_btrfs(&[("/", "defaults", shown)]);
        f.cmdline = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (256, "start"));
        assert!(
            told(&v, "btrfs_default", "why").contains("/etc/fstab names none for it, nor does")
        );
        // GRUB names it: then it can have been another one.
        let mut f = on_btrfs(&[("/", "defaults", shown)]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let v = made(&f, &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (256, "differs"));
        // Only fstab names it, and the kernel found it all the same.
        let v = made(&on_btrfs(&[ROOTFS]), &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (256, "start"));
        assert!(told(&v, "btrfs_default", "why").contains("most likely found it as the default"));
        // Nothing says what it was.
        let v = made(&no_log(on_btrfs(&[("/", "defaults", shown)])), &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (5, "start"));
        assert_eq!(tree(&v).0, ids(&[]));
        // Another place than `/`.
        let mut f = on_btrfs(&[ROOTFS, ("/srv", "defaults", "subvolid=258,subvol=/@srv")]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let v = made(&f, &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (258, "differs"));
        // Two can't be it.
        let f = on_btrfs(&[
            ("/", "defaults", shown),
            ("/srv", "defaults", "subvolid=258,subvol=/@srv"),
        ]);
        refused(&f, &[], "btrfs", "only one of these can be the default");
        // `/` was the top level itself.
        let v = made(&on_btrfs(&[("/", "defaults", "subvolid=5,subvol=/")]), &[]);
        assert_eq!(tree(&v), (ids(&[]), 5));
        assert_eq!(level(&v, "btrfs_default"), "start");
        assert!(told(&v, "btrfs_lost", "what").starts_with("on vda3 no subvolume is made"));
    }

    /// An entry that names no subvolume starts with the default one, whatever the others
    /// have and the machine was running with.
    #[test]
    fn the_default_one_goes_by_each_entry_of_the_loader() {
        let bare = format!("root=UUID={ROOT} ro quiet");
        let own = format!("{bare} rootflags=subvol=@rootfs");
        let menu = |lines: &[(&str, &str)]| {
            let mut f = on_btrfs(&[ROOTFS]);
            flags(&mut f, "rootflags=subvol=@rootfs");
            for g in f.grub_cfg.values_mut() {
                let one = |(name, line): &(&str, &str)| (name.to_string(), cmdline(line));
                here(g).entries = lines.iter().map(one).collect();
            }
            f
        };
        let of = |f: &Facts| {
            let v = made(f, &[]);
            let why = told(&v, "btrfs_default", "why").to_string();
            (tree(&v).1, level(&v, "btrfs_default").to_string(), why)
        };
        let is = |f: &Facts, id: u64, how: &str, text: &str| {
            let (got, level, why) = of(f);
            assert_eq!((got, &level[..]), (id, how), "{why}");
            assert!(why.contains(text), "{why}");
        };
        let new = "a new btrfs has this one";
        is(&menu(&[("A", &own), ("B", &own)]), TOP, "differs", new);
        let f = menu(&[("A", &own), ("B, old", &bare)]);
        is(
            &f,
            256,
            "start",
            "and the entry B, old in /boot/grub/grub.cfg doesn't",
        );
        // Another system's, and one that says nothing of `/`.
        for other in ["root=UUID=aa-01 ro", "ro quiet", "root=$x ro"] {
            is(&menu(&[("A", &own), ("B", other)]), TOP, "differs", new);
        }

        // Fedora's entries are files, and the kernel's next one is made by another.
        let with = |line: &str, next: &str| {
            let mut f = on_btrfs(&[ROOTFS]);
            f.cmdline = Found::Here(cmdline(&own));
            for g in f.grub_cfg.values_mut() {
                here(g).cmdline.clear();
            }
            let entry = |line: &str| {
                let mut g = f.grub_cfg.values().next().unwrap().clone();
                here(&mut g).cmdline = cmdline(line);
                g
            };
            let all = [
                ("a.conf".to_string(), entry(&own)),
                ("b.conf".into(), entry(line)),
            ];
            f.loader_entries = all.into();
            f.kernel_cmdline = Found::Here(cmdline(next));
            f
        };
        is(&with(&own, &own), TOP, "differs", new);
        let text = "/boot/loader/entries/b.conf doesn't name it";
        is(&with(&bare, &own), 256, "start", text);
        is(
            &with(&own, &bare),
            256,
            "start",
            "/etc/kernel/cmdline doesn't name it",
        );
        // No entry names one, and the machine ran with one that did.
        let mut f = with(&bare, &bare);
        let a = f.loader_entries["b.conf"].clone();
        f.loader_entries.insert("a.conf".into(), a);
        let text = "a.conf, /boot/loader/entries/b.conf";
        is(&f, 256, "start", text);
        // It ran with one that doesn't, and all others do.
        let mut f = with(&own, &own);
        f.cmdline = Found::Here(cmdline(&bare));
        is(
            &f,
            256,
            "differs",
            "the kernel command line that the machine was running with",
        );
        // Another place says which it was: then such an entry starts with that.
        let mut f = menu(&[("A", &own), ("B", &bare)]);
        line(&mut f, &format!("UUID={ROOT} /srv btrfs defaults"));
        mount(&mut f, "/dev/vda3 /srv btrfs rw,subvolid=258,subvol=/@srv");
        below(&mut f, "srv", 9);
        is(&f, 258, "start", "names none for / either");
    }

    /// What was at a second place is there again, though not always as it was.
    #[test]
    fn what_becomes_of_files_from_a_second_place_is_told() {
        const AT: (&str, &str, &str) = ("/mnt/nested", "", NESTED);
        let codes = |v: &Value| {
            let of = |c: &str| all_open(v).iter().filter(|o| **o == c).count();
            (of("mount_empty"), of("subvolume_differs"))
        };
        // Its own place has them too.
        let v = made(&on_btrfs(&[ROOTFS, HOME, AT]), &[]);
        assert_eq!(codes(&v), (0, 0));
        let text = "at /, has what is at /mnt/nested too: the backup has these files twice";
        assert!(!v.compact().contains(text));
        // Its own was excluded.
        let mut f = on_btrfs(&[ROOTFS, HOME, AT]);
        let log = f.exclude.clone().unwrap_or_default();
        f.exclude = Some(format!("{log}|/srv/nested"));
        let v = made(&f, &[]);
        assert_eq!(codes(&v), (1, 0));
        let why = told(&v, "mount_empty", "why");
        let want = "the backup has nothing from /srv/nested, and what it has of it from \
                    /mnt/nested becomes plain files there";
        assert_eq!(why, want);
        assert_eq!(level(&v, "mount_empty"), "loss");

        // fstab has another one at /home than was there, and both were elsewhere too.
        let was = ("/home", "subvol=@home", "subvolid=265,subvol=/@old");
        let hand = [("/mnt/h", "", HOME.2), ("/mnt/o", "", was.2)];
        let v = made(&on_btrfs(&[ROOTFS, was, hand[0], hand[1]]), &[]);
        let want = "@home has its files in the backup from /mnt/h, where they become plain \
                    files, and @old gets its files from /mnt/o";
        assert_eq!(told(&v, "subvolume_differs", "risk"), want);

        // A snapshot of Snapper's isn't made, but its files are there.
        let slot = "subvolid=266,subvol=/@rootfs/.snapshots/1/snapshot";
        let v = made(&on_btrfs(&[ROOTFS, HOME, ("/mnt/one", "", slot)]), &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs"), (257, "@home")]));
        assert_eq!(codes(&v), (0, 1));
        let what = told(&v, "subvolume_differs", "what");
        assert!(what.ends_with(": @rootfs/.snapshots/1/snapshot"), "{what}");
        // Where fstab mounts it it is.
        let own = ("/srv/one", "subvol=@rootfs/.snapshots/1/snapshot", slot);
        let v = made(&on_btrfs(&[ROOTFS, HOME, own]), &[]);
        assert_eq!((tree(&v).0.len(), codes(&v)), (3, (0, 0)));

        // `load` doesn't mount a line with `noauto` where something is by hand: what was at
        // its place goes into the one above, as it was.
        let noauto = ("/data", "noauto,subvol=@x", "");
        let v = made(&on_btrfs(&[ROOTFS, noauto, ("/mnt/x", "", X)]), &[]);
        assert_eq!(codes(&v), (0, 0));
        // One that fstab mounts at its own place is there once.
        let own = ("/srv/nested", "subvol=@rootfs/srv/nested", NESTED);
        let v = made(&on_btrfs(&[ROOTFS, own]), &[]);
        assert!(!v.compact().contains("mounted_twice"));
    }

    /// What btrfs can't have is no record of one.
    #[test]
    fn ids_and_names_that_no_btrfs_has_are_not_understood() {
        let listed = |options: &str| {
            let mut f = on_btrfs(&[ROOTFS]);
            line(&mut f, &format!("UUID={ROOT} /srv btrfs {options}"));
            below(&mut f, "srv", 9);
            f
        };
        let last = NO_ID - 1;
        for id in [NO_ID, u64::MAX - 255, u64::MAX] {
            let text = format!("it has subvolid={id} for the btrfs on vda3, and no subvolume");
            refused(
                &listed(&format!("subvolid={id}")),
                &[],
                "not_understood",
                &text,
            );
        }
        // One that it could have, but that `load` can't give it.
        let f = listed(&format!("subvolid={last}"));
        refused(&f, &[], "btrfs", "passes over 4096 IDs in a row at most");
        let long = |n: usize| format!("subvol=@{}/x", "a".repeat(n - 1));
        assert_eq!(tree(&made(&listed(&long(255)), &[])).0.len(), 2);
        refused(&listed(&long(256)), &[], "not_understood", "/etc/fstab");
        let deep = |n: usize| format!("subvol={}", vec!["a".repeat(255); n].join("/"));
        assert_eq!(tree(&made(&listed(&deep(15)), &[])).0.len(), 2);
        refused(
            &listed(&deep(16)),
            &[],
            "not_understood",
            "isn't understood",
        );
    }

    /// `load` makes one for each ID that it passes over: not without end.
    #[test]
    fn ids_far_apart_are_new_from_some_number_on() {
        let with = |n: u64, step: u64, by_id: bool| {
            let mut f = on_btrfs(&[ROOTFS]);
            for i in 1..=n {
                let id = 256 + i * step;
                let named = if by_id && i == n {
                    format!("subvolid={id}")
                } else {
                    format!("subvol=@{i}")
                };
                line(&mut f, &format!("UUID={ROOT} /srv/{i} btrfs {named}"));
                let shown = format!("rw,subvolid={id},subvol=/@{i}");
                mount(&mut f, &format!("/dev/vda3 /srv/{i} btrfs {shown}"));
                below(&mut f, &format!("srv/{i}"), 9);
            }
            f
        };
        let burnt = |v: &Value| {
            let mut next = FIRST;
            let mut n = 0;
            for id in tree(v).0.iter().filter_map(|s| s.0) {
                n += id - next;
                next = id + 1;
            }
            n
        };
        let v = made(&with(16, GAP + 1, false), &[]);
        assert_eq!(burnt(&v), BURNT);
        assert!(!told(&v, "btrfs_lost", "what").contains("with new IDs"));
        let v = made(&with(300, 4000, false), &[]);
        assert!(burnt(&v) <= BURNT, "{}", burnt(&v));
        let own = tree(&v).0;
        assert_eq!(own.len(), 301);
        assert_eq!(own.iter().filter(|s| s.0.is_none()).count(), 284);
        assert!(told(&v, "btrfs_lost", "what").contains("with new IDs for @100, @101"));
        // Nobody can change a line that names one by its ID.
        let text = "names the subvolume @300 of the btrfs on vda3 by its ID, 1200256, and that";
        refused(&with(300, 4000, true), &[], "btrfs", text);
        // Nor is the default one found by another.
        let mut f = with(300, 4000, false);
        line(&mut f, &format!("UUID={ROOT} /opt/x btrfs defaults"));
        mount(
            &mut f,
            "/dev/vda3 /opt/x btrfs rw,subvolid=1200256,subvol=/@300",
        );
        below(&mut f, "opt/x", 9);
        let text = "@300, which has to be the default subvolume of the btrfs on vda3, had the ID";
        refused(&f, &[], "btrfs", text);
    }

    /// The kernel doesn't mark a comma in a name.
    #[test]
    fn a_comma_in_a_name_is_a_part_of_it() {
        let id = "subvolid=258,subvol=/@home,user1";
        let v = made(&on_btrfs(&[ROOTFS, ("/srv", "subvolid=258", id)]), &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs"), (258, "@home,user1")]));
        for own in ["user", "user=ann", "_netdev", "x-gvfs-show"] {
            let shown = format!("{id},{own}");
            let v = made(&on_btrfs(&[ROOTFS, ("/srv", "subvolid=258", &shown)]), &[]);
            assert_eq!(tree(&v).0[1].1, "@home,user1", "{own}");
        }
        // `load` would have to name it.
        let mut f = on_btrfs(&[ROOTFS, ("/srv/x", "", id)]);
        let text = "@home,user1 of the btrfs on vda3 was mounted at /srv/x, but not by /etc/fstab";
        refused(&f, &[], "btrfs", text);
        // Not where it is there anyway.
        f = on_btrfs(&[
            ROOTFS,
            ("/srv/a,b", "", "subvolid=258,subvol=/@rootfs/srv/a,b"),
        ]);
        assert_eq!(tree(&made(&f, &[])).0.len(), 2);
    }

    /// Mondo saves nothing of /run, so the top level there is no place of files.
    #[test]
    fn the_top_level_that_was_left_mounted_in_run_is_not_empty() {
        const LEFT: &str = "/run/timeshift/99/backup";
        let empty = |at: &str, shown| {
            let mut f = on_btrfs(&[ROOTFS, HOME, (at, "", shown)]);
            below(&mut f, at.trim_start_matches('/'), 0);
            f
        };
        let v = made(&empty(LEFT, TOP_LEVEL), &[]);
        assert!(!open(&v).contains(&"mount_empty"));
        assert!(v.arr_at(&["storage", "backup_sources"]).is_empty());
        let what = told(&v, "btrfs_lost", "what");
        assert!(
            what.contains("Nor are the files that lay beside the subvolumes"),
            "{what}"
        );
        // At a place that Mondo saves it is one.
        let v = made(&on_btrfs(&[ROOTFS, HOME, ("/mnt/top", "", TOP_LEVEL)]), &[]);
        assert!(!told(&v, "btrfs_lost", "what").contains("Nor are"));
        // Another one there is made, and empty.
        let v = made(&empty("/run/media/x", X), &[]);
        assert!(told(&v, "mount_empty", "what").contains("empty subvolume @x"));
    }

    /// The same on the real machines with such places.
    #[test]
    fn a_real_backup_with_a_nested_one_by_hand_and_one_with_bare_entries() {
        let mut f = facts::read(&fixture::load("debian13-sv"));
        let nested = "rw,relatime,space_cache=v2,subvolid=259,subvol=/@rootfs/srv/nested";
        mount(&mut f, &format!("/dev/vda3 /mnt/nested btrfs {nested}"));
        below(&mut f, "mnt/nested", 5);
        let v = made(&f, &[]);
        let sources = v.arr_at(&["storage", "backup_sources"]).iter();
        let places: Vec<_> = sources.filter_map(|s| s.get_str("path")).collect();
        assert!(places.contains(&"/srv/byhand"), "{places:?}");
        assert!(!places.contains(&"/mnt/nested"), "{places:?}");

        let mut f = facts::read(&fixture::load("fedora44-uefi"));
        assert_eq!(level(&made(&f, &[]), "btrfs_default"), "differs");
        let bare = |c: &mut Cmdline| c.retain(|(k, _)| k != "rootflags");
        for g in f.loader_entries.values_mut() {
            bare(&mut here(g).cmdline);
        }
        bare(here(&mut f.kernel_cmdline));
        let running = here(&mut f.cmdline).iter().any(|(k, _)| k == "rootflags");
        assert!(running);
        let v = made(&f, &[]);
        assert_eq!((tree(&v).1, level(&v, "btrfs_default")), (256, "start"));
    }

    /// Each entry of the menu can have another one.
    #[test]
    fn every_entry_with_another_subvolume_is_told_of() {
        let mut f = on_btrfs(&[ROOTFS]);
        flags(&mut f, "rootflags=subvol=@rootfs");
        let line = |s: &str| cmdline(&format!("root=UUID={ROOT} ro rootflags=subvol={s}"));
        let all = [("A", "@rootfs"), ("B", "@old"), ("C", "@rootfs")];
        for g in f.grub_cfg.values_mut() {
            here(g).entries = all.map(|(n, s)| (n.to_string(), line(s))).into();
        }
        let v = made(&f, &[]);
        let what = told(&v, "subvolume_differs", "what");
        let want = "boot menu: the entry B in /boot/grub/grub.cfg has the subvolume @old";
        assert!(what.ends_with(want), "{what}");
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs")]));
        // One on another device.
        for g in f.grub_cfg.values_mut() {
            here(g).entries[2].1 = line("@rootfs,device=/dev/vdc");
        }
        refused(
            &f,
            &[],
            "btrfs",
            "the entry C in /boot/grub/grub.cfg has / with device=/dev/vdc",
        );
    }

    /// GRUB's own block is where no file is: it is made as grubenv says, and empty.
    #[test]
    fn grubs_own_block_is_made_again_or_named() {
        let block = "/storage/disks/0/partitions/2/content/grub_env_block";
        let of = |f: &Facts| {
            let v = made(f, &[]);
            let there = open(&v).contains(&"grub_env");
            let told = |k| if there { told(&v, "grub_env", k) } else { "" }.to_string();
            let at = v.at(&block[1..].split('/').collect::<Vec<_>>());
            (at.map(Value::compact), told("what"), told("why"))
        };
        let mut f = on_btrfs(&[ROOTFS]);
        here(&mut f.fstab).retain(|l| l.file != "/boot");
        here(&mut f.mounts).retain(|m| m.target != "/boot");
        here(&mut f.mountlist).retain(|r| r.mount != "/boot");
        assert_eq!(of(&f), (None, String::new(), String::new()));
        f.env_block = Found::Here("512+1".into());
        let (made_it, what, _) = of(&f);
        assert_eq!(made_it.as_deref(), Some("{}"));
        assert_eq!(what, "GRUB's own block in the btrfs on vda3 is made empty");
        f.env_block = Found::Here("9+1".into());
        let (made_it, what, why) = of(&f);
        assert!(
            made_it.is_none() && what.ends_with("vda3 isn't made"),
            "{what}"
        );
        assert!(why.starts_with("grubenv has it at 9+1"), "{why}");
        f.env_block = bad("set 3 is damaged");
        let (made_it, what, why) = of(&f);
        assert!(made_it.is_none() && what.ends_with("if there was one"));
        assert!(why.ends_with("can't be read"));
        // `/boot` on another file system: the block is none of this btrfs's.
        let mut f = deb();
        f.env_block = Found::Here("512+1".into());
        assert_eq!(of(&f), (None, String::new(), String::new()));
    }

    #[test]
    fn several_devices_are_refused_wherever_one_shows() {
        let several = |f: &Facts, text: &str| {
            refused(f, &[], "btrfs", text);
            refused(f, &[], "btrfs", "a btrfs is on more than one device");
        };
        let f = on_btrfs(&[(
            "/",
            "device=/dev/vda3,device=/dev/vdb,subvol=@rootfs",
            ROOTFS.2,
        )]);
        several(&f, "/etc/fstab has / with device=/dev/vdb");
        // Its own is no other.
        made(
            &on_btrfs(&[("/", "device=/dev/vda3,subvol=@rootfs", ROOTFS.2)]),
            &[],
        );
        let f = on_btrfs(&[(
            "/",
            ROOTFS.1,
            "device=/dev/vdb,subvolid=256,subvol=/@rootfs",
        )]);
        several(&f, "mount in Mondo's log has / with device=/dev/vdb");
        let mut f = on_btrfs(&[ROOTFS]);
        flags(&mut f, "rootflags=device=/dev/vdc,subvol=@rootfs");
        several(&f, "with device=/dev/vdc");
        // The kernel has the name of another device of it than Mindi.
        let mut f = on_btrfs(&[ROOTFS]);
        for m in here(&mut f.mounts).iter_mut().filter(|m| m.target == "/") {
            m.source = "/dev/vdb".into();
        }
        several(
            &f,
            "/ is on vda3 by mountlist.txt, and on /dev/vdb by mount",
        );
        let mut f = on_btrfs(&[ROOTFS]);
        for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
            d.device = "/dev/vdb".into();
        }
        several(&f, "and on /dev/vdb by df");
        // `df` has more than there is room for.
        let mut f = on_btrfs(&[ROOTFS]);
        for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
            d.total *= 2;
        }
        several(&f, "`df` in Mondo's log counts 27551744 KiB");
        // Two rows with one UUID.
        let mut f = on_btrfs(&[ROOTFS]);
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Dos,
            "6fbfc5dc",
            &["1 2048 20000000 83"],
        );
        row(&mut f, &format!("/dev/vdb1 /srv btrfs 10000000 {ROOT}"));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "btrfs", "{}", s.why.text);
    }

    #[test]
    fn what_can_hide_another_device_is_named() {
        let point = |f: &Facts| {
            let v = made(f, &[]);
            let there = open(&v).contains(&"btrfs_devices");
            there.then(|| told(&v, "btrfs_devices", "why").to_string())
        };
        let mut f = on_btrfs(&[ROOTFS]);
        // The disk that was mounted at /mnt/work has another file system.
        assert_eq!(point(&f), None);
        here(&mut f.mounts).retain(|m| m.target != "/mnt/work");
        let why = point(&f).unwrap();
        assert!(
            why.ends_with("There was something that nothing in the backup knows: vdb"),
            "{why}"
        );
        let why = point(&no_log(on_btrfs(&[ROOTFS]))).unwrap();
        assert!(why.contains("list of disks, which is missing"), "{why}");

        // A partition of any type can have been the second half of a RAID1.
        let with = |gpt: bool, part: &str| {
            let mut f = on_btrfs(&[ROOTFS]);
            let id = "6fbfc5dc-1ce1-4f69-b7fd-dc78158014ff";
            let (table, id) = if gpt {
                (TableKind::Gpt, id)
            } else {
                (TableKind::Dos, &id[..8])
            };
            here(&mut f.fdisk).push(disk("/dev/vdc", 12_884_901_888, table, id, &[part]));
            f
        };
        let (mbr, gpt) = (false, true);
        for (table, kind, said) in [
            (mbr, "83", true),
            (mbr, "7", true),
            (mbr, "8e", true),
            (mbr, "fd", true),
            (mbr, "82", true),
            (mbr, "ef", false),
            // It holds others, but not here.
            (mbr, "5", true),
            (gpt, "Linux filesystem", true),
            (gpt, "Microsoft basic data", true),
            (gpt, "Linux RAID", true),
            (gpt, "Linux LVM", true),
            (gpt, "Linux swap", true),
            (gpt, "EFI System", false),
            (gpt, "BIOS boot", false),
            (gpt, "Microsoft reserved", false),
        ] {
            let mut f = with(table, &format!("1 2048 20000000 {kind}"));
            let why = point(&f);
            let own = why.is_some_and(|w| w.ends_with("nothing in the backup knows: vdc1"));
            assert_eq!(own, said, "{kind}");
            // One that a record has is known.
            here(&mut f.swaps).push(super::super::tables::Swap {
                path: "/dev/vdc1".into(),
                kind: "partition".into(),
                kib: 9_998_976,
            });
            assert_eq!(point(&f), None, "{kind}");
        }
        let mut f = with(mbr, "1 2048 20000000 5");
        let more = disk("/dev/vdc", 1 << 30, TableKind::Dos, "", &["5 4096 9000 82"]);
        here(&mut f.fdisk)
            .last_mut()
            .unwrap()
            .parts
            .extend(more.parts);
        assert!(point(&f).unwrap().ends_with("knows: vdc5"));
        // The kernel's list has what fdisk's lacks.
        let mut f = on_btrfs(&[ROOTFS]);
        for (name, kib) in [
            ("vdc", 9_000_000),
            ("vdc1", 8_999_000),
            ("vdc2", 1),
            ("sr0", 99),
        ] {
            here(&mut f.partitions).push((name.into(), kib));
        }
        assert!(point(&f).unwrap().ends_with("knows: vdc1"));
        let mut f = with(gpt, "1 2048 20000000 Linux LVM");
        let group = rlvm().lvm_backups["rl_rocky10-lvm"].clone();
        f.lvm_backups.insert("data".into(), group);
        if let Some(Found::Here(t)) = f.lvm_backups.get_mut("data") {
            set(&mut t.group, "/physical_volumes/0/device_hint", "/dev/vdc1");
        }
        assert_eq!(point(&f), None);
        // And a volume, which has no type.
        let mut f = on_btrfs(&[ROOTFS]);
        data_group(&mut f, "data", &["old"]);
        let why = point(&f).unwrap();
        assert!(why.ends_with("knows: mapper/data-old"), "{why}");

        // Smaller than its partition, by `df`.
        let mut f = on_btrfs(&[ROOTFS]);
        for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
            d.total -= 1_000_000;
        }
        let why = point(&f).unwrap();
        assert!(why.contains("counts 12775872 KiB on vda3"), "{why}");
        // Half of it: its data is there twice, and then so again.
        for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
            d.total = 13_775_872 / 2;
        }
        assert_eq!(point(&f), None);
        let v = made(&f, &[]);
        let data = at(&v, "/storage/btrfs/0/allocation_profiles/data");
        assert_eq!(data.compact(), r#"["dup"]"#);
    }

    /// Somebody mounted one that fstab doesn't have: its files are in the backup below its
    /// mount point, and go into it again.
    #[test]
    fn one_mounted_by_hand_is_mounted_for_the_restore() {
        let hand = ("/srv/x", "", "subvolid=258,subvol=/@x");
        let f = on_btrfs(&[ROOTFS, HOME, hand]);
        let v = made(&f, &[]);
        assert_eq!(
            tree(&v).0,
            ids(&[(256, "@rootfs"), (257, "@home"), (258, "@x")])
        );
        assert!(notes(&v).contains(&"mounted_by_hand"));
        let one = |s: &Value| {
            let get = |k| s.get_str(k).unwrap_or("-").to_string();
            [get("path"), get("device"), get("subvol")].join(" ")
        };
        let sources = |v: &Value| {
            let all = v.arr_at(&["storage", "backup_sources"]).iter();
            let mut all: Vec<String> = all.map(one).collect();
            all.sort();
            all
        };
        let want = [
            "/ vda3 /@rootfs",
            "/boot vda1 -",
            "/home vda3 /@home",
            "/srv/x vda3 /@x",
        ];
        assert_eq!(sources(&v), want);
        // That list is whole also where the log lacks a line that fstab has, and by
        // fstab where the two differ: else `/` itself would be missing, or its files
        // would go where the restored system doesn't look.
        for gone in ["/", "/home", "/boot"] {
            let mut f = f.clone();
            here(&mut f.mounts).retain(|m| m.target != gone);
            assert_eq!(sources(&made(&f, &[])), want, "{gone}");
        }
        let moved = ("/home", HOME.1, "subvolid=259,subvol=/@other");
        assert_eq!(sources(&made(&on_btrfs(&[ROOTFS, moved, hand]), &[])), want);
        // bko-holt finds each by the root of the same mount.
        let mounts = v.arr_at(&["storage", "mounts"]).iter();
        let x = mounts.filter(|m| m.get_str("target") == Some("/srv/x"));
        let x: Vec<_> = x.map(|m| m.get_str("root")).collect();
        assert_eq!(x, [Some("/@x")]);
        // No line for the restored system.
        let lines = v.arr_at(&["storage", "fstab"]).iter();
        assert!(
            !lines
                .into_iter()
                .any(|l| l.get_str("file") == Some("/srv/x"))
        );

        // One that is mounted elsewhere too isn't mounted twice: its files are there once.
        let v = made(&on_btrfs(&[ROOTFS, HOME, ("/mnt/h", "", HOME.2)]), &[]);
        assert_eq!(v.arr_at(&["storage", "backup_sources"]).len(), 0);
        assert!(!notes(&v).contains(&"mounted_by_hand"));
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs"), (257, "@home")]));
        // The top level by hand has all of them once more.
        let v = made(
            &on_btrfs(&[ROOTFS, HOME, ("/mnt/top", "", "subvolid=5,subvol=/")]),
            &[],
        );
        assert!(notes(&v).contains(&"mounted_twice"));
    }

    const NESTED: &str = "subvolid=259,subvol=/@rootfs/srv/nested";
    const X: &str = "subvolid=258,subvol=/@x";
    const TOP_LEVEL: &str = "subvolid=5,subvol=/";
    pub(in super::super) const MOUNTED: &str = "mounted";
    /// Not mounted, though the backup has the files of that subvolume only from there.
    const ALONE: &str = "alone";

    /// A machine with places by hand, and what becomes of each: `mounted`, or why not.
    pub(in super::super) struct Hand {
        pub name: String,
        pub facts: Facts,
        pub ways: &'static [(&'static str, &'static str)],
    }

    /// Each kind of place that `load` mounts or passes over.
    #[allow(clippy::too_many_lines)]
    pub(in super::super) fn by_hands() -> Vec<Hand> {
        let mut all = Vec::new();
        let mut add = |name, places: &[(&str, &str, &str)], ways| {
            let facts = on_btrfs(places);
            let name = String::from(name);
            all.push(Hand { name, facts, ways });
        };
        add(
            "plain",
            &[ROOTFS, HOME, ("/srv/x", "", X)],
            &[("/srv/x", MOUNTED)],
        );
        add(
            "nested",
            &[ROOTFS, HOME, ("/mnt/nested", "", NESTED)],
            &[("/mnt/nested", "from /srv/nested")],
        );
        add(
            "nested-at-its-place",
            &[ROOTFS, HOME, ("/srv/nested", "", NESTED)],
            &[("/srv/nested", "through /")],
        );
        add(
            "nested-and-bound",
            &[
                ROOTFS,
                HOME,
                ("/opt/directory", "", NESTED),
                ("/srv/nested", "", NESTED),
            ],
            &[
                ("/opt/directory", "from /srv/nested"),
                ("/srv/nested", "through /"),
            ],
        );
        let snapshot = "subvolid=260,subvol=/@rootfs/snapshots/one";
        add(
            "snapshot",
            &[ROOTFS, HOME, ("/mnt/one", "", snapshot)],
            &[("/mnt/one", "from /snapshots/one")],
        );
        let top = ("/mnt/top", "", TOP_LEVEL);
        add(
            "beside-the-top",
            &[ROOTFS, HOME, top, ("/mnt/x", "", X)],
            &[("/mnt/top", MOUNTED), ("/mnt/x", "from /mnt/top/@x")],
        );
        // In the order of the places: this one is there first.
        add(
            "beside-the-pool",
            &[
                ROOTFS,
                HOME,
                ("/mnt/pool", "", TOP_LEVEL),
                ("/mnt/a", "", X),
            ],
            &[("/mnt/a", MOUNTED), ("/mnt/pool", MOUNTED)],
        );
        add(
            "the-top-twice",
            &[ROOTFS, HOME, top, ("/mnt/zop", "", TOP_LEVEL)],
            &[("/mnt/top", MOUNTED), ("/mnt/zop", "from /mnt/top")],
        );
        add(
            "in-another",
            &[
                ROOTFS,
                ("/srv/x", "", X),
                ("/srv/x/in/it", "", "subvolid=261,subvol=/@x/in/it"),
                ("/srv/y", "", "subvolid=262,subvol=/@x/y"),
            ],
            &[
                ("/srv/x", MOUNTED),
                ("/srv/x/in/it", "through /srv/x"),
                ("/srv/y", "from /srv/x/y"),
            ],
        );
        add(
            "home-again",
            &[ROOTFS, HOME, ("/mnt/h", "", HOME.2)],
            &[("/mnt/h", "from /home")],
        );
        add(
            "the-top-is-root",
            &[
                ("/", "defaults", TOP_LEVEL),
                ("/mnt/one", "", "subvolid=256,subvol=/snapshots/one"),
            ],
            &[("/mnt/one", "from /snapshots/one")],
        );
        // A place that hides where it would show.
        add(
            "hidden",
            &[
                ROOTFS,
                ("/srv", "subvol=@srv", "subvolid=263,subvol=/@srv"),
                ("/mnt/nested", "", NESTED),
            ],
            &[("/mnt/nested", MOUNTED)],
        );
        // What isn't mounted for the restore hides nothing.
        add(
            "not-hidden",
            &[
                ROOTFS,
                HOME,
                ("/srv/nested", "", HOME.2),
                (
                    "/srv/zz",
                    "",
                    "subvolid=264,subvol=/@rootfs/srv/nested/deep",
                ),
            ],
            &[("/srv/nested", "from /home"), ("/srv/zz", ALONE)],
        );
        let noauto = ("/data", "noauto,subvol=@x", "");
        let hand = ("/mnt/x", "", X);
        add("noauto", &[ROOTFS, noauto, hand], &[("/mnt/x", MOUNTED)]);
        let auto = ("/data", "subvol=@x", "");
        add("not-mounted", &[ROOTFS, auto, hand], &[("/mnt/x", MOUNTED)]);
        add(
            "in-one-not-mounted",
            &[ROOTFS, auto, ("/mnt/y", "", "subvolid=262,subvol=/@x/y")],
            &[("/mnt/y", MOUNTED)],
        );
        let above = ("/mnt", "subvol=@x", "");
        add(
            "below-one-not-mounted",
            &[ROOTFS, above, hand],
            &[("/mnt/x", MOUNTED)],
        );
        // One of these isn't mounted, and then the other isn't either.
        add(
            "only-noauto",
            &[ROOTFS, noauto, ("/mnt/nested", "", NESTED)],
            &[("/mnt/nested", "from /srv/nested")],
        );
        let was = ("/home", "subvol=@home", "subvolid=265,subvol=/@old");
        add(
            "moved",
            &[ROOTFS, was, ("/mnt/h", "", HOME.2), ("/mnt/o", "", was.2)],
            &[("/mnt/h", ALONE), ("/mnt/o", MOUNTED)],
        );
        let slot = "subvolid=266,subvol=/@rootfs/.snapshots/1/snapshot";
        add(
            "slot",
            &[ROOTFS, HOME, ("/mnt/one", "", slot)],
            &[("/mnt/one", "from /.snapshots/1/snapshot")],
        );
        let mut f = on_btrfs(&[ROOTFS, HOME, ("/mnt/h", "", HOME.2)]);
        below(&mut f, "home", 0);
        all.push(Hand {
            name: "excluded".into(),
            facts: f,
            ways: &[("/mnt/h", MOUNTED)],
        });
        let mut f = on_btrfs(&[ROOTFS, HOME, ("/mnt/h", "", HOME.2)]);
        let lines = here(&mut f.fstab).iter_mut();
        let home = lines.filter(|l| l.file == "/home");
        home.for_each(|l| l.fstype = "auto".into());
        all.push(Hand {
            name: "auto".into(),
            facts: f,
            ways: &[("/mnt/h", "from /home")],
        });
        all
    }

    /// `load` leaves a line of fstab whose place had nothing, unless the layout's list of
    /// mounts has it: and for each without `noauto` `unpack` looks, with the disk made anew.
    #[test]
    fn a_line_that_was_not_mounted_is_a_mount_of_the_layout() {
        let hand = ("/mnt/x", "", X);
        let in_it = ("/mnt/y", "", "subvolid=262,subvol=/@x/y");
        for (options, by_hand, is_mounted) in [
            ("subvol=@x", hand, true),
            ("subvol=@x", in_it, true),
            ("nofail,subvol=@x", hand, true),
            ("noauto,subvol=@x", hand, false),
            ("noauto,subvol=@x", in_it, false),
        ] {
            let line = ("/data", options, "");
            let v = made(&on_btrfs(&[ROOTFS, line, by_hand]), &[]);
            let at_data = |v: &&Value, k: &str| v.get_str(k) == Some("/data");
            let mut mounts = v.arr_at(&["storage", "mounts"]).iter();
            let row = mounts.find(|m| at_data(m, "target"));
            let root = row.map(|m| m.get_str("root").unwrap_or_default());
            let all = format!("{options} {}", by_hand.0);
            assert_eq!(root, is_mounted.then_some("/@x"), "{all}");
            let mut lines = v.arr_at(&["storage", "fstab"]).iter();
            let line = lines.find(|l| at_data(l, "file")).unwrap();
            assert_eq!(passed_over(&v, line), !is_mounted, "{all}");
            // The backup has nothing of the subvolume from there.
            let mut sources = v.arr_at(&["storage", "backup_sources"]).iter();
            assert!(!sources.any(|s| at_data(&s, "path")), "{all}");
        }
    }

    /// `load` mounts only some of the places by hand, and the layout has just those: with
    /// another one `unpack` would stop, after the disk was made anew.
    #[test]
    fn a_place_by_hand_is_in_the_layout_only_where_load_mounts_it() {
        for h in by_hands() {
            let v = made(&h.facts, &[]);
            let sources = v.arr_at(&["storage", "backup_sources"]).iter();
            let sources: Vec<&str> = sources.filter_map(|s| s.get_str("path")).collect();
            let some = h.ways.iter().any(|(_, w)| *w == MOUNTED);
            assert_eq!(sources.contains(&"/"), some, "{}", h.name);
            let texts = v.arr_at(&["mondo", "notes"]).iter();
            let texts: Vec<&str> = texts.filter_map(|n| n.get_str("text")).collect();
            let all: Vec<&&str> = sources
                .iter()
                .filter(|s| h.ways.iter().any(|(at, _)| at == *s))
                .collect();
            assert_eq!(
                all.len(),
                h.ways.iter().filter(|(_, w)| *w == MOUNTED).count()
            );
            for (at, way) in h.ways {
                let there = |t: &str| texts.iter().any(|x| x.contains(t));
                let own = format!("at {at}, but not by /etc/fstab: ");
                assert_eq!(sources.contains(at), *way == MOUNTED, "{} {at}", h.name);
                let said = if *way == MOUNTED {
                    there(&format!("{own}`load` mounts it there"))
                } else if let Some(by) = way.strip_prefix("through ") {
                    there(&format!(
                        "{own}that is its own place, where it is there through {by} "
                    ))
                } else if *way == ALONE {
                    let all = v.arr_at(&["mondo", "open"]).iter();
                    let all = all
                        .flat_map(|o| [o.get_str("why"), o.get_str("risk")])
                        .flatten();
                    let own = format!("in the backup from {at}, where they become plain files");
                    let hidden = format!("has of it from {at} becomes plain files");
                    let mut all = all.filter(|t| t.contains(&own) || t.contains(&hidden));
                    all.next().is_some() && !there(&format!("vda3 at {at}"))
                } else {
                    let second = "mounted in a second place too: ";
                    texts
                        .iter()
                        .any(|t| t.starts_with(second) && t.contains(&format!("vda3 at {at}")))
                };
                assert!(said, "{} {at}: {texts:#?}", h.name);
            }
        }
    }

    pub(in super::super) const SECOND: &str = "7e57ab1e-0000-4000-8000-000000000002";

    /// F with a second btrfs, on vdb1, at the places ALL as for `on_btrfs`.
    pub(in super::super) fn second(f: &mut Facts, all: &[(&str, &str, &str)]) {
        row(f, &format!("/dev/vdb1 {} btrfs 4193280 {SECOND}", all[0].0));
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Dos,
            "11223344",
            &["1 2048 8386560 83"],
        );
        for (at, listed, shown) in all {
            if !listed.is_empty() {
                line(f, &format!("UUID={SECOND} {at} btrfs {listed}"));
            }
            if !shown.is_empty() {
                mount(f, &format!("/dev/vdb1 {at} btrfs rw,relatime,{shown}"));
            }
            below(f, at.trim_matches('/'), 77);
        }
    }

    /// What V's fstab has as the options of FILE.
    fn options<'a>(v: &'a Value, file: &str) -> &'a str {
        let mut lines = v.arr_at(&["storage", "fstab"]).iter();
        let line = lines.find(|l| l.get_str("file") == Some(file)).unwrap();
        line.get_str("options").unwrap()
    }

    /// V's `backup_sources`: place, device and subvolume.
    fn sources_of(v: &Value) -> Vec<String> {
        let one = |s: &Value| {
            let get = |k| s.get_str(k).unwrap_or("-").to_string();
            [get("path"), get("device"), get("subvol")].join(" ")
        };
        let all = v.arr_at(&["storage", "backup_sources"]).iter();
        let mut all: Vec<String> = all.map(one).collect();
        all.sort();
        all
    }

    /// The kernel takes the last of two, and bko-holt the first; and bko-holt doesn't
    /// clean a path as the kernel does.
    #[test]
    fn of_two_subvolumes_on_one_line_the_last_is_in_the_layout() {
        let hand = ("/mnt/a", "", "subvolid=258,subvol=/@a");
        let of = |listed| on_btrfs(&[ROOTFS, ("/data", listed, "subvolid=259,subvol=/@b"), hand]);
        for (listed, want) in [
            ("subvol=@a,subvol=@b", "subvol=@b"),
            ("noatime,subvol=@a,ro,subvol=/@b", "noatime,ro,subvol=/@b"),
            ("subvolid=258,subvolid=259,ro", "subvolid=259,ro"),
            ("subvol=./@b", "subvol=@b"),
            ("subvol=/@b/", "subvol=/@b"),
            ("subvol=.//@b/./,ro", "subvol=@b,ro"),
        ] {
            let v = made(&of(listed), &[]);
            assert_eq!(options(&v, "/data"), want, "{listed}");
            let want = [
                "/ vda3 /@rootfs",
                "/boot vda1 -",
                "/data vda3 /@b",
                "/mnt/a vda3 /@a",
            ];
            assert_eq!(sources_of(&v), want, "{listed}");
            let twice = listed.matches("subvol").count() > 1;
            assert_eq!(notes(&v).contains(&"fstab_twice"), twice, "{listed}");
        }
        // One of each says one thing, and bko-holt reads it as the kernel does.
        for listed in [
            "defaults,subvol=@b",
            "subvol=/@b,compress=zstd:1",
            "subvolid=259",
            "subvolid=259,subvol=/@b",
            "subvol=/@b,subvolid=259,x-systemd.device-timeout=0",
        ] {
            let v = made(&of(listed), &[]);
            assert_eq!(options(&v, "/data"), listed);
            assert!(!notes(&v).contains(&"fstab_twice"));
        }
        // The top level has a second number, which bko-holt doesn't know.
        let f = on_btrfs(&[ROOTFS, ("/top", "subvolid=0", TOP_LEVEL), hand]);
        assert_eq!(options(&made(&f, &[]), "/top"), "subvolid=5");
        // And for `/`.
        let two = ("/", "subvol=@old,subvol=@rootfs", ROOTFS.2);
        for all in [&[two, HOME, hand][..], &[two, HOME]] {
            let v = made(&on_btrfs(all), &[]);
            assert_eq!(options(&v, "/"), "subvol=@rootfs");
            assert!(!tree(&v).0.iter().any(|(_, p)| p == "@old"));
        }
    }

    /// What is mounted at one place more than once is there once, as the last of them.
    #[test]
    fn a_place_that_is_twice_in_the_list_of_mounts_is_one_source() {
        let x = ("/srv/x", "", "subvolid=258,subvol=/@x");
        let want = [
            "/ vda3 /@rootfs",
            "/boot vda1 -",
            "/home vda3 /@home",
            "/srv/x vda3 /@x",
        ];
        for (more, at) in [
            (
                "/dev/vda3 /home btrfs ro,noatime,subvolid=257,subvol=/@home",
                "/home",
            ),
            (
                "/dev/vda3 / btrfs rw,noatime,subvolid=256,subvol=/@rootfs",
                "/",
            ),
            ("/dev/vda1 /boot ext4 ro,relatime", "/boot"),
            (
                "/dev/vda3 /srv/x btrfs ro,noatime,subvolid=258,subvol=/@x",
                "/srv/x",
            ),
        ] {
            let mut f = on_btrfs(&[ROOTFS, HOME, x]);
            mount(&mut f, more);
            assert_eq!(sources_of(&made(&f, &[])), want, "{at}");
        }
        // Another one on top: that is what the backup has from there.
        let mut f = on_btrfs(&[ROOTFS, HOME, x]);
        mount(&mut f, "/dev/vda3 /srv/x btrfs rw,subvolid=259,subvol=/@y");
        let v = made(&f, &[]);
        let mut top = want;
        top[3] = "/srv/x vda3 /@y";
        assert_eq!(sources_of(&v), top);
        let all = [(256, "@rootfs"), (257, "@home"), (258, "@x"), (259, "@y")];
        assert_eq!(tree(&v).0, ids(&all));
        // The one below is made, since a record names it, and that it is empty is said.
        assert_eq!(
            told(&v, "mount_empty", "what"),
            "vda3 (/srv/x) gets a new, empty subvolume @x"
        );
        let why = told(&v, "mount_empty", "why");
        assert!(
            why.contains("hidden during the backup by what was mounted at /srv/x"),
            "{why}"
        );
    }

    /// A second btrfs that fstab has at one place, and that was mounted by hand where the
    /// system has its own directories.
    #[test]
    fn a_second_btrfs_goes_by_its_line_in_fstab() {
        for at in ["/usr", "/var", "/efi", "/boot/efi", "/mnt/d"] {
            let mut f = on_btrfs(&[ROOTFS, HOME, ("/srv/x", "", X)]);
            let hand = (at, "", "subvolid=256,subvol=/@d");
            second(&mut f, &[("/second", "subvol=@d", hand.2), hand]);
            let v = made(&f, &[]);
            let want = [
                "/ vda3 /@rootfs",
                "/boot vda1 -",
                "/home vda3 /@home",
                "/second vdb1 /@d",
                "/srv/x vda3 /@x",
            ];
            assert_eq!(sources_of(&v), want, "{at}");
            let texts = v.arr_at(&["mondo", "notes"]).iter();
            let mut texts = texts.filter_map(|n| n.get_str("text"));
            let text = format!("mounted in a second place too: /dev/vdb1 at {at}.");
            assert!(texts.any(|t| t.starts_with(&text)), "{at}");
        }
        // With no files from anywhere it is a data disk, whatever its place is called.
        let hand = |at| (at, "", "subvolid=256,subvol=/@d");
        let left_out = |f: &Facts, at: &str| {
            let v = made(f, &[]);
            assert!(open(&v).contains(&"disk_left_out"), "{at}: {:?}", open(&v));
            assert_eq!(v.arr_at(&["storage", "btrfs"]).len(), 1, "{at}");
            v
        };
        for at in ["/efi", "/boot/efi", "/mnt/d"] {
            let mut f = on_btrfs(&[ROOTFS, HOME]);
            second(&mut f, &[("/second", "subvol=@d", ""), hand(at)]);
            for at in [at, "/second"] {
                below(&mut f, &at[1..], 0);
            }
            left_out(&f, at);
        }
        // What it had on a place of the first one goes into that.
        let mut f = on_btrfs(&[ROOTFS, HOME, ("/srv/x", "subvol=@x", X)]);
        second(&mut f, &[("/second", "subvol=@d", ""), hand("/srv/x")]);
        below(&mut f, "second", 0);
        let v = left_out(&f, "/srv/x");
        let what = told(&v, "subvolume_differs", "what");
        assert!(what.contains("the files that the backup has from /srv/x go into that"));
    }

    /// The text KEY of each of V's points CODE.
    fn all_told<'a>(v: &'a Value, code: &str, key: &str) -> Vec<&'a str> {
        let all = v.arr_at(&["mondo", "open"]).iter();
        let all = all.filter(|o| o.get_str("code") == Some(code));
        all.filter_map(|o| o.get_str(key)).collect()
    }

    fn all_notes(v: &Value) -> String {
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let all: Vec<&str> = all.filter_map(|n| n.get_str("text")).collect();
        all.join("\n")
    }

    /// A subvolume whose own place something else hid: the backup has its files only from
    /// where somebody mounted it, and `load` doesn't mount it there.
    #[test]
    fn a_subvolume_whose_own_place_was_hidden_is_told_to_stay_empty() {
        let html = "subvolid=270,subvol=/@rootfs/var/www/html";
        let n = "subvolid=271,subvol=/@rootfs/srv/n";
        let itself = on_btrfs(&[ROOTFS, HOME, ("/var/www", "", html)]);
        let another = on_btrfs(&[ROOTFS, HOME, ("/srv", "", HOME.2), ("/mnt/n", "", n)]);
        let mut other = on_btrfs(&[ROOTFS, HOME]);
        mount(&mut other, "/dev/vdc1 /srv ext4 rw,relatime");
        below(&mut other, "srv", 5);
        mount(&mut other, &format!("/dev/vda3 /mnt/n btrfs rw,{n}"));
        below(&mut other, "mnt/n", 77);
        for (f, path, at, own, by) in [
            (
                itself,
                "@rootfs/var/www/html",
                "/var/www",
                "/var/www/html",
                "/var/www",
            ),
            (another, "@rootfs/srv/n", "/mnt/n", "/srv/n", "/srv"),
            (other, "@rootfs/srv/n", "/mnt/n", "/srv/n", "/srv"),
        ] {
            let v = made(&f, &[]);
            assert!(tree(&v).0.iter().any(|(_, p)| p == path));
            let what = all_told(&v, "mount_empty", "what");
            assert_eq!(
                what,
                [format!("vda3 ({at}) gets a new, empty subvolume {path}")]
            );
            let why = told(&v, "mount_empty", "why");
            let want = format!(
                "its own place, {own}, was hidden during the backup by what was mounted at {by}, \
                 and what the backup has of it from {at} becomes plain files there"
            );
            assert!(why.starts_with(&want), "{why}");
            assert!(told(&v, "mount_empty", "risk").starts_with("nothing is gone"));
            // It isn't a second copy.
            let notes = all_notes(&v);
            assert!(!notes.contains(&format!("vda3 at {at}")), "{notes}");
        }
    }

    /// What was mounted on top of one that fstab has: the backup has the files of that.
    #[test]
    fn what_was_on_top_of_a_subvolume_is_told_to_go_into_it() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        mount(&mut f, "/dev/vdc1 /home ext4 rw,relatime");
        let v = made(&f, &[]);
        let what = told(&v, "subvolume_differs", "what");
        assert_eq!(
            what,
            "/home was /dev/vdc1, on top of the btrfs on vda3, and /etc/fstab has the subvolume \
             @home there: the files that the backup has from /home go into that"
        );
        let risk = told(&v, "subvolume_differs", "risk");
        assert_eq!(risk, "what was in @home isn't in the backup");
        // And of one that is mounted for the restore as it was mounted by hand.
        let top = ("/mnt/top", "", TOP_LEVEL);
        let mut f = on_btrfs(&[ROOTFS, HOME, top, ("/srv/x", "subvol=@x", X)]);
        mount(&mut f, "/dev/vdc1 /mnt/top/@x ext4 rw,relatime");
        below(&mut f, "mnt/top/@x", 7);
        let v = made(&f, &[]);
        let what = told(&v, "subvolume_differs", "what");
        assert!(
            what.starts_with(
                "the files that the backup has from /mnt/top/@x were on /dev/vdc1, \
                              and go into the subvolume @x of the btrfs on vda3"
            ),
            "{what}"
        );
        let risk = told(&v, "subvolume_differs", "risk");
        assert!(
            risk.contains("What the backup has from /srv/x goes into @x too"),
            "{risk}"
        );
    }

    /// Files of two that go into one.
    #[test]
    fn two_subvolumes_whose_files_go_into_one_are_told_to_be_mixed() {
        let home = ("/home", "subvol=@home_new", HOME.2);
        let top = ("/mnt/top", "", TOP_LEVEL);
        let new = (
            "/srv/x",
            "subvol=@home_new",
            "subvolid=258,subvol=/@home_new",
        );
        let v = made(&on_btrfs(&[ROOTFS, home, top]), &[]);
        let risk = told(&v, "subvolume_differs", "risk");
        let want = "@home_new gets its files from /mnt/top/@home_new, and @home gets its files \
                    from /mnt/top/@home.  What the backup has from /mnt/top/@home_new goes into \
                    @home_new too, so that the files are mixed there: of two with one name the \
                    one that comes later in the backup stays";
        assert_eq!(risk, want);
        // By a line too.
        let v = made(&on_btrfs(&[ROOTFS, home, new, top]), &[]);
        let risk = told(&v, "subvolume_differs", "risk");
        let want = "What the backup has from /mnt/top/@home_new and /srv/x goes into @home_new \
                    too, so that the files are mixed there: of two with one name the one that \
                    comes later in the backup stays";
        assert!(risk.ends_with(want), "{risk}");
        let notes = all_notes(&v);
        assert!(
            !notes.contains("at /mnt/top, has what is at /home"),
            "{notes}"
        );
        assert!(
            notes.contains("at /mnt/top, has what is at /, /srv/x too"),
            "{notes}"
        );
        // Two lines with one that neither had.
        let a = ("/home", "subvol=@new", HOME.2);
        let b = ("/data", "subvol=@new", "subvolid=259,subvol=/@data");
        let v = made(&on_btrfs(&[ROOTFS, a, b]), &[]);
        let risks = all_told(&v, "subvolume_differs", "risk");
        assert_eq!(risks.len(), 2);
        assert!(risks[0].contains("What the backup has from /data goes into @new too"));
        assert!(risks[1].contains("What the backup has from /home goes into @new too"));
    }

    /// Something further up hid a place of fstab's, and showed a subvolume there itself.
    #[test]
    fn whose_files_hid_a_place_is_told_what_becomes_of_them() {
        let v = made(
            &on_btrfs(&[
                ROOTFS,
                ("/srv/n", "subvol=@n", "subvolid=257,subvol=/@n"),
                ("/srv", "", "subvolid=258,subvol=/@srv"),
                ("/mnt/y", "", "subvolid=259,subvol=/@srv/n"),
            ]),
            &[],
        );
        let risk = told(&v, "subvolume_differs", "risk");
        assert_eq!(
            risk,
            "they were in that, and what was in @n isn't in the backup, and @srv/n gets its files \
             from /mnt/y"
        );
    }

    /// A `noauto` line that `load` passes over doesn't keep files from what shows there.
    #[test]
    fn files_at_a_place_that_is_passed_over_are_told_to_go_into_what_is_there() {
        const DEEP: &str = "subvolid=257,subvol=/@rootfs/srv/n/deep";
        const NEW: &str = "subvolid=262,subvol=/@new";
        let f = on_btrfs(&[
            ROOTFS,
            ("/data", "subvol=/@rootfs/srv/n/deep", DEEP),
            ("/new", "subvol=/@new", NEW),
            ("/srv/n/deep", "noauto,subvol=/@old", ""),
            ("/srv/n", "", NEW),
            ("/srv/x", "", X),
        ]);
        let v = made(&f, &[]);
        let what = all_told(&v, "subvolume_differs", "what");
        let want = "the files that the backup has from /srv/n/deep were in a directory of the \
                    subvolume @new, and go into the subvolume @rootfs/srv/n/deep of the btrfs on \
                    vda3, which is there for the restore";
        assert_eq!(what, [want]);
        let risk = told(&v, "subvolume_differs", "risk");
        assert!(
            risk.contains("What the backup has from /data goes into @rootfs/srv/n/deep too"),
            "{risk}"
        );
    }

    /// Without the log's list of mounts, or its line for `/`, each place had what fstab says.
    #[test]
    fn where_no_record_says_what_was_there_fstab_is_believed() {
        let f = on_btrfs(&[ROOTFS, HOME]);
        let mut cut = f.clone();
        here(&mut cut.mounts).retain(|m| !["/", "/home"].contains(&&m.target[..]));
        for f in [no_log(f), cut] {
            let v = made(&f, &[]);
            assert!(!open(&v).contains(&"mount_empty"));
            assert!(!open(&v).contains(&"subvolume_differs"));
            // Only the one that the backup has no files from is empty.
            let mut f = f.clone();
            below(&mut f, "home", 0);
            let what = made(&f, &[]);
            let what = all_told(&what, "mount_empty", "what");
            assert_eq!(what, ["vda3 (/home) gets a new, empty subvolume @home"]);
        }
    }

    /// The mountlist has a btrfs at its place in fstab, whatever was mounted there.
    #[test]
    fn one_on_the_place_of_another_is_no_damaged_record() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        let shown = "subvolid=256,subvol=/@d";
        second(
            &mut f,
            &[("/data", "noauto,subvol=@d", ""), ("/mnt/d", "", shown)],
        );
        mount(&mut f, &format!("/dev/vda3 /data btrfs rw,{X}"));
        let v = made(&f, &[]);
        let rows = v.arr_at(&["storage", "mounts"]).iter();
        let mut rows = rows.filter(|m| m.get_str("target") == Some("/data"));
        assert_eq!(rows.next().unwrap().get_str("device"), Some("vda3"));
        for what in all_told(&v, "not_known", "what") {
            assert!(!what.contains("what was mounted at"), "{what}");
        }
        // Then `load` mounts the line there, and the files go into that.
        let what = all_told(&v, "subvolume_differs", "what");
        let want = "/etc/fstab has the subvolume @d of the btrfs on vdb1 there: the files that \
                    the backup has from /data go into that";
        assert!(what.iter().any(|w| w.ends_with(want)), "{what:?}");
    }

    /// `load` doesn't make a snapshot of Timeshift's that isn't in the backup.
    #[test]
    fn a_snapshot_of_timeshifts_that_was_not_mounted_is_not_made() {
        const PATH: &str = "timeshift-btrfs/snapshots/2026-12-24_10-00-01/@";
        let listed = format!("noauto,subvol=/{PATH}");
        let snap = ("/mnt/snap", &listed[..], "");
        let mut f = on_btrfs(&[ROOTFS, HOME, snap, ("/srv/x", "", X)]);
        below(&mut f, "mnt/snap", 0);
        let v = made(&f, &[]);
        assert!(!tree(&v).0.iter().any(|(_, p)| p == PATH));
        let what = told(&v, "mount_empty", "what");
        assert_eq!(
            what,
            format!("vda3 (/mnt/snap) doesn't get the subvolume {PATH}")
        );
        // It mounts all lines where nothing was mounted by hand, and makes it then.
        let mut f = on_btrfs(&[ROOTFS, HOME, snap]);
        below(&mut f, "mnt/snap", 0);
        let v = made(&f, &[]);
        assert!(tree(&v).0.iter().any(|(_, p)| p == PATH));
        let what = told(&v, "mount_empty", "what");
        assert!(what.ends_with(&format!("gets a new, empty subvolume {PATH}")));
        // And the top level by hand has it.
        let mut f = on_btrfs(&[ROOTFS, HOME, snap, ("/mnt/top", "", TOP_LEVEL)]);
        below(&mut f, "mnt/snap", 0);
        let v = made(&f, &[]);
        assert!(tree(&v).0.iter().any(|(_, p)| p == PATH));
        assert!(!open(&v).contains(&"mount_empty"));
    }

    /// The kernel lists a place without the slash that fstab can have behind it.
    #[test]
    fn a_slash_behind_a_place_in_fstab_says_nothing() {
        let of = |place: &str| {
            let mut f = on_btrfs(&[ROOTFS, ("/home", "", HOME.2)]);
            let text = format!("UUID={ROOT} {place} btrfs subvol=@home 0 0\n");
            let own = super::super::tables::fstab(text.as_bytes()).unwrap();
            here(&mut f.fstab).extend(own);
            made(&f, &[])
        };
        let plain = of("/home");
        for place in ["/home/", "//home", "/./home//"] {
            let v = of(place);
            assert!(!open(&v).contains(&"not_mounted"), "{place}");
            assert!(!notes(&v).contains(&"mounted_by_hand"), "{place}");
            assert_eq!(v.get("storage"), plain.get("storage"), "{place}");
        }
    }

    /// Whoever looks for what lay in the top level finds it said, and of which btrfs.
    #[test]
    fn the_files_in_the_top_level_are_said_to_be_lost() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        second(
            &mut f,
            &[("/second", "subvol=@d", "subvolid=256,subvol=/@d")],
        );
        let v = made(&f, &[]);
        let what = told(&v, "btrfs_lost", "what");
        let mut own = what
            .split(".  ")
            .filter(|c| c.contains("in the top level itself"));
        let clause = own.next().unwrap();
        for word in ["files", "top level", "vda3", "vdb1"] {
            assert!(clause.contains(word), "{word}: {clause}");
        }
        let mut f = on_btrfs(&[ROOTFS, HOME, ("/mnt/top", "", TOP_LEVEL)]);
        second(
            &mut f,
            &[("/second", "subvol=@d", "subvolid=256,subvol=/@d")],
        );
        let v = made(&f, &[]);
        let what = told(&v, "btrfs_lost", "what");
        let mut own = what
            .split(".  ")
            .filter(|c| c.contains("in the top level itself"));
        let clause = own.next().unwrap();
        assert!(
            clause.contains("vdb1") && !clause.contains("vda3"),
            "{clause}"
        );
    }

    #[test]
    fn a_subvolume_without_files_comes_back_empty_and_that_is_said() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        below(&mut f, "home", 0);
        let v = made(&f, &[]);
        let what = told(&v, "mount_empty", "what");
        assert_eq!(what, "vda3 (/home) gets a new, empty subvolume @home");
        // One that wasn't mounted.
        let mut f = on_btrfs(&[ROOTFS, ("/old", "noauto,subvol=@old", "")]);
        below(&mut f, "old", 0);
        let v = made(&f, &[]);
        assert!(told(&v, "mount_empty", "why").contains("wasn't mounted during the backup"));
        // And the top level.
        let mut f = on_btrfs(&[ROOTFS, ("/top", "subvol=/", "subvolid=5,subvol=/")]);
        below(&mut f, "top", 0);
        let v = made(&f, &[]);
        let what = told(&v, "mount_empty", "what");
        assert_eq!(what, "vda3 (/top) is made, but its top level stays empty");
    }

    #[test]
    fn where_fstab_has_another_one_than_was_mounted_it_is_told() {
        let f = on_btrfs(&[ROOTFS, ("/home", "subvol=@new", HOME.2)]);
        let v = made(&f, &[]);
        let what = told(&v, "subvolume_differs", "what");
        assert!(what.contains("was the subvolume @home"), "{what}");
        assert!(what.contains("/etc/fstab has the subvolume @new"), "{what}");
        assert_eq!(level(&v, "subvolume_differs"), "loss");
        // Nothing was mounted there, but the backup has files.
        let f = on_btrfs(&[ROOTFS, ("/home", "subvol=@home", "")]);
        let v = made(&f, &[]);
        let what = told(&v, "subvolume_differs", "what");
        assert!(what.contains("was mounted at /home, and"), "{what}");
    }

    #[test]
    fn a_swap_file_on_it_is_told_to_need_work() {
        let mut f = on_btrfs(&[ROOTFS]);
        line(&mut f, "/swap/file none swap sw");
        let v = made(&f, &[]);
        assert!(told(&v, "swap_file", "what").contains("/swap/file"));
        // Not one on another file system.
        let mut f = on_btrfs(&[ROOTFS]);
        line(&mut f, "/boot/swapfile none swap sw");
        assert!(!open(&made(&f, &[])).contains(&"swap_file"));
        let mut f = deb();
        line(&mut f, "/swapfile none swap sw");
        assert!(!open(&made(&f, &[])).contains(&"swap_file"));
    }

    /// Each line can name the file system in its own way.
    #[test]
    fn a_label_in_any_of_its_lines_is_its_own() {
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        for l in here(&mut f.fstab).iter_mut().filter(|l| l.file == "/home") {
            l.spec = "LABEL=data".into();
        }
        for f in [f.clone(), no_log(f)] {
            let v = made(&f, &[]);
            let c = at(&v, "/storage/disks/0/partitions/2/content");
            assert_eq!(c.get_str("label"), Some("data"));
            assert_eq!(c.get_str("uuid"), Some(ROOT));
            let lines = v.arr_at(&["storage", "fstab"]).iter();
            let mut home = lines.filter(|l| l.get_str("file") == Some("/home"));
            assert_eq!(home.next().unwrap().get_str("resolves_to"), Some("vda3"));
        }
    }

    /// `load` numbers them from 256 on, and passes over the IDs between.
    #[test]
    fn an_id_that_cannot_be_given_again_is_said_or_refused() {
        let far = |listed| on_btrfs(&[ROOTFS, ("/srv", listed, "subvolid=9000,subvol=/@srv")]);
        let v = made(&far("subvol=@srv"), &[]);
        assert!(told(&v, "btrfs_lost", "what").contains("with new IDs for @srv"));
        refused(
            &far("subvolid=9000"),
            &[],
            "btrfs",
            "names the subvolume @srv of the btrfs on vda3 by its ID, 9000",
        );
        let of = |all: &[u64]| {
            let one = |n: &u64| Subvolume {
                id: Some(*n),
                path: n.to_string(),
            };
            let all: Vec<_> = all.iter().map(one).collect();
            other_ids(&all).first().and_then(|s| s.id)
        };
        assert_eq!(of(&[256, 257, 256 + 2 + GAP]), None);
        assert_eq!(of(&[256, 257, 256 + 3 + GAP]), Some(259 + GAP));
        assert_eq!(of(&[255]), Some(255));
    }

    /// Behind a gap that is too wide each one gets another ID, not only the first.
    #[test]
    fn each_id_behind_a_wide_gap_is_said_or_refused() {
        const A: &str = "subvolid=9000,subvol=/@a";
        const B: &str = "subvolid=9001,subvol=/@b";
        // After a gap that `load` does pass over.
        const C: &str = "subvolid=9005,subvol=/@c";
        let with = |home, a, b, c| {
            on_btrfs(&[
                ROOTFS,
                ("/home", home, HOME.2),
                ("/srv", a, A),
                ("/opt", b, B),
                ("/var/c", c, C),
            ])
        };
        let [a, b, c] = ["subvol=@a", "subvol=@b", "subvol=@c"];
        // One before the gap keeps its ID.
        for home in ["subvol=@home", "subvolid=257"] {
            let v = made(&with(home, a, b, c), &[]);
            let what = told(&v, "btrfs_lost", "what");
            assert!(what.contains("with new IDs for @a, @b, @c"), "{what}");
        }
        for (a, b, c, (path, id)) in [
            ("subvolid=9000", b, c, ("@a", 9000)),
            (a, "subvolid=9001", c, ("@b", 9001)),
            (a, B, c, ("@b", 9001)),
            (a, b, "subvolid=9005", ("@c", 9005)),
        ] {
            let text = format!(
                "{FSTAB} names the subvolume {path} of the btrfs on vda3 by its ID, {id}, and that"
            );
            refused(&with("subvol=@home", a, b, c), &[], "btrfs", &text);
        }
        // A loader's file goes by one.
        let mut f = on_btrfs(&[("/", b, B), ("/srv", a, A)]);
        flags(&mut f, "rootflags=subvol=@b");
        let what = told(&made(&f, &[]), "btrfs_lost", "what").to_string();
        assert!(what.contains("with new IDs for @a, @b"), "{what}");
        flags(&mut f, "rootflags=subvolid=9001");
        let text = "names the subvolume @b of the btrfs on vda3 by its ID, 9001, and that";
        refused(&f, &[], "btrfs", text);
    }

    /// A gap can be too wide only once a snapshot in it is left out, which `load` doesn't make.
    #[test]
    fn a_gap_counts_without_a_snapshot_that_is_not_made() {
        let with = |a| {
            let slot = "subvolid=4000,subvol=/@rootfs/.snapshots/1/snapshot";
            let a = ("/srv", a, "subvolid=8000,subvol=/@a");
            on_btrfs(&[ROOTFS, ("/mnt/one", "", slot), a])
        };
        let v = made(&with("subvol=@a"), &[]);
        assert_eq!(tree(&v).0, ids(&[(256, "@rootfs"), (8000, "@a")]));
        let what = told(&v, "btrfs_lost", "what");
        assert!(what.contains("with new IDs for @a"), "{what}");
        let text = "names the subvolume @a of the btrfs on vda3 by its ID, 8000, and that";
        refused(&with("subvolid=8000"), &[], "btrfs", text);
    }

    #[test]
    fn what_a_line_shows_is_found_in_the_layout() {
        let f = on_btrfs(&[
            ("/", "defaults", ROOTFS.2),
            ("/home", "subvolid=257", HOME.2),
            ("/top", "subvol=/", "subvolid=5,subvol=/"),
        ]);
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        let lines = v.arr_at(&["storage", "fstab"]).iter();
        let own = lines.filter(|l| l.get_str("type") == Some(KIND));
        let all: Vec<_> = own.map(|l| wanted(&v, c, l)).collect();
        let want = ["@rootfs", "@home", ""].map(|p| Some(p.to_string()));
        assert_eq!(all, want);
    }
}
