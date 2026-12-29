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
use super::elsewhere::{in_doubt, over};
use super::layout::all_devices;
use super::rawvol::{is_restic, snapshot_path};
use super::shared::{Plan, let_through_in_order, under_dir};
use super::shell_quote;
use super::snapid::is_id;
use super::unlisted::{Twice, follows_mounts};
use crate::covered::{self, Hidden, trim};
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

/// How a note says that a filesystem gets nothing back, and that it gets others'
/// files.
const EMPTY: &str = "is made anew, EMPTY";
const WITHOUT: &str = "is made anew without the files it had";

/// Such a place of one that isn't back, and what of it is.
struct Astray<'d, 'l> {
    view: &'d View<'l>,
    but: Vec<String>,
}

/// Where every system has a memory filesystem, which no dump lists: what a disk has
/// there is stale, and nothing is said of it.
const RUN: &str = "/run";

/// The directories below X, by their paths there, that are back all the same, as
/// they are at another place of the backup too: of DIRS, LANDING's.
fn back_below(landing: &Landing<'_>, dirs: &Dirs<'_>, x: &View<'_>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let its = dirs.range(x.dir.clone()..).skip(1);
    let its = its.take_while(|(d, _)| d.fs == x.dir.fs);
    for (d, views) in its.filter(|(d, _)| under_dir(&d.path, &x.dir.path)) {
        let is_back = || views.iter().any(|y| landing.is_back(d, &y.goes));
        let here = views.iter().find(|y| y.place == x.place).map(|y| &y.at);
        let here = here.filter(|at| !out.iter().any(|b| under_dir(at, b)));
        if let Some(at) = here.filter(|_| is_back()) {
            out.push(at.clone());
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

/// `Landing::empty`, by OVER, PLACES and UNREAD.
fn empty(
    over: &[Over],
    places: &BTreeMap<String, Option<Place<'_>>>,
    unread: &Shown,
) -> HashSet<Dir> {
    let under = |o: &Over| {
        let (at, place) = nearest(places, upwards(&o.at).nth(1)?)?;
        let own = place.as_ref().map(|x| &x.dir);
        let dir = own.or_else(|| unread.get(at)?.as_ref())?;
        Some(dir.at(from(&o.at, at)))
    };
    let of_empty = over.iter().filter(|o| o.seen_at.is_empty());
    of_empty.filter_map(under).collect()
}

impl<'a> Builder<'a> {
    /// What tells the filesystem of E, an entry of `storage.mounts` or of
    /// `storage.backup_sources`, from others: its device, of a btrfs the first,
    /// or else its type and source.
    pub(crate) fn fs_of(&self, e: &Value) -> String {
        let of = |k: &str| e.get_str(k).unwrap_or_default();
        match e.get_str("device").filter(|_| of("fstype") != "zfs") {
            Some(d) => self.fs_on(d),
            None => format!("{} {}", of("fstype"), of("source")),
        }
    }

    /// The same of the filesystem on DEVICE.
    pub(crate) fn fs_on(&self, device: &str) -> String {
        let all = self.layout.arr(&["storage", "btrfs"]).iter();
        let mut all = all.map(|f| f.arr_at(&["devices"]).iter().filter_map(Value::as_str));
        let its = all.find(|ds| ds.clone().any(|d| d == device));
        its.and_then(Iterator::min).unwrap_or(device).to_string()
    }

    /// Whether A and B are mounts of the same filesystem, of a btrfs of the same
    /// subvolume.
    fn is_same(&self, a: &Value, b: &Value) -> bool {
        self.fs_of(a) == self.fs_of(b) && covered::subvol(a) == covered::subvol(b)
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

    /// What the restore leaves out of the tree, by what is known when MS, the
    /// mount stage's mounts, are: `restore`'s globs up to its scratch ones, in
    /// their order.
    pub(super) fn tree_globs(&self, ms: &[(String, Cmd)]) -> Vec<String> {
        let at: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let mut globs: Vec<String> = self.btrfs.values().flat_map(Plan::globs).collect();
        let through = self.btrfs.values();
        let through = through
            .flat_map(|p| p.alias_mount_point_globs(&at))
            .collect();
        let through = let_through_in_order(&globs, through);
        globs.extend(through);
        globs.extend(self.left_out_pool_globs());
        globs.extend(self.left_empty_globs());
        let reformat = self.layout.arr(&["load_reformat", "restore_globs"]).iter();
        globs.extend(reformat.filter_map(Value::as_str).map(str::to_string));
        globs.extend([&self.unlisted_globs[..], &self.moved_globs].concat());
        globs
    }

    /// Warnings of the files that were under a memory filesystem or an overlay
    /// (`covered::mounted_over`), but for those that come back by MS, the mount
    /// stage's mounts, from where another mount showed them.
    pub(super) fn over_notes(&mut self, ms: &[(String, Cmd)]) {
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

    /// Where the files of the backup go with MS, the mount stage's mounts, and
    /// GLOBS, the restore's.
    pub(super) fn landing(&self, ms: &[(String, Cmd)], globs: &[String]) -> Landing<'a> {
        let v = &self.layout.v;
        let (places, unread) = self.places();
        let mut of: HashMap<String, Vec<String>> = HashMap::new();
        for (at, place) in &places {
            if let Some(p) = place {
                of.entry(p.dir.fs.clone()).or_default().push(at.clone());
            }
        }
        let mut apart = BTreeMap::new();
        for f in v.arr_at(&["storage", "btrfs"]) {
            let plan = f.get_str("uuid").and_then(|u| self.btrfs.get(u));
            let device = f.arr_at(&["devices"]).iter().find_map(Value::as_str);
            let shared = plan.into_iter().flat_map(|p| &p.shared);
            let filled = plan.into_iter().flat_map(|p| &p.filled);
            let all = shared.map(|s| (&s.backup, &s.path));
            for (at, path) in all.chain(filled.map(|f| (&f.at, &f.path))) {
                let own = self.place_on(device.unwrap_or_default(), path);
                apart.insert(trim(at).to_string(), own);
            }
        }
        let remade = all_devices(v).filter(|d| d.at(&["content", "reformatted_from"]).is_some());
        let remade = remade.filter_map(|d| Some(self.fs_on(d.get_str("name")?)));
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
            apart,
            globs: by_directory(globs),
            remade: remade.collect(),
        }
    }

    /// `Landing::over`, by PLACES, with those that have none in `seen_at`.
    fn over(&self, places: &BTreeMap<String, Option<Place<'_>>>) -> Vec<Over> {
        let of = |(k, is_said)| {
            let all = self.dumped.arr(&["storage", k]).iter().map(covered::over);
            all.map(move |(at, _, views)| {
                let on = upwards(at).nth(1).and_then(|p| nearest(places, p));
                Over {
                    at: trim(at).to_string(),
                    seen_at: views.into_iter().map(str::to_string).collect(),
                    is_said,
                    is_stale: covered::is_stale(at, on.map_or("/", |(on, _)| on)),
                }
            })
        };
        let lists = [
            (covered::MOUNTED_OVER, true),
            (covered::ONLY_SEEN_AT, false),
        ];
        lists.into_iter().flat_map(of).collect()
    }

    /// `Landing::places` and `unread`, by the dump as it is, and not by load's
    /// copy.
    fn places(&self) -> (BTreeMap<String, Option<Place<'a>>>, Shown) {
        let layout = self.dumped;
        let entries = layout.arr(&["storage", "mounts"]);
        let at = |e: &'a Value| e.get_str("target").unwrap_or_default();
        let known = Hidden::of(&layout.v);
        // (Of an older dump, load/elsewhere.rs knows more.)
        let moved = || self.moved.iter().map(|m| m.mount);
        let is_moved = |e: &Value| moved().map(|i| &entries[i]).any(|x| std::ptr::eq(x, e));
        let seen_at = |at: &str| known.seen_at(entries, at).filter(|e| !is_moved(e));
        let hidden = known.found.iter().map(|(i, _)| *i).chain(moved());
        let hidden: HashSet<&str> = hidden.map(|i| at(&entries[i])).collect();
        // (Nor does it tell of all that something may have hidden.)
        let is_older = covered::is_older(&layout.v);
        let is_unsure = |e: &Value| {
            let i = entries.iter().position(|x| std::ptr::eq(x, e));
            let i = i.filter(|_| is_older && e.get_str("target") != Some("/"));
            i.is_some_and(|i| in_doubt(&layout.v, i))
        };
        let mut out = BTreeMap::new();
        // By mount point, where the backup has what was seen there.
        let mut paths = BTreeMap::new();
        for s in layout.arr(&["storage", "backup_sources"]) {
            // (A hidden one's claim is none of the dump's, `covered::put_back`.)
            if s.get(covered::INSTEAD) == Some(&Value::Null) {
                continue;
            }
            let path = trim(s.get_str("path").unwrap_or_default());
            let mut in_doubt = false;
            let mount = match s.get_str("from") {
                _ if s.get_str("fstype") == Some("raw") => continue,
                None => Some(Cow::Owned(mount_of(s))),
                Some(from) => {
                    paths.insert(trim(from).to_string(), path);
                    let seen = seen_at(from);
                    if seen.is_none() && hidden.contains(from) {
                        // (What hid that is a place itself.)
                        continue;
                    }
                    in_doubt = seen.is_some_and(is_unsure);
                    seen.map(Cow::Borrowed)
                }
            };
            let place = mount.map(|mount| Place {
                dir: self.dir_of(&mount),
                by_hand: self.is_by_hand(path, &mount),
                in_doubt,
                mount,
            });
            out.insert(path.to_string(), place);
        }
        // What the dump doesn't list, and what is no source.  (A share is one, but
        // where it was hidden: then the place shows what is above it.)
        let of = |e: &'a Value| e.get_str("source").unwrap_or_default();
        let is_share = |e: &Value| {
            let is_disk = e.get_str("source").is_some_and(|s| s.starts_with("/dev/"));
            e.get_str("device").is_none() && e.get("alias_of").is_none() && !is_disk
        };
        let listed: HashSet<(&str, &str)> = entries.iter().map(|e| (at(e), of(e))).collect();
        let covers = known.found.iter().map(|(_, c)| c);
        let covers = covers.chain(self.moved.iter().filter_map(|m| m.by.as_ref()));
        let covers = covers.filter(|c| !listed.contains(&(&c.target, &c.source)));
        let covers = covers.map(|c| (&c.target[..], true, None));
        // (Of what is on none of its disks, a share's directory say, no dump
        // records what hid it.  The order tells that.)
        let is_under = |e: &Value| {
            let i = entries.iter().position(|x| std::ptr::eq(x, e));
            let i = i.filter(|_| !covered::on_the_disks(&layout.v, e));
            i.is_some_and(|i| over(entries, i).is_some())
        };
        let others = entries.iter().filter(|e| !is_share(e) && !is_under(e));
        let others = others.filter(|e| !paths.contains_key(trim(at(e))));
        let others =
            others.filter_map(|e| Some((at(e), !is_unsure(e), Some(self.dir_of(seen_at(at(e))?)))));
        // (Nor does an older dump tell what hid each.)
        let by_none = self.moved.iter().filter(|m| m.by.is_none());
        let by_none = by_none.map(|m| (at(&entries[m.mount]), false, None));
        let mut unread = Shown::new();
        for (p, is_sure, dir) in covers.chain(others).chain(by_none) {
            if let Some((at, path)) = nearest(&paths, trim(p)) {
                let p = join(path, from(trim(p), at));
                if !out.contains_key(&p) {
                    out.insert(p.clone(), None);
                    unread.extend(is_sure.then_some((p, dir)));
                }
            }
        }
        (out, unread)
    }

    /// Whether the system doesn't itself mount E, an entry of `storage.mounts`,
    /// at P, where the backup has what that showed.
    fn is_by_hand(&self, p: &str, e: &Value) -> bool {
        let v = &self.dumped.v;
        let mut lines = v.arr_at(&["storage", "fstab"]).iter();
        let of = |k: &str| e.get_str(k);
        let is_line = |l: &Value| {
            // (A share has no device.)
            let is_its = match of("device") {
                Some(_) => covered::names(v, l, e) && covered::directory(e).is_empty(),
                None => l.get_str("spec") == of("source") || l.get_str("type") == of("fstype"),
            };
            l.get_str("file").map(trim) == Some(p) && is_its
        };
        p != "/"
            && follows_mounts(v)
            && !lines.any(is_line)
            && !covered::is_esp(v, e)
            && covered::by_hand(v, of("fstype"), of("source"))
    }

    /// `Landing::bare`, by PLACES, by the restore's MOUNTS and by what fstab has there.
    fn bare(
        &self,
        places: &BTreeMap<String, Option<Place<'_>>>,
        mounts: &BTreeMap<String, Option<Place<'_>>>,
    ) -> HashSet<Dir> {
        let v = &self.dumped.v;
        let mut lines = BTreeMap::new();
        for l in v.arr_at(&["storage", "fstab"]) {
            let file = l.get_str("file").filter(|f| f.starts_with('/'));
            if let Some(file) = file.filter(|_| l.get_str("type") != Some("swap")) {
                lines.insert(trim(file), l);
            }
        }
        let is_point = |(at, place): &(&'_ String, &Option<Place<'_>>)| {
            let is_its = place.as_ref().is_some_and(|p| !p.by_hand);
            is_its || under_dir(at, RUN)
        };
        let mut points: BTreeSet<&str> = lines.keys().copied().collect();
        points.extend(places.iter().filter(is_point).map(|(at, _)| &at[..]));
        let is_left = |p: &str| places.contains_key(p) && !mounts.contains_key(p);
        points.retain(|p| under_dir(p, RUN) || !is_left(p));
        let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
        let sets = sets.filter(|d| d.get_str("canmount") != Some("off"));
        let sets = sets.filter_map(|d| d.get_str("mountpoint"));
        points.extend(sets.filter(|p| p.starts_with('/')).map(trim));
        let line = |l: &Value| {
            let device = l.get_str("resolves_to")?;
            let opts = crate::mounts::unescape(l.get_str("options").unwrap_or_default());
            let subvol = covered::subvol_by(v, device, &opts);
            Some(Dir {
                fs: self.fs_on(device),
                path: join("/", &subvol),
            })
        };
        let mut out = HashSet::new();
        for p in points {
            let seen = |d: &str| {
                let place = places.get(d)?.as_ref().filter(|p| !p.by_hand)?;
                Some(place.dir.at(from(p, d)))
            };
            let listed = |d: &str| Some(line(lines.get(d)?)?.at(from(p, d)));
            out.extend(upwards(p).skip(1).find_map(seen));
            out.extend(upwards(p).skip(1).find_map(listed));
        }
        // (One that was mounted elsewhere is more than that.)
        for place in places.values().flatten() {
            out.remove(&place.dir);
        }
        out
    }

    /// `Landing::mounts`, of MS.
    fn made_places(&self, ms: &[(String, Cmd)]) -> BTreeMap<String, Option<Place<'a>>> {
        let v = &self.layout.v;
        // By their names here, the source's devices and datasets.
        let mut devices = HashMap::new();
        for d in all_devices(v).filter_map(|d| d.get_str("name")) {
            if let Some(here) = self.names.dev(d) {
                devices.entry(here).or_insert(d);
            }
        }
        let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
        let sets = sets.filter_map(|d| d.get_str("name"));
        let sets: HashMap<String, &str> = sets.map(|n| (self.zname(n), n)).collect();
        let place = |c: &Cmd| {
            let (what, opts, _) = mounted(c)?;
            if let Some(name) = sets.get(what) {
                let set = Obj::new().set("fstype", "zfs").set("source", *name);
                return Some(self.restored(set.build()));
            }
            let device = *devices.get(what)?;
            Some(self.place_on(device, &covered::subvol_by(v, device, opts)))
        };
        let all = ms.iter().map(|(p, c)| (trim(p).to_string(), place(c)));
        all.collect()
    }

    /// A place of the restore where the filesystem on DEVICE is, of a btrfs its
    /// subvolume SUBVOL.
    fn place_on(&self, device: &str, subvol: &str) -> Place<'a> {
        let ty = self.layout.content(device).and_then(|c| c.get_str("type"));
        let subvol = join("/", subvol);
        let e = Obj::new()
            .set("device", device)
            .set("fstype", ty)
            .set(
                "super_options",
                format!("subvol={}", covered::as_kernel(&subvol)),
            )
            .set("root", subvol);
        self.restored(e.build())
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

    /// The last look at the plan (the module doc).
    pub(super) fn landing_notes(&mut self) {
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
        let its = |n: &Note| {
            let device = n.str_field("device").map(|d| self.fs_on(d));
            n.code == NoteCode::NotRestored && device.is_some_and(|d| filled.contains(&d))
        };
        let its: Vec<bool> = self.note_codes.iter().map(its).collect();
        for (n, _) in self.note_codes.iter_mut().zip(its).filter(|(_, its)| *its) {
            let text = n.text.replacen(EMPTY, WITHOUT, 1);
            for t in self.notes.iter_mut().filter(|t| **t == n.text) {
                t.clone_from(&text);
            }
            n.text = text;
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
        let is_unsaid = |(_, views): &(&Dir, &Vec<View<'_>>)| {
            let is_told = |x: &View<'_>| self.is_told(landing, Whose::Own, x);
            is_astray(landing, views)
                && self.is_made(landing.mount_at(views[0].place))
                && !views.iter().any(is_told)
        };
        let its = dirs.iter().filter(is_unsaid);
        its.map(|(dir, _)| dir.clone()).collect()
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
        let mut notes = Vec::new();
        let archiver = &self.opts.archiver;
        let (flags, to) = match is_restic(archiver) {
            true => ("", " --target"),
            false => (" --numeric-id", ""),
        };
        // (`latest` may be another backup by then.)
        let snapshot = &self.opts.snapshot;
        let word = snapshot.split(':').next().unwrap_or_default();
        let (snapshot, which) = match is_id(word) {
            true => (snapshot.clone(), ""),
            false => (
                snapshot.replacen(word, "SNAPSHOT", 1),
                ", SNAPSHOT the ID of the backup you restored",
            ),
        };
        let its = |p: &&String| !landing.mounts.contains_key(*p);
        for p in landing.places.keys().filter(its) {
            let on = upwards(p).nth(1).and_then(|d| nearest(&landing.places, d));
            let Some((at, Some(on))) = on else { continue };
            let own = on.dir.at(from(p, at));
            if !astray.contains(&own) || !landing.is_back(&own, &landing.onto(p)) {
                continue;
            }
            let views = &dirs[&own];
            let x = views.iter().find(|x| x.goes == Goes::Out);
            let (x, put) = x.map_or((&views[0], ", where the restore puts them"), |x| (x, ""));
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
            let text = format!(
                "{}: WARNING: the files, if any, that the directory {p} has under what was mounted there {lost}, run this on the restored system, with nothing mounted at {p} or below it (REPOSITORY is the backup's{which}): `{} -r REPOSITORY restore{flags} --target-metadata {}{to} {}`",
                self.subject(e).0,
                shell_quote(archiver),
                shell_quote(&snapshot_path(&snapshot, &x.at)),
                shell_quote(p)
            );
            notes.push(self.covered_coded(e, "astray", text));
            astray.retain(|d| !d.is_below(&own) || dirs[d].iter().all(|y| y.place != x.place));
        }
        notes
    }

    /// The notes of the filesystems that don't get all of their files back:
    /// ASTRAY, of DIRS, those of LANDING.
    fn astray_notes(
        &self,
        landing: &Landing<'_>,
        dirs: &Dirs<'_>,
        astray: &BTreeSet<Dir>,
    ) -> Vec<Note> {
        // By filesystem, of a btrfs by subvolume.
        let mut all: Vec<(&Value, Vec<Astray<'_, '_>>)> = Vec::new();
        for views in astray.iter().map(|d| &dirs[d]) {
            let e = landing.mount_at(views[0].place);
            let its = |(x, _): &(&Value, _)| covered::identity(x) == covered::identity(e);
            let i = all.iter().position(its).unwrap_or(all.len());
            if i == all.len() {
                all.push((e, Vec::new()));
            }
            for x in views {
                // (Said of a directory above it.)
                let is_said = |y: &Astray<'_, '_>| {
                    let but = y.but.iter().any(|b| under_dir(&x.at, b));
                    under_dir(&x.at, &y.view.at) && x.goes.is_as(&y.view.goes) && !but
                };
                if !all[i].1.iter().any(is_said) {
                    let but = back_below(landing, dirs, x);
                    all[i].1.push(Astray { view: x, but });
                }
            }
        }
        let note = |(e, places): (&Value, Vec<Astray<'_, '_>>)| {
            let place = |Astray { view: x, but }: &Astray<'_, '_>| {
                let mut remarks = Vec::new();
                if !landing.has_any(x) || !but.is_empty() {
                    remarks.push("if anything".to_string());
                }
                remarks.extend(match &but[..] {
                    [] => None,
                    [one] => Some(format!("except {one}, which is back")),
                    [one, more @ ..] => Some(format!(
                        "except {one} and {} more, which are back",
                        more.len()
                    )),
                });
                let remarks = match remarks.join("; ") {
                    r if r.is_empty() => r,
                    r => format!(" ({r})"),
                };
                let goes = match x.goes {
                    Goes::On(q, Some(_)) if self.is_same(e, landing.made_at(q)) => {
                        "goes into another directory of it".to_string()
                    }
                    _ => self.goes_where(landing, &x.at),
                };
                format!("under {}{remarks} {goes}", x.at)
            };
            let places: Vec<String> = places.iter().map(place).collect();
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

    /// The notes of the filesystems that get others' files, but for those of
    /// ASTRAY, whose notes name them.
    fn mixed_notes(
        &self,
        landing: &Landing<'_>,
        dirs: &Dirs<'_>,
        astray: &BTreeSet<Dir>,
    ) -> Vec<Note> {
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
                let is_on = |(y, _): &(&Value, _)| covered::identity(y) == covered::identity(on);
                let i = all.iter().position(is_on).unwrap_or(all.len());
                if i == all.len() {
                    all.push((on, Vec::new()));
                }
                let is_in = |y: &&View<'_>| under_dir(&x.at, &y.at) && x.goes.is_as(&y.goes);
                if !all[i].1.iter().any(is_in) {
                    all[i].1.push(x);
                }
            }
        }
        let note = |(e, places): (&Value, Vec<&View<'_>>)| {
            let place = |x: &&View<'_>| {
                let its = self.named(landing.mount_at(x.place));
                let if_any = if landing.has_any(x) {
                    ""
                } else {
                    " (if anything)"
                };
                format!("under {}{if_any}, of {its}", x.at)
            };
            let places: Vec<String> = places.iter().map(place).collect();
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

/// S, a backup source that the running system had mounted nowhere, as an entry
/// of `storage.mounts`.
fn mount_of(s: &Value) -> Value {
    let subvol = s.get_str("subvol");
    Obj::new()
        .set("device", s.get_str("device"))
        .set("fstype", s.get_str("fstype"))
        .set("source", s.get_str("source"))
        .set(
            "root",
            format!("/{}", subvol.map(covered::bare).unwrap_or_default()),
        )
        .set_some("super_options", subvol.map(|sv| format!("subvol={sv}")))
        .build()
}
