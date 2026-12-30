//! What was at each place during the backup, and what is there for the restore: so where
//! the files of a btrfs go, and which other file systems lay on top of what fstab has.
//! docs/design/mondo-layout.md, "btrfs", "Mounted by hand".

use super::Facts;
use super::btrfs::{KIND, Tree, idle, is_below, is_in, trim};
use super::left;
use super::make::Work;
use super::refuse::files_at;
use super::tables::share;
use crate::entry::show;
use std::collections::{BTreeMap, BTreeSet};

/// A directory of a file system: its device, and the path from its top level, without a
/// slash at either end.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Spot {
    pub on: String,
    pub path: String,
}

/// What the backup has from one place, down to the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Flow {
    /// Without a slash at the end, but for `/`.
    pub at: String,
    /// What was there.  `None`: a mount of which no record says what it showed.
    pub from: Option<Spot>,
    /// Where that was mounted: here or further up.  Empty: no record says it.
    pub by: String,
    /// What the files go into.
    pub to: Option<Spot>,
    /// Whether there are any.  `None`: only that there are some here or beside it, since files
    /// are counted at mount points only, and this place isn't one.
    pub files: Option<bool>,
}

impl Flow {
    /// Whether they go into what they were in.
    pub(super) fn stays(&self) -> bool {
        self.from.is_some() && self.from == self.to
    }
}

/// Which of `mount`'s lines could be seen during the backup.  What is mounted later at the
/// same place, or above it, hides one.
///
/// Nothing is hidden by a later `/`, but another `/`: the initramfs mounts `/proc` and the
/// like first and moves them there, so that `/` comes after them.  And an `autofs` neither
/// hides nor is seen: it only stands for a mount that is made at the first look.
pub(super) fn visible(facts: &Facts) -> Vec<bool> {
    // autorewritten
    let mounts = facts.mounts.here().map_or(&[][..], |m| m);
    let mut out = vec![false; mounts.len()];
    // From the last line back, so that all that can hide a line come before it.
    let mut later: BTreeSet<&str> = BTreeSet::new();
    for (m, seen) in mounts.iter().zip(&mut out).rev() {
        if m.fstype == "autofs" {
            continue;
        }
        let at = trim(&m.target);
        *seen = !ups(at).any(|up| later.contains(up));
        later.insert(at);
    }
    out
}

/// The place AT and those above it, the lowest first.  `/` is only there if AT is that.
fn ups(at: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(at), |own| {
        let up = &own[..own.rfind('/')?];
        (!up.is_empty()).then_some(up)
    })
}

/// One line of the log's lists: what was mounted, where, and as which type.
type Line<'a> = (&'a str, &'a str, &'a str);

/// What the files were in that the backup has from a place, where that isn't what fstab has
/// there.
pub(super) struct Top<'a> {
    pub source: &'a str,
    pub kind: &'a str,
    /// Where it was mounted: at the place itself, or further up.
    pub by: &'a str,
    /// Whether the list has what fstab says at the place too, so that it was hidden.
    pub over: bool,
}

impl Top<'_> {
    /// It, as the log has it, seen from the place AT.
    pub(super) fn shown(&self, at: &str) -> String {
        let (source, kind) = (show(self.source.as_bytes()), show(self.kind.as_bytes()));
        let what = if [self.kind, "none"].contains(&self.source) {
            kind
        } else {
            format!("{source} ({kind})")
        };
        if self.by == trim(at) {
            return what;
        }
        let by = show(self.by.as_bytes());
        format!("a directory of {what}, which was mounted at {by}")
    }
}

/// What was on top of the file system on the device NAME at PLACE, where fstab has it, or was
/// there instead of it.  `None` too where that one wasn't mounted at all and nothing else took
/// its place, and where the log doesn't say for certain what was there.
pub(super) fn on_top<'a>(work: &Work<'a>, name: &str, place: &str) -> Option<Top<'a>> {
    let facts = work.facts;
    let place = trim(place);
    // What is mounted over `/` no program sees that runs already, though both lists have it.
    if place == "/" {
        return None;
    }
    let is_own = |l: &Line<'_>| work.device(l.0).as_deref() == Some(name);
    let mounts = facts.mounts.here().map_or(&[][..], |m| m);
    let lines = mounts.iter();
    let lines: Vec<Line<'a>> = lines
        .map(|m| (&*m.source, trim(&m.target), &*m.fstype))
        .collect();
    let over = lines.iter().any(|l| l.1 == place && is_own(l));
    // `df` has numbers only of what can be seen.
    let df = facts.df.here().into_iter().flatten();
    let df: Vec<Line<'a>> = df
        .map(|d| (&*d.device, trim(&d.target), &*d.kind))
        .collect();
    let there: Vec<_> = df.iter().filter(|l| l.1 == place).collect();
    let own = there.iter().filter(|l| is_own(l)).count();
    let top = match there.last() {
        Some(l) if own == 0 => **l,
        Some(_) if own == there.len() => return None,
        None if facts.mounts.here().is_none() => above(work, &df, place)?,
        last => {
            let i = seen_at(facts, &lines, place)?;
            let l = lines[i];
            // The list doesn't say what is mounted at the first look.
            let mut later = lines[i + 1..].iter().filter(|l| l.2 == "autofs");
            if later.any(|a| is_below(place, a.1) && is_below(a.1, l.1)) {
                return None;
            }
            if is_own(&l) && last.is_none() {
                // `df` should have it then.  What that has instead can be missing here.
                above(work, &df, place).filter(|l| !lines.contains(l))?
            } else {
                Some(l).filter(|l| l.1 == place || over || !by_fstab(work, l))?
            }
        }
    };
    let (source, by, kind) = top;
    // Its options are only in the list of mounts.
    let mut same = mounts
        .iter()
        .filter(|m| m.source == source && trim(&m.target) == by);
    let options = same.next_back().map_or("", |m| &*m.options);
    let known = !is_own(&top) && !another_name(source) && !shows(&top, options, place);
    known.then_some(Top {
        source,
        kind,
        by,
        over,
    })
}

/// Which of LINES, those of `mount`, was to be seen at PLACE or nearest above it, but for `/`.
fn seen_at(facts: &Facts, lines: &[Line<'_>], place: &str) -> Option<usize> {
    let seen = visible(facts);
    let last = |p| (0..lines.len()).rfind(|&i| seen[i] && lines[i].1 == p);
    ups(place).find_map(last)
}

/// What was mounted above PLACE by DF, which has nothing there, if fstab hasn't got it.
fn above<'a>(work: &Work<'_>, df: &[Line<'a>], place: &str) -> Option<Line<'a>> {
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    let own = lines.find(|f| trim(&f.file) == place)?;
    // One that is mounted at the first look can have come after the list was made.
    if own.options.split(',').any(|o| o == "x-systemd.automount") {
        return None;
    }
    let up = ups(place).find_map(|p| df.iter().rfind(|l| l.1 == p));
    up.filter(|l| !by_fstab(work, l)).copied()
}

/// Whether fstab has L where that was mounted.
fn by_fstab(work: &Work<'_>, l: &Line<'_>) -> bool {
    let (source, at, kind) = *l;
    let device = work.device(source);
    if device.is_some() && work.at(at) == device.as_deref() {
        return true;
    }
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    let same = |f: &str| f == kind && !source.starts_with("/dev/");
    lines.any(|f| trim(&f.file) == at && (f.spec == source || same(&f.fstype)))
}

/// Whether SOURCE can be a name of any device: `mount` shows the one that the kernel or an
/// initramfs used.
fn another_name(source: &str) -> bool {
    let all = ["/dev/block/", "/dev/disk/", "/dev/dm-", "/dev/root"];
    all.iter().any(|n| source.starts_with(n))
}

/// Whether L, mounted with OPTIONS, shows the files that are at PLACE below it, as an overlay
/// or gocryptfs does it: then its source or its options name that, or something in it.
fn shows(l: &Line<'_>, options: &str, place: &str) -> bool {
    let (source, _, kind) = *l;
    let words = source.split(':').chain(options.split([',', ':', '=']));
    let mut dirs = words.filter(|w| w.starts_with('/'));
    let other = source.starts_with("/dev/") || share(source, kind);
    !other && dirs.any(|w| is_below(trim(w), place))
}

/// Where else the file system on NAME could be seen than at PLACE, with files in the backup.
pub(super) fn also_seen<'a>(work: &Work<'a>, name: &str, place: &str) -> BTreeSet<&'a str> {
    let facts = work.facts;
    let mounts = facts
        .mounts
        .here()
        .into_iter()
        .flatten()
        .zip(visible(facts));
    let mounts = mounts
        .filter(|(_, v)| *v)
        .map(|(m, _)| (&m.source, &m.target));
    let df = facts.df.here().into_iter().flatten();
    let all = mounts.chain(df.map(|d| (&d.device, &d.target)));
    let own = all.filter(|(d, _)| work.device(d).as_deref() == Some(name));
    let own = own.map(|(_, at)| trim(at));
    own.filter(|at| *at != trim(place) && files_at(facts, at) > 0)
        .collect()
}

/// PATH with REST below it.
fn below(path: &str, rest: &str) -> String {
    let rest = rest.trim_start_matches('/');
    match (path, rest) {
        (p, "") => p.into(),
        ("", r) => r.into(),
        (p, r) => format!("{p}/{r}"),
    }
}

/// What is mounted at each place.
type Mounts = BTreeMap<String, Option<Spot>>;

/// What is at the place AT where ALL are mounted, and at which of them.
fn at<'a>(all: &'a Mounts, place: &str) -> Option<(&'a String, Option<Spot>)> {
    let mut up = ups(place).chain(["/"]);
    let (own, spot) = up.find_map(|p| all.get_key_value(p))?;
    let rest = &place[own.trim_end_matches('/').len()..];
    let spot = spot.as_ref().map(|s| Spot {
        on: s.on.clone(),
        path: below(&s.path, rest),
    });
    Some((own, spot))
}

/// Whether the backup has files from PLACE.  Only mount points have a number.
fn has_files(facts: &Facts, place: &str) -> Option<bool> {
    let counted = |p: &str| facts.names.below.contains_key(p.trim_start_matches('/'));
    if place == "/" {
        return Some(true);
    }
    if counted(place) {
        return Some(files_at(facts, place) > 0);
    }
    let up = ups(place).find(|p| counted(p)).unwrap_or("/");
    let none = left::not_read(facts, place) || (up != "/" && files_at(facts, up) == 0);
    none.then_some(false)
}

/// The flows of each of TREES, in the order of their places.  Where the log's list of mounts
/// has nothing, not even `/`, the place had what fstab says.
pub(super) fn all(work: &Work<'_>, trees: &[Tree]) -> Vec<Vec<Flow>> {
    let facts = work.facts;
    let rows = facts.mounts.here().map_or(&[][..], |m| m);
    let mut seen = Mounts::new();
    for (m, _) in rows.iter().zip(visible(facts)).filter(|(_, v)| *v) {
        let on = work.device(&m.source).unwrap_or_else(|| m.source.clone());
        let tree = trees.iter().find(|t| t.device == on && m.fstype == KIND);
        let path = tree.map_or(Some(String::new()), |t| t.shown.get(&m.target).cloned());
        let spot = path.map(|path| Spot { on, path });
        seen.insert(trim(&m.target).into(), spot);
    }
    let mut back = Mounts::new();
    let mut add = |at: &str, on: &str, path: &str| {
        let (on, path) = (on.to_string(), path.to_string());
        back.insert(trim(at).into(), Some(Spot { on, path }));
    };
    let some = trees.iter().any(|t| !t.by_hand.is_empty());
    let lines = || facts.fstab.here().into_iter().flatten();
    for (name, c) in work.contents.iter().filter(|(_, c)| c.kind != KIND) {
        let idle = |at: &String| some && lines().any(|l| l.file == *at && idle(work, l));
        let places = c.mounts().filter(|at| at.starts_with('/') && !idle(at));
        places.for_each(|at| add(at, name, ""));
    }
    for t in trees {
        let lines = t.listed.iter().filter(|(at, _)| !t.left.contains(*at));
        lines.for_each(|(at, path)| add(at, &t.device, path));
        for at in &t.by_hand {
            let shown = t.shown.iter().find(|(s, _)| trim(s) == at);
            if let Some((_, path)) = shown {
                add(at, &t.device, path);
            }
        }
    }
    // And where a subvolume shows in one around it.
    let mut places: BTreeSet<String> = seen.keys().chain(back.keys()).cloned().collect();
    for (at, spot) in seen.iter().chain(&back) {
        let Some(spot) = spot else { continue };
        let tree = trees.iter().find(|t| t.device == spot.on);
        let inner = tree.into_iter().flat_map(|t| &t.subvolumes);
        for s in inner.filter(|s| s.path != spot.path && is_in(&s.path, &spot.path)) {
            let rest = s.path[spot.path.len()..].trim_start_matches('/');
            places.insert(format!("{}/{rest}", at.trim_end_matches('/')));
        }
    }
    let flow = |place: &String| {
        let to = at(&back, place).and_then(|(_, to)| to);
        let (by, from) = match at(&seen, place) {
            Some((by, from)) => (by.clone(), from),
            None => (String::new(), to.clone()),
        };
        Flow {
            at: place.clone(),
            from,
            by,
            to,
            files: has_files(facts, place),
        }
    };
    let flows: Vec<Flow> = places.iter().map(flow).collect();
    let on = |s: &Option<Spot>, t: &Tree| s.as_ref().is_some_and(|s| s.on == t.device);
    let own = |t: &Tree| {
        let own = flows.iter().filter(|f| on(&f.from, t) || on(&f.to, t));
        own.cloned().collect()
    };
    trees.iter().map(own).collect()
}
