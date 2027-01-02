//! Where the files of the backup go in a restore: the last look at a plan.
//!
//! At each place the backup has the files that were seen there when the dump
//! was made, and the restore puts them onto what it mounts at that place, or
//! above it, or leaves them out.  `Landing` works that out from the dump's
//! mounts and from the plan's own mounts and globs, and what load says of
//! hidden filesystems goes by it (load/covered.rs, load/elsewhere.rs).
//!
//! `landing_notes` looks at the whole of a finished plan with it.  A filesystem
//! that was mounted, and that the format stage makes anew, is to get the files
//! back that the backup has of it, from one of their places at least, and no
//! others.  Where it doesn't, and no note says so (`Told`), a WARNING does,
//! `not_restored`: `astray`, its files go elsewhere or nowhere; `mixed`, it gets
//! another's.  It changes no command and refuses nothing.
//!
//! It is silent on what the dump doesn't tell:
//!   - of whom the files are that were seen where a mount was that the dump
//!     doesn't list (a memory filesystem), or that is no source of the backup (a
//!     bind mount).  But the backup doesn't have there what that was over;
//!   - of a mount that looks hidden by its place in the order, or by its size,
//!     where the dump is an older one, which doesn't record what hid any
//!     (`covered::is_older`);
//!   - of files in a directory that the system itself mounts something on, by
//!     fstab: such a mount point is empty as a rule (`bare`).  But not where the
//!     restore doesn't mount that again (`under_notes`); and what was mounted by
//!     hand over a directory above may have had files at its place.
//!     Nor of files where the dump saw none (`empty`), nor of a disk's own /run.
//!
//! Nor does it look at what the restore leaves out on purpose, whatever is
//! mounted: scratch directories and the backup tool's own files.

use super::codes::{Note, NoteCode};
use super::commands::{Builder, Cmd};
use super::covered::{as_shown, mounted};
use super::elsewhere::{Moved, in_doubt, over};
use super::layout::all_devices;
use super::rawvol::{is_restic, snapshot_path};
use super::shared::{Plan, let_through_in_order, under_dir};
use super::shell_quote;
use super::snapid::is_id;
use super::unlisted::{Twice, follows_mounts};
use crate::covered::{self, Cover, Hidden, trim};
use crate::json::{Obj, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// A directory: the filesystem that it is on (`fs_of`), a btrfs with all its
/// subvolumes being one, and its path from the top of that.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Dir {
    fs: String,
    path: String,
}

impl Dir {
    pub(super) fn fs(&self) -> &str {
        &self.fs
    }

    /// Whether it is DIR, or below it.
    fn is_below(&self, dir: &Self) -> bool {
        self.fs == dir.fs && under_dir(&self.path, &dir.path)
    }

    /// Whether it is one of ALL, or below one.
    fn is_in(&self, all: &HashSet<Self>) -> bool {
        upwards(&self.path).any(|path| {
            all.contains(&Self {
                fs: self.fs.clone(),
                path: path.to_string(),
            })
        })
    }

    /// The directory REST below it.
    fn at(&self, rest: &str) -> Self {
        Self {
            fs: self.fs.clone(),
            path: join(&self.path, rest),
        }
    }
}

/// Places, and what each shows.  None: the dump doesn't tell.
type Shown = BTreeMap<String, Option<Dir>>;

/// The path REST below DIR.
fn join(dir: &str, rest: &str) -> String {
    match (dir.trim_end_matches('/'), rest.trim_matches('/')) {
        ("", "") => "/".to_string(),
        (dir, "") => dir.to_string(),
        (dir, rest) => format!("{dir}/{rest}"),
    }
}

/// The path P from DIR on, which it is at or below.
fn from<'a>(p: &'a str, dir: &str) -> &'a str {
    p.strip_prefix(dir.trim_end_matches('/')).unwrap_or(p)
}

/// The directory P and those above it, the deepest first.
fn upwards(p: &str) -> impl Iterator<Item = &str> {
    Path::new(p).ancestors().filter_map(Path::to_str)
}

/// The entry of MAP at the directory P, or else at the next one above.
fn nearest<'m, T>(map: &'m BTreeMap<String, T>, p: &str) -> Option<(&'m str, &'m T)> {
    let (at, found) = upwards(p).find_map(|dir| map.get_key_value(dir))?;
    Some((at, found))
}

/// The paths where SHOWN has the directory DIR.
fn views_in(shown: &Shown, dir: &Dir) -> Vec<String> {
    // autorewritten
    let mut views = Vec::new();
    for (place, top) in shown {
        let Some(top) = top.as_ref().filter(|top| dir.is_below(top)) else {
            continue;
        };
        let at = join(place, from(&dir.path, &top.path));
        // (Not where another place between the two hides it.)
        if nearest(shown, &at).is_some_and(|(seen, _)| seen == place) {
            views.push(at);
        }
    }
    views
}

/// The path that a glob of `glob_literal`'s is of.
fn literal(glob: &str) -> String {
    let mut path = String::new();
    let mut chars = glob.chars();
    while let Some(c) = chars.next() {
        path.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    path
}

/// `Landing::globs` of GLOBS.  (One of a directory itself is only of what that
/// has of its own, its mode and times, and not of what is in it.)
fn by_directory(globs: &[String]) -> HashMap<String, (usize, bool)> {
    // autorewritten
    let mut last = HashMap::new();
    for (i, glob) in globs.iter().enumerate() {
        let (is_out, glob) = match glob.strip_prefix('!') {
            Some(glob) => (true, glob),
            None => (false, &glob[..]),
        };
        if let Some(dir) = glob.strip_suffix("/**") {
            last.insert(literal(dir), (i, is_out));
        }
    }
    last
}

/// Where the restore puts files of the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Goes<'l> {
    /// It leaves them out.
    Out,
    /// Onto what it mounts at this place, theirs or one above it: into that
    /// directory there, where the plan tells.
    On(&'l str, Option<Dir>),
    /// It mounts nothing there or above.
    Nowhere,
}

/// What a note says of the files that the backup has at a place, and below:
/// they go THERE.
#[derive(Debug)]
pub(crate) struct Told {
    pub at: String,
    pub there: There,
    /// The filesystem that they are of, and the one that they go onto, if the
    /// note names those (`Builder::fs_of`).
    pub of: Option<String>,
    pub onto: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum There {
    /// Nowhere: they are left out.
    Out,
    /// Onto what is mounted at that very place.
    On,
    /// Into the directory of what is mounted above.
    Below,
}

/// Which filesystem a note is to name: that of the files, or the one that they
/// go onto.
#[derive(Clone, Copy)]
enum Whose {
    Own,
    Others,
}

/// What `landing_notes` goes by, from the stages before.
#[derive(Debug, Default)]
pub(crate) struct Last {
    /// The mount stage's mounts, in order.
    pub mounts: Vec<(String, Cmd)>,
    /// `Builder::tree_globs`.
    pub globs: Vec<String>,
    pub told: Vec<Told>,
    /// `unlisted_twice`'s notes.
    pub twice: Vec<Twice>,
}

impl Goes<'_> {
    /// Whether files that go to OTHER go to the same filesystem, or as these to
    /// none.
    fn is_as(&self, other: &Goes<'_>) -> bool {
        match (self, other) {
            (Goes::On(a, _), Goes::On(b, _)) => a == b,
            (a, b) => a == b,
        }
    }
}

impl There {
    /// Where files that the backup has at AT are, if they go to GOES.
    pub(super) fn of(at: &str, goes: &Goes<'_>) -> Self {
        match goes {
            Goes::On(place, _) if *place == at => Self::On,
            Goes::On(..) => Self::Below,
            Goes::Out | Goes::Nowhere => Self::Out,
        }
    }
}

/// A place that the backup was read from, or that the restore mounts something
/// at.
struct Place<'v> {
    /// What it shows.
    dir: Dir,
    /// The mount there, as an entry of `storage.mounts` has it.
    mount: Cow<'v, Value>,
    /// Whoever had that mounted there, it wasn't the system itself.
    by_hand: bool,
    /// An older dump doesn't tell whether that was hidden there.
    in_doubt: bool,
}

/// Places, by their paths.  None: something is there, but it isn't told what.
type Places<'v> = BTreeMap<String, Option<Place<'v>>>;

/// A place where a directory was seen.
struct View<'l> {
    dir: Dir,
    /// The place of the backup that shows it, and where it is by that.
    place: &'l str,
    at: String,
    goes: Goes<'l>,
}

/// Directories, and where each was seen.
type Dirs<'l> = BTreeMap<Dir, Vec<View<'l>>>;

/// Where the files of a backup go (the module doc).
pub(super) struct Landing<'v> {
    /// The places that the backup was read from, by their paths in it.  None:
    /// the dump doesn't tell whose files are there.
    places: BTreeMap<String, Option<Place<'v>>>,
    /// Those of them that it wasn't read from: a mount was there that is no source
    /// of it.  Whatever that was mounted on, the backup doesn't have there.  Each
    /// with what it shows, where the dump tells.
    unread: Shown,
    /// Those of each filesystem.
    of: HashMap<String, Vec<String>>,
    /// The places of the restore.  None: the plan doesn't tell.
    mounts: BTreeMap<String, Option<Place<'v>>>,
    /// The snapshots that a restore of their own fills (load/shared.rs), by
    /// their paths in the backup.
    apart: BTreeMap<String, Place<'v>>,
    /// By directory, the last glob of all that is below it: its place among the
    /// globs, and whether it leaves that out.
    globs: HashMap<String, (usize, bool)>,
    /// The mount points of the system's own.
    bare: HashSet<Dir>,
    /// The directories under a mount where the dump saw nothing.
    empty: HashSet<Dir>,
    /// The places that a mount hides where another shows more.
    over: Vec<Over>,
    /// The filesystems that --reformat makes another type of, where the
    /// source's subvolumes are directories: any of theirs is right for a file.
    remade: BTreeSet<String>,
}

/// Where the files that are seen at some places aren't seen, or may not be
/// (`covered::mounted_over`).
struct Over {
    at: String,
    seen_at: Vec<String>,
    /// `over_notes` says so.
    is_said: bool,
    /// What isn't seen is stale by nature (`covered::is_stale`).
    is_stale: bool,
}

impl Over {
    /// Whether P is one of the places where they are, or below one.
    fn is_seen_at(&self, p: &str) -> bool {
        self.seen_at.iter().any(|at| under_dir(p, at))
    }
}

impl<'v> Landing<'v> {
    /// The place that the backup has P from; None: the dump doesn't tell whose
    /// files those are.
    fn place(&self, p: &str) -> Option<(&str, &Place<'v>)> {
        match nearest(&self.places, p)? {
            (at, Some(place)) if !place.in_doubt => Some((at, place)),
            _ => None,
        }
    }

    /// Whether an older dump leaves open what was seen at P.
    pub(super) fn is_in_doubt(&self, p: &str) -> bool {
        matches!(nearest(&self.places, p), Some((_, Some(place))) if place.in_doubt)
    }

    /// The places that show something of the filesystem FS, in doubt or not.
    fn places_of(&self, fs: &str) -> impl Iterator<Item = (&String, &Place<'v>)> {
        let its = self.of.get(fs).into_iter().flatten();
        its.filter_map(|at| Some((at, self.places.get(at)?.as_ref()?)))
    }

    /// What was mounted at P, one of `View`'s places.
    fn mount_at(&self, p: &str) -> &Value {
        match self.places.get(p) {
            Some(Some(place)) => &place.mount,
            _ => &Value::Null,
        }
    }

    /// What the restore mounts at P, one of `Goes`' places.
    pub(super) fn made_at(&self, p: &str) -> &Value {
        match (self.apart.get(p), self.mounts.get(p)) {
            (Some(place), _) | (None, Some(Some(place))) => &place.mount,
            _ => &Value::Null,
        }
    }

    /// Where the restore puts what the backup has in P.
    pub(super) fn goes(&self, p: &str) -> Goes<'_> {
        // autorewritten
        if let Some((at, own)) = nearest(&self.apart, p) {
            return Goes::On(at, Some(own.dir.at(from(p, at))));
        }
        // The last glob decides, not the deepest.
        let last = upwards(p).filter_map(|dir| self.globs.get(dir)).max();
        match last {
            Some((_, true)) => Goes::Out,
            _ => self.onto(p),
        }
    }

    /// Where what it restores to P goes.
    fn onto(&self, p: &str) -> Goes<'_> {
        match nearest(&self.mounts, p) {
            Some((at, on)) => Goes::On(at, on.as_ref().map(|on| on.dir.at(from(p, at)))),
            None => Goes::Nowhere,
        }
    }

    /// Whether files of DIR that go to GOES are where they were.
    fn is_back(&self, dir: &Dir, goes: &Goes<'_>) -> bool {
        match goes {
            Goes::On(_, Some(to)) => to == dir || to.fs == dir.fs && self.remade.contains(&dir.fs),
            _ => false,
        }
    }

    /// What the backup has in P, and where it goes; None: the dump doesn't tell
    /// whose that is.
    fn view(&self, p: &str) -> Option<View<'_>> {
        let (place, shown) = self.place(p)?;
        Some(View {
            dir: shown.dir.at(from(p, place)),
            place,
            at: p.to_string(),
            goes: self.goes(p),
        })
    }

    /// Whether TOLD says of X's files where they go, naming the filesystem that
    /// they are of (WHOSE), or the one that gets them.
    fn tells(&self, told: &Told, whose: Whose, x: &View<'_>) -> bool {
        // autorewritten
        let at = &told.at[..];
        if !under_dir(&x.at, at) {
            return false;
        }
        let is_on_that =
            |to: &Dir| matches!(self.mounts.get(at), Some(Some(on)) if on.dir.fs == to.fs);
        let to = match (told.there, &x.goes) {
            (There::Out, Goes::Out) => None,
            // (Or onto a subvolume of that, mounted below.)
            (There::On, Goes::On(place, to))
                if *place == at || to.as_ref().is_some_and(is_on_that) =>
            {
                to.as_ref()
            }
            (There::Below, Goes::On(place, to)) if *place != at && under_dir(at, place) => {
                to.as_ref()
            }
            _ => return false,
        };
        match whose {
            Whose::Own => told.of.as_ref() == Some(&x.dir.fs),
            // (That of the directory there needs no name.  But it says nothing
            // of what another mount below had.)
            Whose::Others if told.there == There::Below => x.place == at || !under_dir(x.place, at),
            Whose::Others => to.is_some_and(|to| told.onto.as_ref() == Some(&to.fs)),
        }
    }

    /// Whether TO, where the files of X go, is the directory that X was mounted
    /// on, or is on the root: a share's files, say, go there in any restore.
    fn is_beneath(&self, x: &View<'_>, to: &Dir) -> bool {
        upwards(x.place).skip(1).any(|above| {
            let Some(Some(on)) = self.places.get(above) else {
                return false;
            };
            on.dir.at(from(&x.at, above)) == *to || above == "/" && on.dir.fs == to.fs
        })
    }

    /// Whether the restore has DIR at P.
    pub(super) fn shows(&self, p: &str, dir: &Dir) -> bool {
        matches!(self.goes(p), Goes::On(_, Some(to)) if to == *dir)
    }

    /// Whether what the backup has in P goes back where it was.
    pub(super) fn is_home(&self, p: &str) -> bool {
        self.view(p).is_some_and(|x| self.is_back(&x.dir, &x.goes))
    }

    /// The paths where the backup would have DIR if it were seen there, each with
    /// the place that it is by.
    fn paths_of(&self, dir: &Dir) -> impl Iterator<Item = (&String, String)> {
        let its = self.places_of(&dir.fs);
        let its = its.filter(|(_, place)| under_dir(&dir.path, &place.dir.path));
        its.map(|(at, place)| (at, join(at, from(&dir.path, &place.dir.path))))
    }

    /// The places where DIR was seen.
    fn views(&self, dir: &Dir) -> Vec<View<'_>> {
        self.paths_of(dir)
            .filter_map(|(place, at)| self.view(&at).filter(|x| x.place == place))
            .collect()
    }

    /// Whether the dump doesn't tell of one of them if DIR was seen there.
    fn is_unsure(&self, dir: &Dir) -> bool {
        let is_unread = |p: &str| {
            let place = nearest(&self.places, p);
            place.is_some_and(|(at, _)| self.unread.contains_key(at))
        };
        self.paths_of(dir)
            .any(|(_, at)| self.place(&at).is_none() && !is_unread(&at))
    }

    /// Where the backup has the files of DIR that the restore puts back into it.
    pub(super) fn home(&self, dir: &Dir) -> Option<String> {
        let mut views = self.views(dir).into_iter();
        views.find(|x| self.is_back(dir, &x.goes)).map(|x| x.at)
    }

    /// Whether the backup has files of DIR, or of a directory below it.
    pub(super) fn has_part_of(&self, dir: &Dir) -> bool {
        self.places_of(&dir.fs)
            .any(|(_, place)| under_dir(&place.dir.path, &dir.path))
            || !self.views(dir).is_empty()
    }

    /// Whether X's directory was there: a mount showed it.  (One below may not
    /// be, or have no files.)
    fn has_any(&self, x: &View<'_>) -> bool {
        self.places_of(&x.dir.fs)
            .any(|(_, place)| place.dir == x.dir)
    }

    /// Whether DIR is one of `bare` or `empty`, or below one.
    fn is_bare(&self, dir: &Dir) -> bool {
        dir.is_in(&self.bare) || dir.is_in(&self.empty)
    }
}

/// A place below a second mount that may have files which the restore takes from
/// nowhere else.
pub(super) struct Only {
    pub at: String,
    /// They are stale by nature (`covered::is_stale`).
    pub is_stale: bool,
    /// `over_notes` tells of them.
    pub is_said: bool,
}

impl Landing<'_> {
    /// What the backup has at AT, one of SECONDS, and may have at none of its other
    /// places that the restore reads.  All of SECONDS may be left out, each but for
    /// what was mounted below it.
    ///
    /// Where a mount is no source, a backup has the directory that it is on, or what
    /// it shows: this holds of both.
    pub(super) fn only_at(&self, at: &str, seconds: &BTreeSet<String>) -> Vec<Only> {
        // autorewritten
        let mut read = Shown::new();
        for (p, place) in &self.places {
            if !self.unread.contains_key(p) {
                read.insert(p.clone(), place.as_ref().map(|x| x.dir.clone()));
            }
        }
        let mut all = read.clone();
        all.extend(self.unread.clone());
        let source = |p: &str| nearest(&read, p).map(|(at, _)| at);
        let is_read = |p: &&String| {
            let is_left = source(p).is_some_and(|s| seconds.contains(s));
            !is_left && self.goes(p) != Goes::Out
        };
        let mut out: BTreeMap<String, Only> = BTreeMap::new();
        for shown in [&read, &all] {
            for dir in self.dirs_in(shown) {
                let views = views_in(shown, &dir);
                let others: Vec<&String> = views.iter().filter(is_read).collect();
                for p in views.iter().filter(|p| source(p) == Some(at)) {
                    let Some(only) = self.only_in(shown, p, &dir, &others) else {
                        continue;
                    };
                    // (Both looks may find it: then it is what both say of it.)
                    out.entry(p.clone())
                        .and_modify(|one| {
                            one.is_stale &= only.is_stale;
                            one.is_said &= only.is_said;
                        })
                        .or_insert(only);
                }
            }
        }
        out.into_values().collect()
    }

    /// What P may have of DIR, which SHOWN has there, that none of OTHERS has, the
    /// paths of DIR that the restore reads; None: nothing.
    fn only_in(&self, shown: &Shown, p: &str, dir: &Dir, others: &[&String]) -> Option<Only> {
        // autorewritten
        // Whether nothing is missed, by those of `over` that COUNT.
        let is_known = |count: fn(&Over) -> bool| {
            let its = self.over.iter().filter(|o| count(o) && o.is_seen_at(p));
            let its: Vec<&Over> = its.collect();
            let is_hidden = |other: &str| its.iter().any(|o| under_dir(other, &o.at));
            (its.is_empty() && dir.is_in(&self.empty)) || others.iter().any(|x| !is_hidden(x))
        };
        if is_known(|_| true) {
            return None;
        }
        // (Also where the first has another mount in /run, say, on a directory that
        // is no disk's.)
        let place = |p: &str| nearest(shown, p).map(|(at, _)| at);
        let is_in = |view: &String| under_dir(p, view) && place(p) == place(view);
        let mut stale = self.over.iter().filter(|o| o.is_stale);
        Some(Only {
            at: p.to_string(),
            is_stale: stale.any(|o| o.seen_at.iter().any(is_in)) || is_known(|o| !o.is_stale),
            is_said: is_known(|o| !o.is_said),
        })
    }

    /// The directories that SHOWN has at a path where something is mounted, or
    /// anything else is: as the places at and above it show them, hidden or not.
    fn dirs_in(&self, shown: &Shown) -> BTreeSet<Dir> {
        // autorewritten
        let mut points = self.paths();
        for o in &self.over {
            points.insert(&o.at);
            points.extend(&o.seen_at);
        }
        let mut dirs = BTreeSet::new();
        for p in points {
            for d in upwards(p) {
                if let Some(Some(dir)) = shown.get(d) {
                    dirs.insert(dir.at(from(p, d)));
                }
            }
        }
        dirs
    }

    /// All the paths where the dump or the plan has something else than above it.
    fn paths(&self) -> BTreeSet<&String> {
        let mut paths = BTreeSet::new();
        paths.extend(self.places.keys());
        paths.extend(self.mounts.keys());
        paths.extend(self.apart.keys());
        paths.extend(self.globs.keys());
        paths
    }

    /// The filesystems that get files which aren't theirs, or weren't there: they
    /// don't come back empty.
    fn filled(&self) -> HashSet<String> {
        // autorewritten
        let mut filled = HashSet::new();
        for p in self.paths() {
            let Some((at, Some(place))) = nearest(&self.places, p) else {
                continue;
            };
            let dir = place.dir.at(from(p, at));
            let goes = self.goes(p);
            if self.is_back(&dir, &goes) || self.is_bare(&dir) {
                continue;
            }
            if let Goes::On(_, Some(to)) = goes {
                filled.insert(to.fs);
            }
        }
        filled
    }

    /// The directories to look at, with where each was seen: those of `paths`.
    /// Below one that isn't there what holds of that holds as well.
    fn dirs(&self) -> Dirs<'_> {
        // autorewritten
        let mut dirs = BTreeSet::new();
        for p in self.paths() {
            // (By every place above it: a directory that is hidden there may be
            // seen at another.)
            for d in upwards(p) {
                if let Some(Some(place)) = self.places.get(d) {
                    dirs.insert(place.dir.at(from(p, d)));
                }
            }
        }
        dirs.retain(|d| !self.is_bare(d) && !self.is_unsure(d));
        let views = |dir: Dir| {
            let views = self.views(&dir);
            (dir, views)
        };
        dirs.into_iter().map(views).collect()
    }
}

/// Where every system has a memory filesystem, which no dump lists: what a disk has
/// there is stale, and nothing is said of it.
const RUN: &str = "/run";

/// The mounts of the dump as it is, and not of load's copy.
struct Seen<'a, 'm> {
    dump: &'a Value,
    /// `storage.mounts`.
    entries: &'a [Value],
    /// Those that others hid, by the dump.
    known: Hidden,
    /// Those that load/elsewhere.rs knows of: more, of an older dump.
    moved: &'m [Moved],
    /// The mount points that have one of either.
    hidden: HashSet<&'a str>,
    /// The dump doesn't tell of all that something may have hidden.
    is_older: bool,
}

impl<'a, 'm> Seen<'a, 'm> {
    fn new(dump: &'a Value, moved: &'m [Moved]) -> Self {
        // autorewritten
        let entries = dump.arr_at(&["storage", "mounts"]);
        let known = Hidden::of(dump);
        let hidden = known.found.iter().map(|(i, _)| *i);
        let hidden = hidden.chain(moved.iter().map(|m| m.mount));
        Self {
            dump,
            entries,
            hidden: hidden.map(|i| mount_point(&entries[i])).collect(),
            known,
            moved,
            is_older: covered::is_older(dump),
        }
    }

    /// The place of E, one of `entries`, among them.
    fn index_of(&self, e: &Value) -> Option<usize> {
        self.entries.iter().position(|x| std::ptr::eq(x, e))
    }

    /// The mount that was seen at AT, where the dump tells.
    fn at(&self, at: &str) -> Option<&'a Value> {
        let e = self.known.seen_at(self.entries, at)?;
        let i = self.index_of(e);
        let is_moved = self.moved.iter().any(|m| Some(m.mount) == i);
        (!is_moved).then_some(e)
    }

    /// Whether E, one of `entries`, may have been hidden without the dump telling.
    fn is_unsure(&self, e: &Value) -> bool {
        let is_open = self.is_older && e.get_str("target") != Some("/");
        let i = self.index_of(e).filter(|_| is_open);
        i.is_some_and(|i| in_doubt(self.dump, i))
    }

    /// What hid the others, where that is known.
    fn covers(&self) -> impl Iterator<Item = &Cover> {
        let known = self.known.found.iter().map(|(_, by)| by);
        known.chain(self.moved.iter().filter_map(|m| m.by.as_ref()))
    }
}

/// Something at a mount point that is no source of the backup.
struct NoSource<'s> {
    at: &'s str,
    /// The dump leaves no doubt that it was what was seen there.
    is_sure: bool,
    /// What it shows, where the dump tells.
    dir: Option<Dir>,
}

impl<'a> Builder<'a> {
    /// What tells the filesystem of E, an entry of `storage.mounts` or of
    /// `storage.backup_sources`, from others: its device, of a btrfs the first,
    /// or else its type and source.
    pub(crate) fn fs_of(&self, e: &Value) -> String {
        let of = |k: &str| e.get_str(k).unwrap_or_default();
        match e.get_str("device") {
            Some(device) if of("fstype") != "zfs" => self.fs_on(device),
            _ => format!("{} {}", of("fstype"), of("source")),
        }
    }

    /// The same of the filesystem on DEVICE.
    pub(crate) fn fs_on(&self, device: &str) -> String {
        for btrfs in self.layout.arr(&["storage", "btrfs"]) {
            let its = btrfs.arr_at(&["devices"]).iter().filter_map(Value::as_str);
            if its.clone().any(|d| d == device) {
                return its.min().unwrap_or(device).to_string();
            }
        }
        device.to_string()
    }

    /// The top of the filesystem on DEVICE, or of its subvolume SUBVOL.
    pub(super) fn dir_on(&self, device: &str, subvol: Option<&str>) -> Dir {
        Dir {
            fs: self.fs_on(device),
            path: join("/", subvol.unwrap_or_default()),
        }
    }

    /// The directory that E, an entry of `storage.mounts`, shows.
    pub(super) fn dir_of(&self, e: &Value) -> Dir {
        Dir {
            fs: self.fs_of(e),
            path: trim(e.get_str("root").unwrap_or("/")).to_string(),
        }
    }

    /// `Landing::over`, by PLACES, with those that have none in `seen_at`.
    fn over(&self, places: &Places<'_>) -> Vec<Over> {
        // autorewritten
        let lists = [
            (covered::MOUNTED_OVER, true),
            (covered::ONLY_SEEN_AT, false),
        ];
        let mut out = Vec::new();
        for (list, is_said) in lists {
            let all = self.dumped.arr(&["storage", list]);
            for (at, _, views) in all.iter().map(covered::over) {
                // The place that what is under it is of.
                let on = upwards(at).nth(1).and_then(|above| nearest(places, above));
                let on = on.map_or("/", |(on, _)| on);
                out.push(Over {
                    at: trim(at).to_string(),
                    seen_at: views.into_iter().map(str::to_string).collect(),
                    is_said,
                    is_stale: covered::is_stale(at, on),
                });
            }
        }
        out
    }

    /// `Landing::places` and `unread`, by the dump as it is, and not by load's
    /// copy.
    fn places(&self) -> (Places<'a>, Shown) {
        // autorewritten
        let seen = Seen::new(&self.dumped.v, &self.moved);
        let (mut places, paths) = self.sources(&seen);
        let mut unread = Shown::new();
        for x in self.no_sources(&seen, &paths) {
            let Some((above, path)) = nearest(&paths, trim(x.at)) else {
                continue;
            };
            let p = join(path, from(trim(x.at), above));
            if places.contains_key(&p) {
                continue;
            }
            places.insert(p.clone(), None);
            if x.is_sure {
                unread.insert(p, x.dir);
            }
        }
        (places, unread)
    }

    /// The places of the backup's sources, and by mount point, where the backup has
    /// what was seen there.
    fn sources(&self, seen: &Seen<'a, '_>) -> (Places<'a>, BTreeMap<String, &'a str>) {
        // autorewritten
        let mut places = Places::new();
        let mut paths = BTreeMap::new();
        for s in self.dumped.arr(&["storage", "backup_sources"]) {
            // (A hidden one's claim is none of the dump's, `covered::put_back`.)
            let is_put_back = s.get(covered::INSTEAD) == Some(&Value::Null);
            if is_put_back || s.get_str("fstype") == Some("raw") {
                continue;
            }
            let path = trim(s.get_str("path").unwrap_or_default());
            let place = |mount: Cow<'a, Value>, in_doubt: bool| Place {
                dir: self.dir_of(&mount),
                by_hand: self.is_by_hand(path, &mount),
                in_doubt,
                mount,
            };
            let place = match s.get_str("from") {
                None => Some(place(Cow::Owned(mount_of(s)), false)),
                Some(at) => {
                    paths.insert(trim(at).to_string(), path);
                    let mount = seen.at(at);
                    if mount.is_none() && seen.hidden.contains(at) {
                        // (What hid that is a place itself.)
                        continue;
                    }
                    mount.map(|e| place(Cow::Borrowed(e), seen.is_unsure(e)))
                }
            };
            places.insert(path.to_string(), place);
        }
        (places, paths)
    }

    /// What else was mounted, or may have been, than the sources, whose mount points
    /// are in PATHS (`sources`): where two are at one place, the first counts.
    fn no_sources<'s>(
        &self,
        seen: &'s Seen<'a, '_>,
        paths: &BTreeMap<String, &str>,
    ) -> Vec<NoSource<'s>> {
        // autorewritten
        let entries = seen.entries;
        let mut out = Vec::new();
        // What hid another, and the dump doesn't list.
        let source = |e: &'a Value| e.get_str("source").unwrap_or_default();
        let listed = entries.iter().map(|e| (mount_point(e), source(e)));
        let listed: HashSet<(&str, &str)> = listed.collect();
        for by in seen.covers() {
            if !listed.contains(&(&by.target, &by.source)) {
                out.push(NoSource {
                    at: &by.target,
                    is_sure: true,
                    dir: None,
                });
            }
        }
        // What it lists.
        for (i, e) in entries.iter().enumerate() {
            let at = mount_point(e);
            if paths.contains_key(trim(at)) {
                continue;
            }
            // (A share is a source, but where it was hidden: then the place shows what
            // is above it.)
            let is_disk = e.get_str("source").is_some_and(|s| s.starts_with("/dev/"));
            let is_share = e.get_str("device").is_none() && e.get("alias_of").is_none() && !is_disk;
            // (Of what is on none of its disks, a share's directory say, no dump
            // records what hid it.  The order tells that.)
            let is_under = || !covered::on_the_disks(seen.dump, e) && over(entries, i).is_some();
            if is_share || is_under() {
                continue;
            }
            if let Some(shown) = seen.at(at) {
                out.push(NoSource {
                    at,
                    is_sure: !seen.is_unsure(e),
                    dir: Some(self.dir_of(shown)),
                });
            }
        }
        // Where a mount was hidden, and an older dump doesn't tell by what.
        for m in seen.moved.iter().filter(|m| m.by.is_none()) {
            out.push(NoSource {
                at: mount_point(&entries[m.mount]),
                is_sure: false,
                dir: None,
            });
        }
        out
    }

    /// Whether the system doesn't itself mount E, an entry of `storage.mounts`,
    /// at P, where the backup has what that showed.
    fn is_by_hand(&self, p: &str, e: &Value) -> bool {
        // autorewritten
        let v = &self.dumped.v;
        if p == "/" || !follows_mounts(v) || covered::is_esp(v, e) {
            return false;
        }
        let of = |k: &str| e.get_str(k);
        let is_its = |l: &Value| match of("device") {
            Some(_) => covered::names(v, l, e) && covered::directory(e).is_empty(),
            // (A share has no device.)
            None => l.get_str("spec") == of("source") || l.get_str("type") == of("fstype"),
        };
        let mut lines = v.arr_at(&["storage", "fstab"]).iter();
        let is_listed = lines.any(|l| l.get_str("file").map(trim) == Some(p) && is_its(l));
        !is_listed && covered::by_hand(v, of("fstype"), of("source"))
    }

    /// `Landing::bare`, by PLACES, by the restore's MOUNTS and by what fstab has there.
    fn bare(&self, places: &Places<'_>, mounts: &Places<'_>) -> HashSet<Dir> {
        // autorewritten
        let v = &self.dumped.v;
        // By mount point, fstab's last line for it.
        let mut lines = BTreeMap::new();
        for l in v.arr_at(&["storage", "fstab"]) {
            let file = l.get_str("file").filter(|f| f.starts_with('/'));
            if let Some(file) = file.filter(|_| l.get_str("type") != Some("swap")) {
                lines.insert(trim(file), l);
            }
        }
        // Where the system itself mounts something.
        let mut points: BTreeSet<&str> = lines.keys().copied().collect();
        for (at, place) in places {
            let is_its = place.as_ref().is_some_and(|x| !x.by_hand);
            if is_its || under_dir(at, RUN) {
                points.insert(at);
            }
        }
        // (Not where the restore doesn't mount that again, /run aside: `under_notes`.)
        let is_left = |p: &str| places.contains_key(p) && !mounts.contains_key(p);
        points.retain(|p| under_dir(p, RUN) || !is_left(p));
        for set in v.arr_at(&["storage", "zfs", "tools", "datasets"]) {
            let at = set.get_str("mountpoint").filter(|p| p.starts_with('/'));
            if let Some(at) = at.filter(|_| set.get_str("canmount") != Some("off")) {
                points.insert(trim(at));
            }
        }
        // The directories that those are on: as the dump saw them, and as fstab has
        // them.
        let mut out = HashSet::new();
        for p in points {
            let seen = |d: &str| {
                let place = places.get(d)?.as_ref().filter(|x| !x.by_hand)?;
                Some(place.dir.at(from(p, d)))
            };
            let listed = |d: &str| Some(self.dir_by(lines.get(d)?)?.at(from(p, d)));
            out.extend(upwards(p).skip(1).find_map(seen));
            out.extend(upwards(p).skip(1).find_map(listed));
        }
        // (One that was mounted elsewhere is more than that.)
        for place in places.values().flatten() {
            out.remove(&place.dir);
        }
        out
    }

    /// The directory that L, a line of the dump's fstab, mounts.
    fn dir_by(&self, l: &Value) -> Option<Dir> {
        let device = l.get_str("resolves_to")?;
        let opts = crate::mounts::unescape(l.get_str("options").unwrap_or_default());
        let subvol = covered::subvol_by(&self.dumped.v, device, &opts);
        Some(self.dir_on(device, Some(&subvol)))
    }
}

/// Where E, an entry of `storage.mounts`, was mounted.
fn mount_point(e: &Value) -> &str {
    e.get_str("target").unwrap_or_default()
}

/// `Landing::empty`, by OVER, PLACES and UNREAD.
fn empty(over: &[Over], places: &Places<'_>, unread: &Shown) -> HashSet<Dir> {
    // autorewritten
    let under = |o: &Over| {
        let (at, place) = nearest(places, upwards(&o.at).nth(1)?)?;
        let dir = match place {
            Some(place) => &place.dir,
            None => unread.get(at)?.as_ref()?,
        };
        Some(dir.at(from(&o.at, at)))
    };
    let of_empty = over.iter().filter(|o| o.seen_at.is_empty());
    of_empty.filter_map(under).collect()
}

/// S, a backup source that the running system had mounted nowhere, as an entry
/// of `storage.mounts`.
fn mount_of(s: &Value) -> Value {
    // autorewritten
    let subvol = s.get_str("subvol");
    let root = subvol.map(covered::bare).unwrap_or_default();
    Obj::new()
        .set("device", s.get_str("device"))
        .set("fstype", s.get_str("fstype"))
        .set("source", s.get_str("source"))
        .set("root", format!("/{root}"))
        .set_some("super_options", subvol.map(|sv| format!("subvol={sv}")))
        .build()
}

impl<'a> Builder<'a> {
    /// What the restore leaves out of the tree, by what is known when MS, the
    /// mount stage's mounts, are: `restore`'s globs up to its scratch ones, in
    /// their order.
    pub(super) fn tree_globs(&self, ms: &[(String, Cmd)]) -> Vec<String> {
        // autorewritten
        let at: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let plans = || self.btrfs.values();
        let mut globs: Vec<String> = plans().flat_map(Plan::globs).collect();
        let through = plans().flat_map(|p| p.alias_mount_point_globs(&at));
        globs.extend(let_through_in_order(&globs, through.collect()));
        globs.extend(self.left_out_pool_globs());
        globs.extend(self.left_empty_globs());
        let reformat = self.layout.arr(&["load_reformat", "restore_globs"]).iter();
        globs.extend(reformat.filter_map(Value::as_str).map(str::to_string));
        globs.extend_from_slice(&self.unlisted_globs);
        globs.extend_from_slice(&self.moved_globs);
        globs
    }

    /// Where the files of the backup go with MS, the mount stage's mounts, and
    /// GLOBS, the restore's.
    pub(super) fn landing(&self, ms: &[(String, Cmd)], globs: &[String]) -> Landing<'a> {
        // autorewritten
        let (places, unread) = self.places();
        let mut of: HashMap<String, Vec<String>> = HashMap::new();
        for (at, place) in &places {
            if let Some(place) = place {
                let its = of.entry(place.dir.fs.clone()).or_default();
                its.push(at.clone());
            }
        }
        let over = self.over(&places);
        let mounts = self.made_places(ms);
        Landing {
            bare: self.bare(&places, &mounts),
            empty: empty(&over, &places, &unread),
            over,
            places,
            unread,
            of,
            mounts,
            apart: self.apart_places(),
            globs: by_directory(globs),
            remade: self.remade(),
        }
    }

    /// `Landing::apart`.
    fn apart_places(&self) -> BTreeMap<String, Place<'a>> {
        // autorewritten
        let mut apart = BTreeMap::new();
        for f in self.layout.arr(&["storage", "btrfs"]) {
            let Some(plan) = f.get_str("uuid").and_then(|u| self.btrfs.get(u)) else {
                continue;
            };
            let device = f.arr_at(&["devices"]).iter().find_map(Value::as_str);
            // (What no mount showed isn't in the tree.)
            let shared = plan.shared.iter().filter(|s| !s.in_row);
            let shared = shared.map(|s| (&s.backup, &s.path));
            let filled = plan.filled.iter().map(|f| (&f.at, &f.path));
            for (at, subvol) in shared.chain(filled) {
                let own = self.place_on(device.unwrap_or_default(), subvol);
                apart.insert(trim(at).to_string(), own);
            }
        }
        apart
    }

    /// `Landing::remade`.
    fn remade(&self) -> BTreeSet<String> {
        let is_remade = |d: &&Value| d.at(&["content", "reformatted_from"]).is_some();
        let remade = all_devices(&self.layout.v).filter(is_remade);
        let names = remade.filter_map(|d| d.get_str("name"));
        names.map(|d| self.fs_on(d)).collect()
    }

    /// `Landing::mounts`, of MS.
    fn made_places(&self, ms: &[(String, Cmd)]) -> Places<'a> {
        // autorewritten
        let v = &self.layout.v;
        // By their names here, the source's devices and datasets.
        let mut devices = HashMap::new();
        for d in all_devices(v).filter_map(|d| d.get_str("name")) {
            if let Some(here) = self.names.dev(d) {
                devices.entry(here).or_insert(d);
            }
        }
        let mut sets = HashMap::new();
        for d in v.arr_at(&["storage", "zfs", "tools", "datasets"]) {
            if let Some(name) = d.get_str("name") {
                sets.insert(self.zname(name), name);
            }
        }
        let place = |c: &Cmd| {
            let (what, opts, _) = mounted(c)?;
            if let Some(name) = sets.get(what) {
                let set = Obj::new().set("fstype", "zfs").set("source", *name);
                return Some(self.restored(set.build()));
            }
            let device = *devices.get(what)?;
            Some(self.place_on(device, &covered::subvol_by(v, device, opts)))
        };
        // (The last at a place is on top there.)
        let all = ms.iter().map(|(p, c)| (trim(p).to_string(), place(c)));
        all.collect()
    }

    /// A place of the restore where the filesystem on DEVICE is, of a btrfs its
    /// subvolume SUBVOL.
    fn place_on(&self, device: &str, subvol: &str) -> Place<'a> {
        // autorewritten
        let ty = self.layout.content(device).and_then(|c| c.get_str("type"));
        let root = join("/", subvol);
        let options = format!("subvol={}", covered::as_kernel(&root));
        let mount = Obj::new()
            .set("device", device)
            .set("fstype", ty)
            .set("super_options", options)
            .set("root", root);
        self.restored(mount.build())
    }

    /// Such a place, where MOUNT is.
    fn restored(&self, mount: Value) -> Place<'a> {
        Place {
            dir: self.dir_of(&mount),
            mount: Cow::Owned(mount),
            by_hand: false,
            in_doubt: false,
        }
    }
}

/// How a note says that a filesystem gets nothing back, and that it gets others'
/// files.
const EMPTY: &str = "is made anew, EMPTY";
const WITHOUT: &str = "is made anew without the files it had";

/// A place of a directory whose files aren't back, and what below it is all the
/// same.
struct Astray<'d, 'l> {
    view: &'d View<'l>,
    but: Vec<String>,
}

/// The directories below X, by their paths there, that are back all the same, as
/// they are at another place of the backup too: of DIRS, LANDING's.
fn back_below(landing: &Landing<'_>, dirs: &Dirs<'_>, x: &View<'_>) -> Vec<String> {
    // autorewritten
    let mut out: Vec<String> = Vec::new();
    // (The first is X's own.  Not all after it are below it: `/a-b` is between `/a`
    // and `/a/b`.)
    let after = dirs.range(x.dir.clone()..).skip(1);
    let same_fs = after.take_while(|(dir, _)| dir.fs == x.dir.fs);
    for (dir, views) in same_fs.filter(|(dir, _)| dir.is_below(&x.dir)) {
        let Some(here) = views.iter().find(|y| y.place == x.place) else {
            continue;
        };
        let is_said = out.iter().any(|b| under_dir(&here.at, b));
        if !is_said && views.iter().any(|y| landing.is_back(dir, &y.goes)) {
            out.push(here.at.clone());
        }
    }
    out
}

/// Whether the files of a directory, seen at VIEWS, are back at none of them.
/// (Where the plan doesn't tell, they may be.)
fn is_astray(landing: &Landing<'_>, views: &[View<'_>]) -> bool {
    let is_lost = |x: &View<'_>| {
        matches!(x.goes, Goes::Out | Goes::On(_, Some(_))) && !landing.is_back(&x.dir, &x.goes)
    };
    !views.is_empty() && views.iter().all(is_lost)
}

/// What ALL has for the filesystem of E, of a btrfs for its subvolume: a new list at
/// the end where it has none.
fn list_of<'l, 'e, T>(all: &'l mut Vec<(&'e Value, Vec<T>)>, e: &'e Value) -> &'l mut Vec<T> {
    let is_its = |(x, _): &(&Value, _)| covered::identity(x) == covered::identity(e);
    let i = all.iter().position(is_its).unwrap_or(all.len());
    if i == all.len() {
        all.push((e, Vec::new()));
    }
    &mut all[i].1
}

impl Builder<'_> {
    /// Whether A and B are mounts of the same filesystem, of a btrfs of the same
    /// subvolume.
    fn is_same(&self, a: &Value, b: &Value) -> bool {
        self.fs_of(a) == self.fs_of(b) && covered::subvol(a) == covered::subvol(b)
    }

    /// Warnings of the files that were under a memory filesystem or an overlay
    /// (`covered::mounted_over`), but for those that come back by MS, the mount
    /// stage's mounts, from where another mount showed them.
    pub(super) fn over_notes(&mut self, ms: &[(String, Cmd)]) {
        // autorewritten
        let all = self.layout.arr(&["storage", covered::MOUNTED_OVER]);
        if all.is_empty() {
            return;
        }
        let landing = self.landing(ms, &self.tree_globs(ms));
        let mut all: Vec<_> = all.iter().map(covered::over).collect();
        all.retain(|(_, _, views)| !views.iter().any(|v| landing.is_home(v)));
        // DECISION(files-under-tmpfs): files that were under a tmpfs or an overlay are only warned
        // of, with where the backup may have them. Alternative: put them back in their place.
        // User, 2026-12-25.
        self.notes.extend(all.iter().map(|(at, ty, views)| format!(
            "WARNING: the disk's own files in {at} were under {ty} when the source was dumped. What is restored at {at} is what the backup has at {at}: not those files, unless the backup was made without that mount. If the backup has {}, the disk's own files are in it: if they are missing from {at} after the restore, restore them from there by hand",
            views.join(" or ")
        )));
    }

    /// The last look at the plan (the module doc).
    pub(super) fn landing_notes(&mut self) {
        // autorewritten
        let has_sources = self.layout.v.at(&["storage", "backup_sources"]).is_some();
        if self.fam.is_some() || !has_sources || !self.problems.is_empty() {
            return;
        }
        let landing = self.landing(&self.last.mounts, &self.last.globs);
        let dirs = landing.dirs();
        let mut astray = self.astray(&landing, &dirs);
        self.twice_notes(&landing, &astray);
        let mixed = self.mixed_notes(&landing, &dirs, &astray);
        let mut notes = self.under_notes(&landing, &dirs, &mut astray);
        notes.extend(self.astray_notes(&landing, &dirs, &astray));
        notes.extend(mixed);
        // (What `unbacked_note` says was said before the mount stage was known.)
        self.are_not_empty(&landing.filled());
        for n in notes {
            self.coded_note(n);
        }
    }

    /// Corrects the notes that say EMPTY of the filesystems FILLED.
    fn are_not_empty(&mut self, filled: &HashSet<String>) {
        // autorewritten
        for i in 0..self.note_codes.len() {
            let n = &self.note_codes[i];
            let device = n.str_field("device").map(|d| self.fs_on(d));
            let is_filled = device.is_some_and(|d| filled.contains(&d));
            if n.code != NoteCode::NotRestored || !is_filled {
                continue;
            }
            let text = n.text.replacen(EMPTY, WITHOUT, 1);
            let old = std::mem::replace(&mut self.note_codes[i].text, text.clone());
            for t in self.notes.iter_mut().filter(|t| **t == old) {
                t.clone_from(&text);
            }
        }
    }

    /// Whether a note that names the filesystem that they are of (WHOSE), or the
    /// one that gets them, says where the files of X go.
    fn is_told(&self, landing: &Landing<'_>, whose: Whose, x: &View<'_>) -> bool {
        let mut told = self.last.told.iter();
        told.any(|t| landing.tells(t, whose, x))
    }

    /// Whether one that names the filesystem that they are of says it of what the
    /// backup has at the second mount T.
    pub(super) fn is_told_at(&self, landing: &Landing<'_>, t: &Twice) -> bool {
        let x = landing.view(&t.at);
        x.is_some_and(|x| self.is_told(landing, Whose::Own, &x))
    }

    /// What a note calls the filesystem of E, an entry of `storage.mounts`, where
    /// it isn't the subject.
    pub(super) fn name_of(&self, e: &Value) -> String {
        let (name, what) = self.subject(e);
        if e.get_str("fstype") == Some("zfs") {
            return format!("{what} {name}");
        }
        match covered::subvol(e) {
            Some(sv) if !sv.is_empty() => format!("subvolume {sv} of {name}"),
            _ => name,
        }
    }

    /// Where what the backup has at AT goes, as a note has it.
    pub(super) fn goes_where(&self, landing: &Landing<'_>, at: &str) -> String {
        let back = if landing.is_home(at) { "back " } else { "" };
        match landing.goes(at) {
            Goes::Out => "is left out of the restore".to_string(),
            Goes::On(q, Some(_)) if q != "/" => {
                format!("goes {back}onto {}", self.name_of(landing.made_at(q)))
            }
            Goes::On(..) | Goes::Nowhere => "goes into the directory there".to_string(),
        }
    }

    /// What a note adds where the order of an older dump's mounts says which of
    /// them the backup was read from.
    fn by_order(&self) -> &'static str {
        as_shown(self.hidden.guessed || self.moved.iter().any(|m| m.guessed))
    }

    /// Those of DIRS, LANDING's, that don't get their files back, and of which no
    /// note says so.
    fn astray(&self, landing: &Landing<'_>, dirs: &Dirs<'_>) -> BTreeSet<Dir> {
        // autorewritten
        let mut astray = BTreeSet::new();
        for (dir, views) in dirs {
            // (`is_astray` first: with no views none is.)
            if is_astray(landing, views)
                && self.is_made(landing.mount_at(views[0].place))
                && !views.iter().any(|x| self.is_told(landing, Whose::Own, x))
            {
                astray.insert(dir.clone());
            }
        }
        astray
    }

    /// The notes of the files that a directory has under a mount which the restore
    /// doesn't make, and that don't come back there: with the command for that.
    /// The directories of DIRS, LANDING's, that this restores are out of ASTRAY then.
    fn under_notes(
        &self,
        landing: &Landing<'_>,
        dirs: &Dirs<'_>,
        astray: &mut BTreeSet<Dir>,
    ) -> Vec<Note> {
        // autorewritten
        let mut notes = Vec::new();
        for p in landing.places.keys() {
            if landing.mounts.contains_key(p) {
                continue;
            }
            // The directory that the mount at P was on.
            let on = upwards(p).nth(1).and_then(|d| nearest(&landing.places, d));
            let Some((at, Some(on))) = on else { continue };
            let own = on.dir.at(from(p, at));
            // (By the mounts alone: the command puts them there whatever the restore
            // leaves out.)
            if !astray.contains(&own) || !landing.is_back(&own, &landing.onto(p)) {
                continue;
            }
            let views = &dirs[&own];
            let left_out = views.iter().find(|x| x.goes == Goes::Out);
            let x = left_out.unwrap_or(&views[0]);
            let put = match left_out {
                Some(_) => "",
                None => ", where the restore puts them",
            };
            let seen = format!("in {}{put}{}", x.at, self.by_order());
            let lost = if landing.goes(p) == Goes::Out {
                format!("aren't restored there. The backup has them {seen}. To put them back")
            } else {
                // (A backup may have what was seen there, or what the directory has.)
                format!(
                    "come back only if the backup has them in {p} too, as one that bko-backup made has. It has them {seen}. If they are missing after the restore"
                )
            };
            let e = landing.mount_at(x.place);
            let (command, which) = self.put_back(&x.at, p);
            let text = format!(
                "{}: WARNING: the files, if any, that the directory {p} has under what was mounted there {lost}, run this on the restored system, with nothing mounted at {p} or below it (REPOSITORY is the backup's{which}): `{command}`",
                self.subject(e).0
            );
            notes.push(self.covered_coded(e, "astray", text));
            // (What is below it at that place comes back with it.)
            astray.retain(|d| !d.is_below(&own) || dirs[d].iter().all(|y| y.place != x.place));
        }
        notes
    }

    /// The command that restores what the backup has at AT into the directory TO,
    /// and what its reader has to know of SNAPSHOT in it.
    fn put_back(&self, at: &str, to: &str) -> (String, &'static str) {
        // autorewritten
        // (`latest` may be another backup by then.)
        let snapshot = &self.opts.snapshot;
        let word = snapshot.split(':').next().unwrap_or_default();
        let (snapshot, which) = if is_id(word) {
            (snapshot.clone(), "")
        } else {
            (
                snapshot.replacen(word, "SNAPSHOT", 1),
                ", SNAPSHOT the ID of the backup you restored",
            )
        };
        let (flags, target) = if is_restic(&self.opts.archiver) {
            ("", " --target")
        } else {
            (" --numeric-id", "")
        };
        let command = format!(
            "{} -r REPOSITORY restore{flags} --target-metadata {}{target} {}",
            shell_quote(&self.opts.archiver),
            shell_quote(&snapshot_path(&snapshot, at)),
            shell_quote(to)
        );
        (command, which)
    }

    /// The notes of the filesystems that don't get all of their files back:
    /// ASTRAY, of DIRS, those of LANDING.
    fn astray_notes(
        &self,
        landing: &Landing<'_>,
        dirs: &Dirs<'_>,
        astray: &BTreeSet<Dir>,
    ) -> Vec<Note> {
        // autorewritten
        // By filesystem, of a btrfs by subvolume.
        let mut all: Vec<(&Value, Vec<Astray<'_, '_>>)> = Vec::new();
        for views in astray.iter().map(|d| &dirs[d]) {
            let its = list_of(&mut all, landing.mount_at(views[0].place));
            for x in views {
                // (Said of a directory above it.)
                let is_said = |y: &Astray<'_, '_>| {
                    under_dir(&x.at, &y.view.at)
                        && x.goes.is_as(&y.view.goes)
                        && !y.but.iter().any(|b| under_dir(&x.at, b))
                };
                if !its.iter().any(is_said) {
                    let but = back_below(landing, dirs, x);
                    its.push(Astray { view: x, but });
                }
            }
        }
        let note = |(e, places): (&Value, Vec<Astray<'_, '_>>)| {
            let places = places.iter().map(|x| self.astray_place(landing, e, x));
            let places: Vec<String> = places.collect();
            let (shown, what) = self.subject(e);
            let text = format!(
                "{shown}: WARNING: {what} is made anew, but what the backup has of it {}{}; to have that on it again, restore it there by hand afterwards",
                places.join(", and "),
                self.by_order()
            );
            self.covered_coded(e, "astray", text)
        };
        all.into_iter().map(note).collect()
    }

    /// What the note of the filesystem of E says of ASTRAY, a place of it.
    fn astray_place(&self, landing: &Landing<'_>, e: &Value, astray: &Astray<'_, '_>) -> String {
        // autorewritten
        let x = astray.view;
        let mut remarks = Vec::new();
        if !landing.has_any(x) || !astray.but.is_empty() {
            remarks.push("if anything".to_string());
        }
        match &astray.but[..] {
            [] => {}
            [one] => remarks.push(format!("except {one}, which is back")),
            [one, more @ ..] => {
                let more = more.len();
                remarks.push(format!("except {one} and {more} more, which are back"));
            }
        }
        let remarks = if remarks.is_empty() {
            String::new()
        } else {
            format!(" ({})", remarks.join("; "))
        };
        let goes = match x.goes {
            Goes::On(q, Some(_)) if self.is_same(e, landing.made_at(q)) => {
                "goes into another directory of it".to_string()
            }
            _ => self.goes_where(landing, &x.at),
        };
        format!("under {}{remarks} {goes}", x.at)
    }

    /// The notes of the filesystems that get others' files, but for those of
    /// ASTRAY, whose notes name them.
    fn mixed_notes(
        &self,
        landing: &Landing<'_>,
        dirs: &Dirs<'_>,
        astray: &BTreeSet<Dir>,
    ) -> Vec<Note> {
        // autorewritten
        // By the filesystem that gets them.
        let mut all: Vec<(&Value, Vec<&View<'_>>)> = Vec::new();
        for (dir, views) in dirs.iter().filter(|(d, _)| !astray.contains(d)) {
            for x in views.iter().filter(|x| !landing.is_back(dir, &x.goes)) {
                let Goes::On(q, Some(to)) = &x.goes else {
                    continue;
                };
                let (its, on) = (landing.mount_at(x.place), landing.made_at(q));
                let is_plain = !self.is_made(its) && landing.is_beneath(x, to);
                let is_said = is_plain || self.is_told(landing, Whose::Others, x);
                if is_said || self.is_same(its, on) || !self.is_made(on) {
                    continue;
                }
                let places = list_of(&mut all, on);
                // (Said of a directory above it.)
                let is_in = |y: &&View<'_>| under_dir(&x.at, &y.at) && x.goes.is_as(&y.goes);
                if !places.iter().any(is_in) {
                    places.push(x);
                }
            }
        }
        let place = |x: &View<'_>| {
            let if_any = if landing.has_any(x) {
                ""
            } else {
                " (if anything)"
            };
            let its = self.named(landing.mount_at(x.place));
            format!("under {}{if_any}, of {its}", x.at)
        };
        let note = |(e, places): (&Value, Vec<&View<'_>>)| {
            let places: Vec<String> = places.into_iter().map(place).collect();
            let (shown, what) = self.subject(e);
            let text = format!(
                "{shown}: WARNING: {what} gets files that aren't its own: what the backup has {}, goes onto it{}",
                places.join(", and "),
                self.by_order()
            );
            self.covered_coded(e, "mixed", text)
        };
        all.into_iter().map(note).collect()
    }
}
