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

/// A mount, as either of the log's lists has it.
#[derive(Clone, Copy, PartialEq)]
struct Line<'a> {
    source: &'a str,
    /// Without a slash at the end, but for `/`.
    at: &'a str,
    kind: &'a str,
}

impl<'a> Line<'a> {
    fn new(source: &'a str, target: &'a str, kind: &'a str) -> Self {
        let at = trim(target);
        Self { source, at, kind }
    }

    /// Whether it is the file system on the device NAME.
    fn is_on(&self, work: &Work<'_>, name: &str) -> bool {
        work.device(self.source).as_deref() == Some(name)
    }
}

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
        // autorewritten
        let (source, kind) = (show(self.source.as_bytes()), show(self.kind.as_bytes()));
        // Without a device the source is often the type once more, or `none`.
        let what = if self.source == self.kind || self.source == "none" {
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
    // autorewritten
    let place = trim(place);
    // Both lists have what is mounted over `/`, but no program that runs already sees it.
    if place == "/" {
        return None;
    }
    let mounts = work.facts.mounts.here().into_iter().flatten();
    let lines = mounts.clone();
    let lines: Vec<Line<'a>> = lines
        .map(|m| Line::new(&m.source, &m.target, &m.fstype))
        .collect();
    let top = topmost(work, name, place, &lines)?;
    if top.is_on(work, name) || another_name(top.source) {
        return None;
    }
    let over = lines.iter().any(|l| l.at == place && l.is_on(work, name));
    // Fstab has this one further up too, and nothing of NAME's was hidden: then NAME's
    // just wasn't mounted, and nothing else took its place.
    if top.at != place && !over && by_fstab(work, &top) {
        return None;
    }
    // `df` has no options.
    let mut same = mounts.filter(|m| m.source == top.source && trim(&m.target) == top.at);
    let options = same.next_back().map_or("", |m| &m.options);
    let Line { source, at, kind } = top;
    (!shows(&top, options, place)).then_some(Top {
        source,
        kind,
        by: at,
        over,
    })
}

/// The mount whose files were to be seen at PLACE, by LINES, those of `mount`, and by `df`.
/// It can be the one of NAME itself.  `None` where nothing was there, and where the two don't
/// say it for certain.
fn topmost<'a>(work: &Work<'a>, name: &str, place: &str, lines: &[Line<'a>]) -> Option<Line<'a>> {
    // autorewritten
    let facts = work.facts;
    let df = facts.df.here().into_iter().flatten();
    let df: Vec<Line<'a>> = df
        .map(|d| Line::new(&d.device, &d.target, &d.kind))
        .collect();
    // `df` comes first, as it has numbers only of what can be seen.
    let there: Vec<&Line<'a>> = df.iter().filter(|l| l.at == place).collect();
    if let Some(last) = there.last() {
        let own = there.iter().filter(|l| l.is_on(work, name)).count();
        if own == 0 || own == there.len() {
            return Some(**last);
        }
        // An older `df` has what is hidden too: then the order in the other list decides.
    } else if facts.mounts.here().is_none() {
        return above(work, &df, place);
    }

    let seen = visible(facts);
    // Of those at one place only the last can be seen.
    let seen_at = |p| (0..lines.len()).find(|&i| seen[i] && lines[i].at == p);
    let i = ups(place).find_map(seen_at)?;
    let top = lines[i];
    // A later `autofs` between the two: the list doesn't say what the first look mounted.
    let mut later = lines[i + 1..].iter().filter(|l| l.kind == "autofs");
    if later.any(|l| is_below(place, l.at) && is_below(l.at, top.at)) {
        return None;
    }
    if there.is_empty() && top.is_on(work, name) {
        // `df` should have it then.  If it has another one instead, the list may lack that.
        return above(work, &df, place).filter(|l| !lines.contains(l));
    }
    Some(top)
}

/// What was mounted above PLACE by DF, which has nothing there, if fstab hasn't got it.
fn above<'a>(work: &Work<'_>, df: &[Line<'a>], place: &str) -> Option<Line<'a>> {
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    let own = lines.find(|f| trim(&f.file) == place)?;
    // One that is mounted at the first look can have come after the list was made.
    if own.options.split(',').any(|o| o == "x-systemd.automount") {
        return None;
    }
    let up = ups(place).find_map(|p| df.iter().rfind(|l| l.at == p))?;
    (!by_fstab(work, up)).then_some(*up)
}

/// Whether fstab has L where that was mounted.
fn by_fstab(work: &Work<'_>, l: &Line<'_>) -> bool {
    // autorewritten
    let device = work.device(l.source);
    if device.is_some() && work.at(l.at) == device.as_deref() {
        return true;
    }
    // What is on no device can have another source in fstab: there the type is enough.
    let no_device = !l.source.starts_with("/dev/");
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    lines.any(|f| {
        let same = f.spec == l.source || (no_device && f.fstype == l.kind);
        same && trim(&f.file) == l.at
    })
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
    // A device has files of its own, and the paths of a share are another machine's.
    if l.source.starts_with("/dev/") || share(l.source, l.kind) {
        return false;
    }
    let mut words = l.source.split(':').chain(options.split([',', ':', '=']));
    words.any(|w| w.starts_with('/') && is_below(w, place))
}

/// Where else the file system on NAME could be seen than at PLACE, with files in the backup.
pub(super) fn also_seen<'a>(work: &Work<'a>, name: &str, place: &str) -> BTreeSet<&'a str> {
    // autorewritten
    let facts = work.facts;
    let place = trim(place);
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts
        .zip(visible(facts))
        .filter(|(_, seen)| *seen)
        .map(|(m, _)| (&m.source, &m.target));
    let df = facts.df.here().into_iter().flatten();
    mounts
        .chain(df.map(|d| (&d.device, &d.target)))
        .filter(|(source, _)| work.device(source).as_deref() == Some(name))
        .map(|(_, target)| trim(target))
        .filter(|at| *at != place && files_at(facts, at) > 0)
        .collect()
}

/// PATH with REST below it; either can be empty.
fn below(path: &str, rest: &str) -> String {
    let rest = rest.trim_start_matches('/');
    match (path, rest) {
        (_, "") => path.into(),
        ("", _) => rest.into(),
        _ => format!("{path}/{rest}"),
    }
}

/// What is mounted at each place, by its name without a slash at the end, but for `/`.
/// `None`: something is, but no record says what it shows.
type Mounts = BTreeMap<String, Option<Spot>>;

/// What is at PLACE, and the place of the mount that has it: there or the nearest above.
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

/// Whether the backup has files from PLACE.  `None`: only that there are some here or beside
/// it, since only mount points have a number.
fn has_files(facts: &Facts, place: &str) -> Option<bool> {
    // autorewritten
    let counted = |p: &str| facts.names.below.contains_key(p.trim_start_matches('/'));
    if place == "/" {
        return Some(true);
    }
    if counted(place) {
        return Some(files_at(facts, place) > 0);
    }
    // Where the nearest one above has none, there are none here.  `/` always has some.
    let up = ups(place).find(|p| counted(p)).unwrap_or("/");
    let none = (up != "/" && files_at(facts, up) == 0) || left::not_read(facts, place);
    none.then_some(false)
}

/// The flows of each of TREES, in the order of their places.  Where the log's list of mounts
/// has nothing, not even `/`, the place had what fstab says.
pub(super) fn all(work: &Work<'_>, trees: &[Tree]) -> Vec<Vec<Flow>> {
    // autorewritten
    let (seen, back) = (seen_mounts(work, trees), restored_mounts(work, trees));
    let mut places: BTreeSet<String> = seen.keys().chain(back.keys()).cloned().collect();
    for (at, spot) in seen.iter().chain(&back) {
        if let Some(spot) = spot {
            places.extend(inner_places(trees, at, spot));
        }
    }
    let flow = |place: String| {
        let to = at(&back, &place).and_then(|(_, to)| to);
        let (by, from) = match at(&seen, &place) {
            Some((by, from)) => (by.clone(), from),
            None => (String::new(), to.clone()),
        };
        Flow {
            files: has_files(work.facts, &place),
            at: place,
            from,
            by,
            to,
        }
    };
    let flows: Vec<Flow> = places.into_iter().map(flow).collect();
    let of = |t: &Tree| {
        let on = |s: &Option<Spot>| s.as_ref().is_some_and(|s| s.on == t.device);
        let own = flows.iter().filter(|f| on(&f.from) || on(&f.to));
        own.cloned().collect()
    };
    trees.iter().map(of).collect()
}

/// What could be seen at each place during the backup.
fn seen_mounts(work: &Work<'_>, trees: &[Tree]) -> Mounts {
    // autorewritten
    let facts = work.facts;
    let mounts = facts.mounts.here().into_iter().flatten();
    let mut out = Mounts::new();
    for (m, _) in mounts.zip(visible(facts)).filter(|(_, seen)| *seen) {
        // What the layout doesn't make keeps the name that `mount` has for it.
        let on = work.device(&m.source).unwrap_or_else(|| m.source.clone());
        let tree = trees.iter().find(|t| t.device == on && m.fstype == KIND);
        // Of a btrfs the tree knows the subvolume; any other shows its top level.
        let path = match tree {
            Some(t) => t.shown.get(&m.target).cloned(),
            None => Some(String::new()),
        };
        let spot = path.map(|path| Spot { on, path });
        out.insert(trim(&m.target).into(), spot);
    }
    out
}

/// What `load` mounts at each place for the restore.
fn restored_mounts(work: &Work<'_>, trees: &[Tree]) -> Mounts {
    // autorewritten
    let mut out = Mounts::new();
    let mut add = |at: &str, on: &str, path: &str| {
        let (on, path) = (on.to_string(), path.to_string());
        out.insert(trim(at).into(), Some(Spot { on, path }));
    };
    // It leaves out the idle lines of fstab only where something was mounted by hand.
    let by_hand = trees.iter().any(|t| !t.by_hand.is_empty());
    let left_out = |at: &String| {
        let mut fstab = work.facts.fstab.here().into_iter().flatten();
        by_hand && fstab.any(|l| l.file == *at && idle(work, l))
    };
    for (name, c) in work.contents.iter().filter(|(_, c)| c.kind != KIND) {
        // `fs` keeps only paths, not a word like `none`, which the mountlist can have instead.
        for at in c.mounts().filter(|at| at.starts_with('/') && !left_out(at)) {
            add(at, name, "");
        }
    }
    for t in trees {
        for (at, path) in t.listed.iter().filter(|(at, _)| !t.left.contains(*at)) {
            add(at, &t.device, path);
        }
        for at in &t.by_hand {
            // `by_hand` has the places without a slash at the end, `shown` as `mount` has them.
            if let Some((_, path)) = t.shown.iter().find(|(s, _)| trim(s) == at) {
                add(at, &t.device, path);
            }
        }
    }
    out
}

/// Where the subvolumes that are somewhere in SPOT show, with SPOT mounted at PLACE.
fn inner_places(trees: &[Tree], place: &str, spot: &Spot) -> impl Iterator<Item = String> {
    let tree = trees.iter().find(|t| t.device == spot.on);
    let subvolumes = tree.into_iter().flat_map(|t| &t.subvolumes);
    let inner = subvolumes.filter(|s| s.path != spot.path && is_in(&s.path, &spot.path));
    inner.map(|s| {
        let rest = s.path[spot.path.len()..].trim_start_matches('/');
        format!("{}/{rest}", place.trim_end_matches('/'))
    })
}
