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

#[cfg(test)]
mod tests {
    use super::super::Found;
    use super::super::fdisk::TableKind;
    use super::super::testing::{
        below, data_group, deb, disk, free, here, line, made, mount, on_btrfs, rlvm, row,
    };
    use super::*;
    use crate::json::Value;

    /// F with WORDS, a `;` between two:
    ///
    /// - `mount SOURCE PLACE TYPE OPTIONS` and `df SOURCE PLACE TYPE`: a line more of these lists
    /// - `no LIST`: it is missing
    /// - `fstab SPEC PLACE TYPE OPTIONS`
    /// - `disk PLACE TYPE [OPTIONS]`: `/dev/vdb1`, by the mountlist, and with OPTIONS by fstab
    /// - `files DIR NUMBER`: so many are in the backup from there
    fn with(mut f: Facts, words: &str) -> Facts {
        // autorewritten
        const ID: &str = "48334649-cf12-462e-ac15-000000000001";
        for text in words.split(';').map(str::trim).filter(|t| !t.is_empty()) {
            let (what, rest) = text.split_once(' ').unwrap();
            match (what, &rest.split(' ').collect::<Vec<_>>()[..]) {
                ("mount", _) => mount(&mut f, rest),
                ("df", [source, at, kind]) => {
                    free(&mut f, source, at, 1000, 10, 990);
                    here(&mut f.df).last_mut().unwrap().kind = (*kind).into();
                }
                ("no", ["mount"]) => f.mounts = Found::Absent,
                ("no", ["df"]) => f.df = Found::Absent,
                ("fstab", _) => line(&mut f, rest),
                ("disk", [at, kind, options @ ..]) => {
                    row(&mut f, &format!("/dev/vdb1 {at} {kind} 1048576 {ID}"));
                    for o in options {
                        line(&mut f, &format!("/dev/vdb1 {at} {kind} {o}"));
                    }
                    let parts = ["1 2048 2097152 83"];
                    here(&mut f.fdisk)[1] = disk(
                        "/dev/vdb",
                        12_884_901_888,
                        TableKind::Dos,
                        "11223344",
                        &parts,
                    );
                }
                ("files", [dir, number]) => below(&mut f, dir, number.parse().unwrap()),
                _ => panic!("{text}"),
            }
        }
        f
    }

    /// The texts KEYS of each of V's open points CODE.
    fn points(v: &Value, code: &str, keys: [&str; 2]) -> Vec<[String; 2]> {
        let all = v.arr_at(&["mondo", "open"]).iter();
        let all = all.filter(|p| p.get_str("code") == Some(code));
        all.map(|p| keys.map(|k| p.get_str(k).unwrap().into()))
            .collect()
    }

    const NONE: [[&str; 2]; 0] = [];

    fn spot(on: &str, path: &str) -> Spot {
        Spot {
            on: on.into(),
            path: path.into(),
        }
    }

    // ---- places

    #[test]
    fn a_place_is_followed_by_those_above_it() {
        for (at, want) in [
            ("/a/bc/d", &["/a/bc/d", "/a/bc", "/a"][..]),
            ("/a", &["/a"]),
            ("/", &["/"]),
            ("none", &["none"]),
        ] {
            assert_eq!(ups(at).collect::<Vec<_>>(), want);
        }
    }

    /// Places in the order that `mount` has them, one with a `~` as an `autofs`; and a 1 for
    /// each that could be seen.
    #[test]
    fn a_later_mount_there_or_above_hides_one() {
        // autorewritten
        for (places, want) in [
            ("/a /b", "11"),
            ("/a /a", "01"),
            ("/a/b/c /a", "01"),
            ("/a /a/b/c", "11"),
            ("/ab /a", "11"),
            ("/b /a /c /a", "1011"),
            // What is hidden itself hides others all the same.
            ("/a/b /a/b /a", "001"),
            // A slash at the end says nothing.
            ("/a/ /a", "01"),
            ("/a/b /a/", "01"),
            // `/` hides only another one.
            ("/proc / /a", "111"),
            ("/ /proc /", "011"),
            // Nor does an `autofs`, and it is never seen.
            ("/a ~/a", "10"),
            ("/a/b ~/a /c", "101"),
            ("~/a /a", "01"),
            ("~/a /b", "01"),
        ] {
            let mut f = Facts::default();
            for p in places.split(' ') {
                let (at, kind) = p.strip_prefix('~').map_or((p, "ext4"), |at| (at, "autofs"));
                mount(&mut f, &format!("x {at} {kind} rw"));
            }
            let seen: Vec<&str> = visible(&f)
                .iter()
                .map(|v| if *v { "1" } else { "0" })
                .collect();
            assert_eq!(seen.concat(), want, "{places}");
        }
        assert_eq!(visible(&Facts::default()), [false; 0]);
    }

    #[test]
    fn files_stay_where_they_go_into_what_they_were_in() {
        // autorewritten
        let (a, b) = (spot("vda3", "@a"), spot("vda3", "@b"));
        for (from, to, want) in [
            (Some(&a), Some(&a), true),
            (Some(&a), Some(&b), false),
            (Some(&a), None, false),
            (None, Some(&a), false),
            (None, None, false),
        ] {
            let flow = Flow {
                at: "/".into(),
                from: from.cloned(),
                by: String::new(),
                to: to.cloned(),
                files: None,
            };
            assert_eq!(flow.stays(), want, "{flow:?}");
        }
    }

    #[test]
    fn a_place_is_in_the_nearest_mount_above_it() {
        // autorewritten
        let some = |on, path| Some(spot(on, path));
        let mut all = Mounts::from([
            ("/".into(), some("vda3", "@root")),
            ("/srv".into(), some("vdb1", "")),
            ("/srv/a".into(), some("vda3", "x/y")),
            // No record says what this one showed.
            ("/srv/b".into(), None),
        ]);
        for (place, by, want) in [
            ("/", "/", some("vda3", "@root")),
            ("/etc/a", "/", some("vda3", "@root/etc/a")),
            ("/srv", "/srv", some("vdb1", "")),
            ("/srv/c/d", "/srv", some("vdb1", "c/d")),
            ("/srv2", "/", some("vda3", "@root/srv2")),
            ("/srv/a", "/srv/a", some("vda3", "x/y")),
            ("/srv/a/b", "/srv/a", some("vda3", "x/y/b")),
            ("/srv/b", "/srv/b", None),
            ("/srv/b/c", "/srv/b", None),
            ("none", "/", some("vda3", "@root/none")),
        ] {
            assert_eq!(at(&all, place), Some((&by.to_string(), want)), "{place}");
        }
        all.remove("/");
        assert_eq!(at(&all, "/etc"), None);
        assert_eq!(at(&all, "/"), None);
    }

    #[test]
    fn only_a_mount_point_has_a_number_of_files() {
        // autorewritten
        let f = "files srv 1; files srv/none 0; files srv/none/some 2; files tmp/a 3; files  0";
        let mut f = with(Facts::default(), f);
        for (place, want) in [
            // There is always something in `/`.
            ("/", Some(true)),
            ("/srv", Some(true)),
            ("/srv/none", Some(false)),
            // In a directory of one there can be some, but not if that has none.
            ("/srv/a", None),
            ("/srv/none/a", Some(false)),
            ("/srv/none/a/b", Some(false)),
            ("/srv/none/some", Some(true)),
            ("/srv/none/some/a", None),
            // Nothing above it is counted but `/`.
            ("/home/a", None),
            // Mondo passes over this, but for what it was given by name.
            ("/tmp", Some(false)),
            ("/tmp/b", Some(false)),
            ("/tmp/a", Some(true)),
        ] {
            assert_eq!(has_files(&f, place), want, "{place}");
        }
        f.exclude = Some("|/srv".into());
        assert_eq!(has_files(&f, "/srv/a"), Some(false));
        assert_eq!(has_files(&f, "/srv"), Some(true));
    }

    // ---- on top of what fstab has

    #[test]
    fn what_was_on_top_is_named_as_the_log_has_it() {
        // autorewritten
        for (source, kind, at, want) in [
            ("/dev/vdc1", "xfs", "/srv", "/dev/vdc1 (xfs)"),
            ("/dev/vdc1", "xfs", "/srv/", "/dev/vdc1 (xfs)"),
            // These sources say nothing.
            ("tmpfs", "tmpfs", "/srv", "tmpfs"),
            ("none", "tmpfs", "/srv", "tmpfs"),
            (
                "none",
                "tmpfs",
                "/srv/a",
                "a directory of tmpfs, which was mounted at /srv",
            ),
            (
                "/dev/vdc1",
                "xfs",
                "/",
                "a directory of /dev/vdc1 (xfs), which was mounted at /srv",
            ),
            ("a\tb", "c\td", "/srv", "a\\011b (c\\011d)"),
            ("e\tf", "e\tf", "/srv", "e\\011f"),
        ] {
            let top = Top {
                source,
                kind,
                by: "/srv",
                over: false,
            };
            assert_eq!(top.shown(at), want);
        }
        let top = Top {
            source: "tmpfs",
            kind: "tmpfs",
            by: "/a\tb",
            over: true,
        };
        let want = "a directory of tmpfs, which was mounted at /a\\011b";
        assert_eq!(top.shown("/a\tb/c"), want);
    }

    /// The ext4 on `vdb1` that fstab has at `/srv/a/b`, with WORDS, in which `OWN` is that
    /// mount and `HERE` the place: what the layout says that the files from there were in.
    fn top(words: &str) -> String {
        // autorewritten
        let words = words
            .replace("OWN", "/dev/vdb1 HERE ext4")
            .replace("HERE", "/srv/a/b");
        let own = if words.contains("disk ") {
            ""
        } else {
            "disk /srv/a/b ext4 defaults,nofail; "
        };
        let f = with(deb(), &format!("{own}files srv/a/b 12; {words}"));
        let all = points(&made(&f, &[]), "not_mounted", ["what", "risk"]).into_iter();
        let mut all = all.filter_map(|[what, _]| {
            let was = what.strip_prefix("/srv/a/b was ")?;
            let go = "at /srv/a/b: the files that the backup has from there go into that ext4";
            let was = was.strip_suffix(go).unwrap_or_else(|| panic!("{what}"));
            let hid = was.strip_suffix(", on top of the ext4 on vdb1 that /etc/fstab has ");
            let instead = was.strip_suffix(", and /etc/fstab has the ext4 on vdb1 ");
            let hid = hid.map(|top| format!("on top: {top}"));
            hid.or_else(|| instead.map(|top| format!("instead: {top}")))
        });
        let one = all.next().unwrap_or_default();
        assert_eq!(all.next(), None);
        one
    }

    fn all_tops(all: &[(&str, &str)]) {
        for (words, want) in all {
            assert_eq!(top(words), *want, "{words}");
        }
    }

    #[test]
    fn the_list_of_mounts_says_what_was_on_top() {
        // autorewritten
        all_tops(&[
            ("mount OWN rw", ""),
            ("mount OWN rw; mount tmpfs HERE tmpfs rw", "on top: tmpfs"),
            ("mount tmpfs HERE tmpfs rw; mount OWN rw", ""),
            ("mount tmpfs HERE tmpfs rw", "instead: tmpfs"),
            ("mount OWN rw; mount tmpfs HERE/ tmpfs rw", "on top: tmpfs"),
            (
                "mount /dev/vdb1 HERE/ ext4 rw; mount tmpfs HERE tmpfs rw",
                "on top: tmpfs",
            ),
            (
                "mount OWN rw; mount /dev/vdc1 /srv xfs rw",
                "on top: a directory of /dev/vdc1 (xfs), which was mounted at /srv",
            ),
            // The nearest one, and the last of two.
            (
                "mount a /srv/a xfs rw; mount b /srv/a xfs rw; mount c /srv2 xfs rw",
                "instead: a directory of b (xfs), which was mounted at /srv/a",
            ),
            (
                "mount a /srv xfs rw; mount b /srv/a xfs rw",
                "instead: a directory of b (xfs), which was mounted at /srv/a",
            ),
            (
                "mount b /srv/a xfs rw; mount a /srv xfs rw",
                "instead: a directory of a (xfs), which was mounted at /srv",
            ),
            ("mount OWN rw; mount tmpfs HERE/c tmpfs rw", ""),
            // Of the device's other places this says nothing.
            (
                "mount /dev/vdb1 /mnt/d ext4 rw; mount tmpfs HERE tmpfs rw",
                "instead: tmpfs",
            ),
            (
                "mount /dev/vdb1 /srv ext4 rw; mount tmpfs HERE tmpfs rw",
                "instead: tmpfs",
            ),
            ("mount OWN rw; mount tmpfs / tmpfs rw", ""),
            // Not the disk of that name.
            (
                "mount OWN rw; mount /x/vdb1 HERE xfs rw",
                "on top: /x/vdb1 (xfs)",
            ),
            // Nothing was there at all, or only something over `/`.
            ("", ""),
            ("mount tmpfs / tmpfs rw", ""),
        ]);
    }

    #[test]
    fn df_has_only_what_can_be_seen() {
        // autorewritten
        let above = "a directory of tmpfs, which was mounted at /srv";
        let both = "df OWN; df tmpfs HERE tmpfs; mount OWN rw; mount tmpfs HERE tmpfs rw";
        let turned = "df OWN; df tmpfs HERE tmpfs; mount tmpfs HERE tmpfs rw; mount OWN rw";
        all_tops(&[
            ("no mount; df tmpfs HERE tmpfs", "instead: tmpfs"),
            ("no mount; df tmpfs HERE/ tmpfs", "instead: tmpfs"),
            ("no mount; df OWN", ""),
            // It counts more than the other list.
            ("df OWN; mount OWN rw; mount tmpfs HERE tmpfs rw", ""),
            ("df tmpfs HERE tmpfs; mount OWN rw", "on top: tmpfs"),
            (
                "df a HERE xfs; df b HERE xfs; mount a HERE xfs rw",
                "instead: b (xfs)",
            ),
            // An old one has what is hidden too.
            (both, "on top: tmpfs"),
            (turned, ""),
            ("df OWN; df tmpfs HERE tmpfs; mount OWN rw", ""),
            ("no mount; df OWN; df tmpfs HERE tmpfs", ""),
            // It has nothing there, but above.
            (
                "no mount; df tmpfs /srv tmpfs",
                &format!("instead: {above}"),
            ),
            (
                "no mount; df a /srv xfs; df b /srv/a xfs; df c /srv/a xfs; df d /srv xfs",
                "instead: a directory of c (xfs), which was mounted at /srv/a",
            ),
            (
                "no mount; df tmpfs /srv tmpfs; fstab tmpfs /srv tmpfs rw",
                "",
            ),
            // Then the list of mounts has lost it, unless that has it in its place.
            (
                "mount OWN rw; df tmpfs /srv tmpfs",
                &format!("on top: {above}"),
            ),
            (
                "mount OWN rw; df tmpfs /srv tmpfs; fstab tmpfs /srv tmpfs rw",
                "",
            ),
            (
                "mount tmpfs /srv tmpfs rw; mount OWN rw; df tmpfs /srv tmpfs",
                "",
            ),
            // By its type that is another one.
            (
                "mount tmpfs /srv ramfs rw; mount OWN rw; df tmpfs /srv tmpfs",
                &format!("on top: {above}"),
            ),
            ("mount OWN rw; no df", ""),
        ]);
    }

    /// The first look at a place can have come after the log's lists.
    #[test]
    fn what_a_first_look_mounts_is_not_known() {
        // autorewritten
        let auto = "disk HERE ext4 nofail,x-systemd.automount; ";
        let other = "disk HERE ext4 nofail,x-systemd.automounted; ";
        let above = "instead: a directory of tmpfs, which was mounted at";
        let up = format!("{above} /srv");
        let near = format!("{above} /srv/a");
        all_tops(&[
            ("mount auto HERE autofs rw", ""),
            ("mount tmpfs /srv tmpfs rw; mount auto HERE autofs rw", ""),
            ("mount tmpfs /srv tmpfs rw; mount auto /srv/a autofs rw", ""),
            ("mount tmpfs /srv tmpfs rw; mount auto /srv autofs rw", ""),
            ("mount auto HERE autofs rw; mount tmpfs /srv tmpfs rw", &up),
            (
                "mount tmpfs /srv tmpfs rw; mount auto /srv/b autofs rw",
                &up,
            ),
            (
                "mount tmpfs /srv/a tmpfs rw; mount auto /srv autofs rw",
                &near,
            ),
            (&format!("{auto}no mount; df tmpfs /srv tmpfs"), ""),
            (&format!("{other}no mount; df tmpfs /srv tmpfs"), &up),
        ]);
    }

    #[test]
    fn what_fstab_has_further_up_too_is_nothing_else() {
        // autorewritten
        let told =
            |what: &str| format!("instead: a directory of {what}, which was mounted at /srv");
        all_tops(&[
            ("fstab a /srv xfs rw; mount a /srv xfs rw", ""),
            ("fstab a /srv/ xfs rw; mount a /srv xfs rw", ""),
            // The same source or, but for a disk, the same type.
            ("fstab a /srv auto rw; mount a /srv xfs rw", ""),
            ("fstab a /srv xfs rw; mount b /srv xfs rw", ""),
            (
                "fstab a /srv ext3 rw; mount b /srv xfs rw",
                &told("b (xfs)"),
            ),
            ("fstab /a /srv xfs rw; mount /b /srv xfs rw", ""),
            (
                "fstab /dev/vdd1 /srv xfs nofail; mount /dev/vdc1 /srv xfs rw",
                &told("/dev/vdc1 (xfs)"),
            ),
            (
                "fstab a /mnt/a xfs rw; mount a /srv xfs rw",
                &told("a (xfs)"),
            ),
            // But it hid what was there.
            (
                "fstab a /srv xfs rw; mount OWN rw; mount a /srv xfs rw",
                "on top: a directory of a (xfs), which was mounted at /srv",
            ),
            // A disk that the layout has, under another name than fstab's.
            ("mount /dev/vda1 /srv ext4 rw", &told("/dev/vda1 (ext4)")),
        ]);
        // At the place itself it counts.
        let there = "fstab tmpfs HERE/ tmpfs rw; mount tmpfs HERE tmpfs rw";
        assert_eq!(top(there), "instead: tmpfs");
        // `/boot` is there by its UUID, so that only another disk on it is something else.
        let all = |words: &str| {
            let own = "disk /boot/a ext4 nofail; files boot/a 12; no df; ";
            let f = with(deb(), &format!("{own}{words}"));
            points(&made(&f, &[]), "not_mounted", ["what", "risk"])
        };
        assert_eq!(all(""), NONE);
        let all = all("mount /dev/vda3 /boot ext4 rw");
        let want = "/boot/a was a directory of /dev/vda3 (ext4), which was mounted at /boot, and ";
        let told = all.iter().any(|[what, _]| what.starts_with(want));
        assert!(told, "{all:?}");
    }

    /// Without files from there another point says it.
    #[test]
    fn what_was_on_top_of_an_empty_place_is_found_too() {
        // autorewritten
        let above = "disk /srv/a ext4 nofail; mount /dev/vdb1 /srv/a ext4 rw; df tmpfs /srv tmpfs";
        // Only the mountlist has the place: then nothing says that `mount`'s list is wrong.
        let no_line = above.replace(" nofail", "");
        let slash = "disk /srv/a/ ext4 nofail; no mount; df tmpfs /srv/a tmpfs";
        for (words, want) in [
            (
                above,
                "during the backup /srv/a was a directory of tmpfs, which was mounted at /srv, so ",
            ),
            (&no_line, "it was mounted, but "),
            (slash, "during the backup /srv/a/ was tmpfs, so "),
            (
                "disk /srv/a/ ext4 nofail; no mount; df tmpfs /srv tmpfs",
                "during the backup /srv/a/ was a directory of tmpfs, which was mounted at /srv, so ",
            ),
        ] {
            let f = with(deb(), &format!("{words}; files srv/a 0; files srv 3"));
            let v = made(&f, &["vdb.use=yes"]);
            let all = points(&v, "mount_empty", ["why", "risk"]);
            let [[why, _]] = &all[..] else {
                panic!("{all:?}")
            };
            assert!(why.starts_with(want), "{why}");
        }
    }

    #[test]
    fn a_name_that_any_device_can_have_says_nothing() {
        // autorewritten
        for (source, told) in [
            ("/dev/block/8:1", false),
            ("/dev/disk/by-uuid/1", false),
            ("/dev/root", false),
            ("/x/dev/root", true),
            ("/dev/blocks", true),
            ("/dev/disks", true),
            ("/dev/roo", true),
        ] {
            let want = format!("on top: {source} (xfs)");
            let want = if told { &want } else { "" };
            let words = format!("mount OWN rw; mount {source} HERE xfs rw");
            assert_eq!(top(&words), want);
        }
        // By its number only a volume of LVM's is taken.
        for (source, told) in [("/dev/dm-7", 0), ("/dev/dmx", 1)] {
            let f = with(rlvm(), &format!("no df; mount {source} /boot xfs rw"));
            assert_eq!(
                points(&made(&f, &[]), "not_mounted", ["what", "risk"]).len(),
                told
            );
        }
    }

    #[test]
    fn what_shows_the_files_below_it_hides_none() {
        // autorewritten
        for (mount, told) in [
            ("ov HERE overlay rw,lowerdir=HERE", ""),
            ("ov HERE overlay rw,lowerdir=/x:HERE/c,upperdir=/y", ""),
            ("ov HERE overlay rw,lowerdir=/x,upperdir=HERE/", ""),
            ("ov HERE overlay rw,HERE", ""),
            ("HERE/.enc HERE fuse.gocryptfs rw", ""),
            ("ov HERE/ overlay rw,lowerdir=HERE", ""),
            ("/x:HERE HERE fuse.mergerfs rw", ""),
            ("ov HERE overlay rw,lowerdir=/srv/a", "ov (overlay)"),
            ("ov HERE overlay rw,lowerdir=HERE2", "ov (overlay)"),
            // These have files of their own.
            ("/dev/vdc1 HERE xfs rw,x=HERE", "/dev/vdc1 (xfs)"),
            ("box:HERE HERE nfs4 rw", "box:/srv/a/b (nfs4)"),
            ("box:HERE HERE fuse.new rw", "box:/srv/a/b (fuse.new)"),
            ("HERE/x HERE fuse.sshfs rw", "/srv/a/b/x (fuse.sshfs)"),
            // The options are those of the last line for the same mount.
            ("ov HERE overlay x=/x; mount ov HERE overlay x=HERE", ""),
            (
                "ov HERE overlay x=HERE; mount ov HERE overlay x=/x",
                "ov (overlay)",
            ),
            (
                "ov HERE overlay x=/x; mount ov /mnt/x overlay x=HERE",
                "ov (overlay)",
            ),
            (
                "ov HERE overlay x=/x; mount o2 HERE overlay x=HERE; df ov HERE overlay",
                "ov (overlay)",
            ),
        ] {
            let want = if told.is_empty() {
                String::new()
            } else {
                format!("on top: {told}")
            };
            assert_eq!(
                top(&format!("mount OWN rw; mount {mount}")),
                want,
                "{mount}"
            );
        }
    }

    /// Whatever the lists have there.
    #[test]
    fn nothing_is_on_top_of_the_root() {
        for words in [
            "mount /dev/vdc1 / xfs rw; no df",
            "no mount; no df; df /dev/vdc1 / xfs",
        ] {
            let v = made(&with(deb(), &format!("{words}; files  9")), &[]);
            assert_eq!(points(&v, "not_mounted", ["what", "risk"]), NONE);
        }
    }

    #[test]
    fn a_slash_behind_the_place_says_nothing() {
        // autorewritten
        let f = with(
            deb(),
            "disk /srv/ ext4 nofail; files srv/ 12; files srv 12; mount /dev/vdb1 /srv ext4 rw; \
             mount tmpfs /srv tmpfs rw; df /dev/vdb1 /srv ext4; df tmpfs /srv tmpfs",
        );
        let all = points(&made(&f, &[]), "not_mounted", ["what", "risk"]);
        let mut all = all
            .iter()
            .filter(|[what, _]| what.starts_with("/srv/ was "));
        let [what, risk] = all.next().unwrap();
        assert!(
            what.contains(" was tmpfs, on top of the ext4 on vdb1 "),
            "{what}"
        );
        assert!(
            risk.starts_with("what was in the ext4 on vdb1 itself isn't"),
            "{risk}"
        );
    }

    #[test]
    fn what_was_hidden_was_also_seen_where_files_of_it_are() {
        // autorewritten
        let hidden = "disk /srv ext4 nofail; files srv 12; mount /dev/vdb1 /srv ext4 rw; \
                      mount tmpfs /srv tmpfs rw";
        for (words, want) in [
            ("", ""),
            ("mount /dev/vdb1 /mnt/b ext4 rw; files mnt/b 1", "/mnt/b"),
            ("mount /dev/vdb1 /mnt/b/ ext4 rw; files mnt/b 1", "/mnt/b"),
            ("mount /dev/vdb1 /mnt/b ext4 rw; files mnt/b 0", ""),
            ("mount /dev/vda1 /mnt/b ext4 rw; files mnt/b 1", ""),
            ("df /dev/vdb1 /mnt/b ext4; files mnt/b 1", "/mnt/b"),
            (
                "mount /dev/vdb1 /mnt/b ext4 rw; files mnt/b 1; mount tmpfs /mnt tmpfs rw",
                "",
            ),
            (
                "mount /dev/vdb1 /mnt/c ext4 rw; files mnt/c 1; df /dev/vdb1 /mnt/b ext4; \
                 df /dev/vdb1 /mnt/c ext4; files mnt/b 1",
                "/mnt/b and /mnt/c",
            ),
            // The place itself isn't another one.
            ("df tmpfs /srv tmpfs; df /dev/vdb1 /srv/ ext4", ""),
        ] {
            let v = made(&with(deb(), &format!("{hidden}; {words}")), &[]);
            let all = points(&v, "not_mounted", ["what", "risk"]).into_iter();
            let mut all = all.filter(|[what, _]| what.starts_with("/srv was "));
            let lost = if want.is_empty() {
                "what was in the ext4 on vdb1 itself isn't in this backup: it must come from \
                 another one"
                    .into()
            } else {
                format!(
                    "of the ext4 on vdb1 itself this backup has only what was to be seen at {want}"
                )
            };
            let [_, risk] = all.next().unwrap();
            assert_eq!(risk.split(".  ").next(), Some(&*lost), "{words}");
        }
    }

    #[test]
    fn a_volume_is_known_by_each_of_its_names() {
        // autorewritten
        let mut f = rlvm();
        data_group(&mut f, "data", &["all"]);
        let id = "48334649-cf12-462e-ac15-000000000002";
        row(&mut f, &format!("/dev/mapper/data-all /srv ext4 lvm {id}"));
        line(&mut f, "/dev/data/all /srv ext4 nofail");
        let f = with(f, "files srv 12; mount /dev/mapper/data-all /srv ext4 rw");
        let all = |f: &Facts| points(&made(f, &[]), "not_mounted", ["what", "risk"]);
        assert_eq!(all(&f), NONE);
        let more = "mount tmpfs /srv tmpfs rw; mount /dev/data/all /mnt/b ext4 rw; files mnt/b 1";
        let all = all(&with(f, more));
        let want =
            "of the ext4 on data/all itself this backup has only what was to be seen at /mnt/b.";
        assert!(
            all.iter().any(|[_, risk]| risk.starts_with(want)),
            "{all:?}"
        );
    }

    // ---- the flows

    type Place<'a> = (&'a str, &'a str, &'a str);

    const ROOT: Place<'_> = ("/", "subvol=@r", "subvolid=256,subvol=/@r");
    const SRV: Place<'_> = ("/srv", "subvol=@srv", "subvolid=257,subvol=/@srv");
    /// Not in fstab.
    const HAND: Place<'_> = ("/mnt/x", "", "subvolid=300,subvol=/@x");

    /// What the layout says of files that don't stay where they were, for the btrfs with ROOT
    /// and PLACES, and with WORDS.
    fn told(places: &[Place<'_>], words: &str) -> Vec<String> {
        let v = made(&with(on_btrfs(&[&[ROOT], places].concat()), words), &[]);
        let mut all = points(&v, "subvolume_differs", ["what", "risk"]);
        all.extend(points(&v, "mount_empty", ["what", "why"]));
        let mut all: Vec<String> = all.iter().map(|texts| texts.join("; ")).collect();
        let notes = v.arr_at(&["mondo", "notes"]).iter();
        let twice = notes.filter(|n| n.get_str("code") == Some("mounted_twice"));
        all.extend(twice.map(|n| n.get_str("text").unwrap().to_string()));
        all
    }

    fn all_told(all: &[(&[Place<'_>], &str, &[&str])]) {
        for (places, words, want) in all {
            assert_eq!(told(places, words), *want, "{places:?} {words}");
        }
    }

    #[test]
    fn the_files_from_a_place_were_in_what_could_be_seen_there() {
        // autorewritten
        all_told(&[
            (&[SRV], "", &[]),
            (
                &[SRV],
                "mount tmpfs /srv tmpfs rw",
                &[
                    "/srv was tmpfs, on top of the btrfs on vda3, and /etc/fstab has the \
                     subvolume @srv there: the files that the backup has from /srv go into that; \
                     what was in @srv isn't in the backup",
                ],
            ),
            // Seen from further up.
            (
                &[("/srv/n", "subvol=@n", "subvolid=258,subvol=/@n")],
                "mount /dev/vdc1 /srv/ xfs rw",
                &[
                    "what was mounted at /srv hid /srv/n, and /etc/fstab has the subvolume @n of \
                     the btrfs on vda3 there: the files that the backup has from /srv/n go into \
                     that; they were in that, and what was in @n isn't in the backup",
                ],
            ),
            // A disk that the layout has goes by its name there.
            (
                &[SRV],
                "disk /mnt/d ext4 nofail; files mnt/d 3; mount /dev/vdb1 /mnt/d ext4 rw; mount \
                 /dev/vdb1 /srv ext4 rw",
                &[
                    "/srv was vdb1, on top of the btrfs on vda3, and /etc/fstab has the \
                     subvolume @srv there: the files that the backup has from /srv go into that; \
                     what was in @srv isn't in the backup",
                ],
            ),
            // By its type it is no subvolume.
            (
                &[("/srv", "subvol=@srv", "")],
                "mount /dev/vda3 /srv ext4 rw",
                &[
                    "/srv was the top level, and /etc/fstab has the subvolume @srv of the btrfs \
                     on vda3 there: the files that the backup has from /srv go into that; @srv \
                     has its files in the backup from /srv/@srv, where they become plain files, \
                     and the top level doesn't get its files back",
                ],
            ),
            // Here no record says which one it was.
            (
                &[("/srv", "subvol=@srv", "")],
                "mount /dev/vda3 /srv btrfs rw",
                &[
                    "vda3 (/srv) gets a new, empty subvolume @srv; it was mounted, but the \
                     backup has no files of it, and nothing shows whether there were any",
                ],
            ),
            // Without the log's list it was as fstab has it.
            (&[SRV], "no mount", &[]),
            // Each btrfs has its own.
            (
                &[SRV],
                "disk /data btrfs subvol=@d; files data 5; mount /dev/vdb1 /data btrfs \
                 rw,subvolid=300,subvol=/@e",
                &[
                    "/data was the subvolume @e of the btrfs on vdb1, and /etc/fstab has the \
                     subvolume @d there: the files that the backup has from /data go into that; \
                     what was in @d isn't in the backup, and @e doesn't get its files back",
                ],
            ),
            (
                &[SRV],
                "disk /data btrfs subvol=@d; files data 5; mount /dev/vdb1 /data btrfs \
                 rw,subvolid=300,subvol=/@d; mount /dev/vdb1 /srv btrfs \
                 rw,subvolid=300,subvol=/@d",
                &[
                    "/srv was vdb1, on top of the btrfs on vda3, and /etc/fstab has the \
                     subvolume @srv there: the files that the backup has from /srv go into that; \
                     what was in @srv isn't in the backup",
                ],
            ),
            // A slash at the end says nothing.
            (
                &[("/srv/", "subvol=@srv", "subvolid=257,subvol=/@srv")],
                "files srv/ 5",
                &[],
            ),
        ]);
    }

    #[test]
    fn a_subvolume_shows_in_what_has_it_inside() {
        // autorewritten
        all_told(&[
            (
                &[SRV, ("/top", "subvol=/", "subvolid=5,subvol=/")],
                "mount tmpfs /top/@srv tmpfs rw; files top/@srv 5",
                &[
                    "the files that the backup has from /top/@srv were on tmpfs, and go into the \
                     subvolume @srv of the btrfs on vda3, which is there for the restore; @srv \
                     gets its files from /srv.  What the backup has from /srv goes into @srv \
                     too, so that the files are mixed there: of two with one name the one that \
                     comes later in the backup stays",
                    "the top level of the btrfs on vda3, at /top, has what is at / too: the \
                     backup has these files twice, and they are restored twice, to the same \
                     place",
                ],
            ),
            // It shows only in what is there for the restore.
            (
                &[SRV, ("/top", "subvol=/", "")],
                "files top/@srv 5",
                &[
                    "nothing of the btrfs on vda3 was mounted at /top, and /etc/fstab has the \
                     top level there: the files that the backup has from /top go into that; they \
                     were in the file system above, and what was in the top level isn't in the \
                     backup",
                    "the files that the backup has from /top/@srv were in a directory of the \
                     subvolume @r, and go into the subvolume @srv of the btrfs on vda3, which is \
                     there for the restore; @srv gets its files from /srv.  What the backup has \
                     from /srv goes into @srv too, so that the files are mixed there: of two \
                     with one name the one that comes later in the backup stays",
                ],
            ),
            // And only in what was there during the backup.
            (
                &[
                    ("/mnt/s", "subvol=@srv", ""),
                    ("/top", "", "subvolid=5,subvol=/"),
                ],
                "files top 0; files mnt/s 0; files top/@srv 5",
                &[
                    "vda3 (/mnt/s) gets a new, empty subvolume @srv; its own place, /mnt/s, was \
                     hidden during the backup by what was mounted at /, and what the backup has \
                     of it from /top/@srv becomes plain files there",
                    "vda3 (/top) is made, but its top level stays empty; it was mounted, but the \
                     backup has no files of it, and nothing shows whether there were any",
                ],
            ),
            (
                &[("/mnt/s", "subvol=@r/srv", "")],
                "files srv 4",
                &[
                    "nothing of the btrfs on vda3 was mounted at /mnt/s, and /etc/fstab has the \
                     subvolume @r/srv there: the files that the backup has from /mnt/s go into \
                     that; they were in the file system above, and @r/srv gets its files from \
                     /srv.  What the backup has from /srv goes into @r/srv too, so that the \
                     files are mixed there: of two with one name the one that comes later in the \
                     backup stays",
                ],
            ),
            (
                &[("/srv", "subvol=@srv", "subvolid=259,subvol=/@r/srv")],
                "",
                &[
                    "/srv was the subvolume @r/srv of the btrfs on vda3, and /etc/fstab has the \
                     subvolume @srv there: the files that the backup has from /srv go into that; \
                     what was in @srv isn't in the backup, and @r/srv doesn't get its files back",
                ],
            ),
            // In a second btrfs.
            (
                &[SRV],
                "disk /data btrfs subvol=/; fstab /dev/vdb1 /mnt/d btrfs subvol=@d; files data \
                 5; files data/@d 5; files mnt/d 0; mount /dev/vdb1 /data btrfs \
                 rw,subvolid=5,subvol=/",
                &[],
            ),
        ]);
    }

    #[test]
    fn the_files_go_into_what_load_mounts() {
        // autorewritten
        all_told(&[
            // By hand.
            (&[HAND], "", &[]),
            (&[("/mnt/x/", "", HAND.2)], "files mnt/x/ 3", &[]),
            // Into another file system.
            (
                &[("/home", "subvol=@h", "")],
                "disk /mnt/h ext4 nofail; files mnt/h 7; mount /dev/vda3 /mnt/h btrfs rw,subvol=/@h",
                &[
                    "nothing of the btrfs on vda3 was mounted at /home, and /etc/fstab has the \
                     subvolume @h there: the files that the backup has from /home go into that; \
                     they were in the file system above, and @h has its files in the backup from \
                     /mnt/h, and they go into another file system",
                ],
            ),
            // The mountlist has a btrfs at a place where `load` doesn't mount it again.
            (
                &[],
                "disk /mnt/z btrfs; files mnt/z 3; files mnt/a 3; mount /dev/vdb1 /mnt/z btrfs \
                 rw,subvolid=300,subvol=/@t; mount /dev/vdb1 /mnt/a btrfs \
                 rw,subvolid=300,subvol=/@t",
                &[
                    "mounted in a second place too: /dev/vdb1 at /mnt/z.  What the backup has from \
                     there becomes files of their own",
                ],
            ),
            // A line of fstab that wasn't mounted: left out where something was mounted by hand.
            (
                &[("/mnt/s", "subvol=@r/srv", "")],
                "disk /srv ext4 noauto; files srv 4; files mnt/s 0",
                &[
                    "vda3 (/mnt/s) gets a new, empty subvolume @r/srv; its own place, /mnt/s, \
                     was hidden during the backup by what was mounted at /, and what the backup \
                     has of it from /srv becomes plain files there",
                ],
            ),
            (
                &[("/mnt/s", "subvol=@r/srv", ""), HAND],
                "disk /srv ext4 noauto; files srv 4; files mnt/s 0",
                &[],
            ),
            (
                &[("/mnt/s", "subvol=@r/srv", ""), HAND],
                "disk /srv ext4 nofail; files srv 4; files mnt/s 0",
                &[
                    "vda3 (/mnt/s) gets a new, empty subvolume @r/srv; its own place, /mnt/s, \
                     was hidden during the backup by what was mounted at /, and what the backup \
                     has of it from /srv becomes plain files there",
                ],
            ),
            (
                &[("/srv", "noauto,subvol=@srv", "")],
                "",
                &[
                    "nothing of the btrfs on vda3 was mounted at /srv, and /etc/fstab has the \
                     subvolume @srv there: the files that the backup has from /srv go into that; \
                     they were in the file system above, and what was in @srv isn't in the \
                     backup",
                ],
            ),
            (
                &[("/srv", "noauto,subvol=@srv", ""), HAND],
                "",
                &[
                    "vda3 (/srv) gets a new, empty subvolume @srv; it wasn't mounted during the \
                     backup, so the backup has nothing of it",
                ],
            ),
        ]);
    }
}
