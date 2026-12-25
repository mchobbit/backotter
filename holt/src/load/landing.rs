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
//!     fstab: such a mount point is empty as a rule (`bare`).  But what was
//!     mounted by hand over a directory above may have had files at its place.
//!
//! Nor does it look at what the restore leaves out on purpose, whatever is
//! mounted: scratch directories and the backup tool's own files.

use super::codes::{Note, NoteCode};
use super::commands::{Builder, Cmd};
use super::covered::{as_shown, mounted};
use super::elsewhere::{in_doubt, over};
use super::layout::all_devices;
use super::secondview::{self, Over};
use super::shared::{Plan, backup_mount_points, let_through_in_order, under_dir};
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

    /// The directory REST below it.
    fn at(&self, rest: &str) -> Self {
        Self {
            fs: self.fs.clone(),
            path: join(&self.path, rest),
        }
    }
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

/// How a note says that a filesystem gets nothing back, and that it gets others'
/// files.
const EMPTY: &str = "is made anew, EMPTY";
const WITHOUT: &str = "is made anew without the files it had";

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
            Goes::On(q, _) if *q == at => Self::On,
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

/// Such a place of one that isn't back, and what of it is.
struct Astray<'d, 'l> {
    view: &'d View<'l>,
    but: Vec<String>,
}

/// Where the files of a backup go (the module doc).
pub(super) struct Landing<'v> {
    /// The places that the backup was read from, by their paths in it.  None:
    /// the dump doesn't tell whose files are there.
    places: BTreeMap<String, Option<Place<'v>>>,
    /// Those of them that it wasn't read from: a mount was there that is no source
    /// of it.  Whatever that was mounted on, the backup doesn't have there.
    unread: HashSet<String>,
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
    /// The filesystems that --reformat makes another type of, where the
    /// source's subvolumes are directories: any of theirs is right for a file.
    remade: BTreeSet<String>,
}

/// Where a directory that something was mounted on by hand is there for that.
const FOR_MOUNTS: [&str; 3] = ["/media", "/mnt", "/run"];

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
    let (at, found) = upwards(p).find_map(|d| map.get_key_value(d))?;
    Some((at, found))
}

/// The path that a glob of `glob_literal`'s is of.
fn literal(glob: &str) -> String {
    let mut chars = glob.chars();
    let next = || match chars.next()? {
        '\\' => chars.next(),
        c => Some(c),
    };
    std::iter::from_fn(next).collect()
}

/// `Landing::globs` of GLOBS.  (One of a directory itself is only of what that
/// has of its own, its mode and times, and not of what is in it.)
fn by_directory(globs: &[String]) -> HashMap<String, (usize, bool)> {
    let mut out = HashMap::new();
    for (i, g) in globs.iter().enumerate() {
        let (is_out, g) = g.strip_prefix('!').map_or((false, &g[..]), |g| (true, g));
        if let Some(dir) = g.strip_suffix("/**") {
            out.insert(literal(dir), (i, is_out));
        }
    }
    out
}

/// Whether GLOBS (`by_directory`'s) leave out what is in P: the last of all that
/// have it says so.
fn is_left_out(globs: &HashMap<String, (usize, bool)>, p: &str) -> bool {
    let last = upwards(p).filter_map(|d| globs.get(d)).max();
    last.is_some_and(|(_, is_out)| *is_out)
}

impl<'v> Landing<'v> {
    /// The place that the backup has P from; None: the dump doesn't tell whose
    /// files those are.
    fn place(&self, p: &str) -> Option<(&str, &Place<'v>)> {
        let (at, place) = nearest(&self.places, p)?;
        Some((at, place.as_ref().filter(|x| !x.in_doubt)?))
    }

    /// Whether an older dump leaves open what was seen at P.
    pub(super) fn is_in_doubt(&self, p: &str) -> bool {
        let place = nearest(&self.places, p).and_then(|(_, x)| x.as_ref());
        place.is_some_and(|x| x.in_doubt)
    }

    /// What was mounted at P, one of `View`'s places.
    fn mount_at(&self, p: &str) -> &Value {
        let place = self.places.get(p).and_then(Option::as_ref);
        place.map_or(&Value::Null, |x| &*x.mount)
    }

    /// What the restore mounts at P, one of `Goes`' places.
    pub(super) fn made_at(&self, p: &str) -> &Value {
        let own = self.apart.get(p);
        let place = own.or_else(|| self.mounts.get(p)?.as_ref());
        place.map_or(&Value::Null, |x| &*x.mount)
    }

    /// Where the restore puts what the backup has in P.
    pub(super) fn goes(&self, p: &str) -> Goes<'_> {
        if let Some((at, own)) = nearest(&self.apart, p) {
            return Goes::On(at, Some(own.dir.at(from(p, at))));
        }
        if is_left_out(&self.globs, p) {
            return Goes::Out;
        }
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
        let at = &told.at[..];
        let is_same = |to: &Dir| {
            let there = self.mounts.get(at).and_then(Option::as_ref);
            there.is_some_and(|there| there.dir.fs == to.fs)
        };
        let (goes, to) = match (told.there, &x.goes) {
            (There::Out, Goes::Out) => (true, None),
            // (Or onto a subvolume of that, mounted below.)
            (There::On, Goes::On(q, to)) => {
                (*q == at || to.as_ref().is_some_and(is_same), to.as_ref())
            }
            (There::Below, Goes::On(q, to)) => (*q != at && under_dir(at, q), to.as_ref()),
            _ => (false, None),
        };
        goes && under_dir(&x.at, at)
            && match whose {
                Whose::Own => told.of.as_ref() == Some(&x.dir.fs),
                // (That of the directory there needs no name.  But it says nothing
                // of what another mount below had.)
                Whose::Others if told.there == There::Below => {
                    x.place == at || !under_dir(x.place, at)
                }
                Whose::Others => told.onto.is_some() && told.onto.as_ref() == to.map(|to| &to.fs),
            }
    }

    /// Whether TO, where the files of X go, is the directory that X was mounted
    /// on, or is on the root: a share's files, say, go there in any restore.
    fn is_beneath(&self, x: &View<'_>, to: &Dir) -> bool {
        let above = upwards(x.place).skip(1);
        let mut above = above.filter_map(|d| Some((d, self.places.get(d)?.as_ref()?)));
        above.any(|(d, on)| on.dir.at(from(&x.at, d)) == *to || d == "/" && on.dir.fs == to.fs)
    }

    /// Whether the restore has DIR at P.
    pub(super) fn shows(&self, p: &str, dir: &Dir) -> bool {
        matches!(self.goes(p), Goes::On(_, Some(to)) if to == *dir)
    }

    /// Whether what the backup has in P goes back where it was.
    pub(super) fn is_home(&self, p: &str) -> bool {
        let view = self.view(p);
        view.is_some_and(|x| self.is_back(&x.dir, &x.goes))
    }

    /// The paths where the backup would have DIR if it were seen there, each with
    /// the place that it is by.
    fn paths_of(&self, dir: &Dir) -> impl Iterator<Item = (&String, String)> {
        let places = self.of.get(&dir.fs).into_iter().flatten();
        places.filter_map(|place| {
            let shown = &self.places.get(place)?.as_ref()?.dir.path;
            let is_in = under_dir(&dir.path, shown);
            is_in.then(|| (place, join(place, from(&dir.path, shown))))
        })
    }

    /// The places where DIR was seen.
    fn views(&self, dir: &Dir) -> Vec<View<'_>> {
        let view = |(place, at): (&String, String)| self.view(&at).filter(|x| x.place == place);
        self.paths_of(dir).filter_map(view).collect()
    }

    /// Whether the dump doesn't tell of one of them if DIR was seen there.
    fn is_unsure(&self, dir: &Dir) -> bool {
        let is_unread = |p: &str| {
            let place = nearest(&self.places, p);
            place.is_some_and(|(at, _)| self.unread.contains(at))
        };
        let mut all = self.paths_of(dir);
        all.any(|(_, at)| self.place(&at).is_none() && !is_unread(&at))
    }

    /// Where the backup has the files of DIR that the restore puts back into it.
    pub(super) fn home(&self, dir: &Dir) -> Option<String> {
        let mut views = self.views(dir).into_iter();
        views.find(|x| self.is_back(dir, &x.goes)).map(|x| x.at)
    }

    /// Whether the backup has files of DIR, or of a directory below it.
    pub(super) fn has_part_of(&self, dir: &Dir) -> bool {
        let places = self.of.get(&dir.fs).into_iter().flatten();
        let mut shown = places.filter_map(|p| self.places.get(p)?.as_ref());
        shown.any(|place| under_dir(&place.dir.path, &dir.path)) || !self.views(dir).is_empty()
    }

    /// Whether X's directory was there: a mount showed it.  (One below may not
    /// be, or have no files.)
    fn has_any(&self, x: &View<'_>) -> bool {
        let places = self.of.get(&x.dir.fs).into_iter().flatten();
        let mut shown = places.filter_map(|p| self.places.get(p)?.as_ref());
        shown.any(|place| place.dir == x.dir)
    }

    /// Whether DIR is one of `bare`, or below one.
    fn is_bare(&self, dir: &Dir) -> bool {
        let is_point = |path: &str| {
            let (fs, path) = (dir.fs.clone(), path.to_string());
            self.bare.contains(&Dir { fs, path })
        };
        upwards(&dir.path).any(is_point)
    }

    /// All the paths where the dump or the plan has something else than above it.
    fn paths(&self) -> BTreeSet<&String> {
        let mounts = self.places.keys().chain(self.mounts.keys());
        mounts
            .chain(self.apart.keys())
            .chain(self.globs.keys())
            .collect()
    }

    /// The filesystems that get files which aren't theirs, or weren't there: they
    /// don't come back empty.
    fn filled(&self) -> HashSet<String> {
        let onto = |p: &String| {
            let (at, place) = nearest(&self.places, p)?;
            let dir = place.as_ref()?.dir.at(from(p, at));
            let goes = self.goes(p);
            let is_theirs = self.is_back(&dir, &goes) || self.is_bare(&dir);
            match goes {
                Goes::On(_, Some(to)) if !is_theirs => Some(to.fs),
                _ => None,
            }
        };
        self.paths().into_iter().filter_map(onto).collect()
    }

    /// The directories to look at, with where each was seen: those of `paths`.
    /// Below one that isn't there what holds of that holds as well.
    fn dirs(&self) -> Dirs<'_> {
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
    /// (Those of `over` as if the backup has all of that, at the first place.)
    pub(super) fn tree_globs(&self, ms: &[(String, Cmd)]) -> Vec<String> {
        let made: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let over = self.over(&made);
        let mut globs: Vec<String> = self.btrfs.values().flat_map(Plan::globs).collect();
        let through = self.btrfs.values();
        let through = through
            .flat_map(|p| p.alias_mount_point_globs(&made, &over))
            .collect();
        let through = let_through_in_order(&globs, through);
        globs.extend(through);
        globs.splice(0..0, secondview::globs_of(&over));
        globs.extend(self.later_globs());
        globs
    }

    /// Those of them after the btrfs plans' own.
    fn later_globs(&self) -> Vec<String> {
        let mut globs = self.left_out_pool_globs();
        globs.extend(self.left_empty_globs());
        let reformat = self.layout.arr(&["load_reformat", "restore_globs"]).iter();
        globs.extend(reformat.filter_map(Value::as_str).map(str::to_string));
        globs.extend([&self.unlisted_globs[..], &self.moved_globs].concat());
        globs
    }

    /// `Plan::over`, with MADE, the mount stage's mount points.  Without the views
    /// that a later glob leaves out all the same, and those where the dump saw
    /// something else than the place's directory (another mount hid that one, or it
    /// wasn't mounted): what the backup has there are others' files.  A place
    /// without any view left comes back as the backup has it.
    pub(super) fn over(&self, made: &[String]) -> Vec<Over> {
        let v = &self.layout.v;
        let over = covered::places_over(v);
        let all: BTreeSet<String> = backup_mount_points(v)
            .into_iter()
            .chain(made.iter().cloned())
            .filter(|p| !over.iter().any(|o| o.at == *p))
            .collect();
        let all: Vec<String> = all.into_iter().collect();
        let plans = self.btrfs.values();
        let mut out: Vec<Over> = plans.flat_map(|p| p.over(&over, &all)).collect();
        if out.is_empty() {
            return out;
        }
        let later = by_directory(&self.later_globs());
        let (places, unread) = self.places();
        let entries = self.dumped.arr(&["storage", "mounts"]);
        let hidden = Hidden::of(&self.dumped.v);
        // The directory seen at V.  None: the dump doesn't tell, or (true) it was a
        // memory filesystem's or the like.
        let seen = |v: &str| {
            let Some((at, place)) = nearest(&places, v) else {
                return (None, false);
            };
            // (Or a mount that is no source of a backup.)
            let other = || hidden.seen_at(entries, at).map(|e| self.dir_of(e));
            let dir = match place {
                Some(x) => (!x.in_doubt).then(|| x.dir.clone()),
                None => other(),
            };
            let is_none = dir.is_none() && unread.contains(at);
            (dir.map(|d| d.at(from(v, at))), is_none)
        };
        for o in &mut out {
            let (its, _) = seen(&o.place.seen_at);
            let is_others = |v: &String| {
                let (there, is_none) = seen(v);
                let is_other = its.is_some() && there.is_some() && there != its;
                *v != o.place.seen_at && (is_none || is_other)
            };
            o.views.retain(|v| !is_left_out(&later, v) && !is_others(v));
        }
        out.retain(|o| !o.views.is_empty());
        out
    }

    /// Notes on the files that were under a memory filesystem or an overlay, and
    /// come back by MS, the mount stage's mounts, from where the backup has them.
    pub(super) fn over_notes(&mut self, ms: &[(String, Cmd)]) {
        let all = self.layout.arr(&["storage", covered::MOUNTED_OVER]);
        if self.fam.is_some() || all.is_empty() {
            return;
        }
        let landing = self.landing(ms, &self.tree_globs(ms));
        let made: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let over = self.over(&made);
        let note = |m: &Value| {
            let of = |k: &str| m.get_str(k).unwrap_or_default();
            let its = over.iter().find(|o| o.at == trim(of("target")));
            let Over { at, views, .. } = its.filter(|o| landing.is_home(&o.views[0]))?;
            let (from, there) = (
                views.join(" or "),
                if views.len() > 1 {
                    "one of these"
                } else {
                    "there"
                },
            );
            let what = match of("fstype") {
                ty @ ("overlay" | "efivarfs") => format!("an {ty}"),
                ty => format!("a {ty}"),
            };
            Some(format!(
                "{what} was mounted at {at} when the source was dumped, over a directory with files: if the backup has files at {from}, they are restored into it from {there}, and what the backup has at {at} itself is left out; if not, {at} comes back as the backup has it (the restore stage asks the backup, and says so)"
            ))
        };
        let notes: Vec<String> = all.iter().filter_map(note).collect();
        self.notes.extend(notes);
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
            for s in plan.into_iter().flat_map(|p| &p.shared) {
                let own = self.place_on(device.unwrap_or_default(), &s.path);
                apart.insert(trim(&s.backup).to_string(), own);
            }
        }
        let remade = all_devices(v).filter(|d| d.at(&["content", "reformatted_from"]).is_some());
        let remade = remade.filter_map(|d| Some(self.fs_on(d.get_str("name")?)));
        Landing {
            bare: self.bare(&places),
            places,
            unread,
            of,
            mounts: self.made_places(ms),
            apart,
            globs: by_directory(globs),
            remade: remade.collect(),
        }
    }

    /// `Landing::places` and `unread`, by the dump as it is, and not by load's
    /// copy.
    fn places(&self) -> (BTreeMap<String, Option<Place<'a>>>, HashSet<String>) {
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
        let memory = covered::places_over(&layout.v);
        let covers = known.found.iter().map(|(_, c)| c);
        let covers = covers.chain(self.moved.iter().filter_map(|m| m.by.as_ref()));
        let covers = covers.filter(|c| !listed.contains(&(&c.target, &c.source)));
        let covers = covers.map(|c| (&c.target[..], true));
        let covers = covers.chain(memory.iter().map(|o| (&o.at[..], true)));
        // (Of what is on none of its disks, a share's directory say, no dump
        // records what hid it.  The order tells that.)
        let is_under = |e: &Value| {
            let i = entries.iter().position(|x| std::ptr::eq(x, e));
            let i = i.filter(|_| !covered::on_the_disks(&layout.v, e));
            i.is_some_and(|i| over(entries, i).is_some())
        };
        let others = entries.iter().filter(|e| !is_share(e) && !is_under(e));
        let others =
            others.filter(|e| !paths.contains_key(trim(at(e))) && seen_at(at(e)).is_some());
        let others = others.map(|e| (at(e), !is_unsure(e)));
        // (Nor does an older dump tell what hid each.)
        let by_none = self.moved.iter().filter(|m| m.by.is_none());
        let by_none = by_none.map(|m| (at(&entries[m.mount]), false));
        let mut unread = HashSet::new();
        for (p, is_sure) in covers.chain(others).chain(by_none) {
            if let Some((at, path)) = nearest(&paths, trim(p)) {
                let p = join(path, from(trim(p), at));
                if !out.contains_key(&p) {
                    out.insert(p.clone(), None);
                    unread.extend(is_sure.then_some(p));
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

    /// `Landing::bare`, by PLACES and by what fstab has there.
    fn bare(&self, places: &BTreeMap<String, Option<Place<'_>>>) -> HashSet<Dir> {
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
            is_its || FOR_MOUNTS.iter().any(|d| under_dir(at, d))
        };
        let mut points: BTreeSet<&str> = lines.keys().copied().collect();
        points.extend(places.iter().filter(is_point).map(|(at, _)| &at[..]));
        let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
        let sets = sets.filter(|d| d.get_str("canmount") != Some("off"));
        let sets = sets.filter_map(|d| d.get_str("mountpoint"));
        points.extend(sets.filter(|p| p.starts_with('/')).map(trim));
        let line = |l: &Value| {
            let device = l.get_str("resolves_to")?;
            let subvol = covered::subvol_by(v, device, l.get_str("options").unwrap_or_default());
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
            .set("super_options", format!("subvol={subvol}"))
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
        let astray = self.astray(&landing, &dirs);
        self.twice_notes(&landing, &astray);
        let mut notes = self.astray_notes(&landing, &dirs, &astray);
        notes.extend(self.mixed_notes(&landing, &dirs, &astray));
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
                let instead = self.instead(landing, x);
                format!("under {}{remarks} {goes}{instead}", x.at)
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

    /// What a note adds of the files of X where a memory filesystem or an overlay
    /// was over their directory: what the backup has at that place goes there, and
    /// that is the same files where the backup is of a copy of the tree on which
    /// nothing was mounted.
    fn instead(&self, landing: &Landing<'_>, x: &View<'_>) -> String {
        let all = covered::places_over(&self.layout.v);
        let mut its = all.iter().filter(|o| under_dir(&x.at, &o.seen_at));
        let its = its.find_map(|o| {
            let place = join(&o.at, from(&x.at, &o.seen_at));
            landing
                .is_back(&x.dir, &landing.goes(&place))
                .then_some(place)
        });
        its.map(|at| format!(" (what it has at {at} goes into that directory instead: if nothing was mounted there in the tree that was backed up, those are the same files, and nothing is missing)"))
            .unwrap_or_default()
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
        .set("root", subvol.unwrap_or("/"))
        .set_some("super_options", subvol.map(|sv| format!("subvol={sv}")))
        .build()
}
