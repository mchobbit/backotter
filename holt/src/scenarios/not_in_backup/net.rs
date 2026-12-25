//! The last look at a plan (load/landing.rs), over random mounts.  A model of
//! the files on each filesystem says what a backup has of whom, and, by the
//! plan's own commands, where a restore puts that.  Wherever a filesystem ends
//! up without files that the backup has of it, or with another's, a note is to
//! say so, and what the notes say is to be so.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// The files in a directory of a filesystem: of the root (`r`), of the disk sdk1
/// (`k`), sdl1 or sdm1, of the btrfs on sdn1 (`b`), of a memory filesystem (`t`)
/// or a share (`n`).
type Files = (char, String);

/// The filesystems with a disk of their own, and those disks.
const DISKS: [(char, &str); 5] = [
    ('r', "sda1"),
    ('k', "sdk1"),
    ('l', "sdl1"),
    ('m', "sdm1"),
    ('b', "sdn1"),
];
/// The btrfs's subvolumes.
const SUBVOLUMES: [&str; 4] = ["/@a", "/@b", "/@a/in", "/@h"];
const PLACES: [&str; 11] = [
    "/srv",
    "/srv/data",
    "/srv/data/deep",
    "/mnt/x",
    "/mnt/x/y",
    "/mnt/y",
    "/home",
    "/boot",
    "/boot/data",
    "/srv/k",
    "/var/lib/d",
];
/// Some that the boot stage needs as fstab has them, or that it may seem to.
const BOOTS: [&str; 8] = [
    "/boot",
    "/usr",
    "/boot/data",
    "/usr/local",
    "/var",
    "/mnt/x",
    "/mnt/x/y",
    "/mnt/y",
];
/// Directories that there may be in any other.
const BELOW: [&str; 11] = [
    "@a", "@b", "@a/in", "in", "@h", "sub", "data", "deep", "k", "x", "y",
];

fn device(fs: char) -> Option<&'static str> {
    DISKS.iter().find(|(x, _)| *x == fs).map(|(_, d)| *d)
}

/// The subvolume of the btrfs that DIR is in.
fn subvolume(dir: &str) -> &'static str {
    let its = SUBVOLUMES.into_iter().filter(|s| is_under(dir, s));
    its.max_by_key(|s| s.len()).unwrap_or("/")
}

/// The path REST below DIR.
fn join(dir: &str, rest: &str) -> String {
    match (dir.trim_end_matches('/'), rest.trim_matches('/')) {
        ("", "") => "/".into(),
        (dir, "") => dir.into(),
        (dir, rest) => format!("{dir}/{rest}"),
    }
}

/// The path P from DIR on.
fn from<'a>(p: &'a str, dir: &str) -> &'a str {
    &p[dir.trim_end_matches('/').len()..]
}

fn is_under(p: &str, dir: &str) -> bool {
    dir == "/" || p == dir || p.starts_with(&format!("{dir}/"))
}

/// `/` and each directory down to P.
fn down(p: &str) -> Vec<&str> {
    let ends = p.match_indices('/').map(|(i, _)| i).filter(|i| *i > 0);
    let mut all: Vec<&str> = std::iter::once("/").chain(ends.map(|i| &p[..i])).collect();
    all.extend((p != "/").then_some(p));
    all
}

struct Mount {
    id: u32,
    parent: u32,
    /// What it shows.
    files: Files,
    at: String,
}

impl Mount {
    /// What it has at the path P.
    fn files_at(&self, p: &str) -> Files {
        (self.files.0, join(&self.files.1, from(p, &self.at)))
    }

    /// Whether it is a share's, or only of a directory: of such a one the dump
    /// may not say that it was hidden.
    fn is_no_disks(&self) -> bool {
        let (fs, dir) = &self.files;
        let top = if *fs == 'b' { subvolume(dir) } else { "/" };
        *fs == 'n' || dir != top
    }
}

/// A mount table: the root's mount first.
struct Table(Vec<Mount>);

impl Table {
    fn new() -> Self {
        Self(vec![Mount {
            id: 22,
            parent: 1,
            files: ('r', "/".into()),
            at: "/".into(),
        }])
    }

    /// The mount that is seen at P.
    fn top(&self, p: &str) -> &Mount {
        let mut on = &self.0[0];
        for dir in down(p) {
            let over = |on: &Mount| {
                let mut all = self.0.iter();
                all.find(|m| m.parent == on.id && m.at == dir && m.id != on.id)
            };
            while let Some(m) = over(on) {
                on = m;
            }
        }
        on
    }

    /// Those that are seen at their places.
    fn seen(&self) -> impl Iterator<Item = &Mount> {
        self.0.iter().filter(|m| self.top(&m.at).id == m.id)
    }

    /// M, and what it is mounted on.
    fn under<'t>(&'t self, m: &'t Mount) -> Vec<&'t Mount> {
        let mut out = vec![m];
        while let Some(on) = self.0.iter().find(|x| x.id == out[out.len() - 1].parent) {
            out.push(on);
        }
        out
    }

    fn mount(&mut self, files: Files, at: &str) {
        let parent = self.top(at).id;
        let id = 1 + self.0.iter().map(|m| m.id).max().unwrap();
        let at = at.to_string();
        self.0.push(Mount {
            id,
            parent,
            files,
            at,
        });
    }

    /// What `mount --move` makes of it, with all that is mounted below AT.
    fn shift(&mut self, at: &str, to: &str) {
        let (id, under) = (self.top(at).id, self.top(to).id);
        let mut all = vec![id];
        // (What was mounted on one that was moved there may come before it.)
        while let Some(m) = self.0.iter().find(|m| {
            let is_in = |id: u32| all.contains(&id);
            is_in(m.parent) && !is_in(m.id)
        }) {
            all.push(m.id);
        }
        if self.top(at).at != at || all.contains(&under) || all.contains(&22) {
            return;
        }
        for m in self.0.iter_mut().filter(|m| all.contains(&m.id)) {
            m.at = join(to, from(&m.at, at));
            if m.id == id {
                m.parent = under;
            }
        }
    }

    /// Whether each was mounted where it is, one after the other: none was moved.
    fn is_in_order(&self) -> bool {
        let mut out = Self::new();
        for m in &self.0[1..] {
            out.mount(m.files.clone(), &m.at);
        }
        let parents = |t: &Self| t.0.iter().map(|m| m.parent).collect::<Vec<u32>>();
        parents(&out) == parents(self)
    }

    /// Its mounts but the root's, as /proc/self/mountinfo has them.
    fn mountinfo(&self) -> String {
        let mut out = String::new();
        for m in &self.0[1..] {
            let (fs, dir) = &m.files;
            let (number, rest) = match fs {
                'r' => ("8:1", "ext4 /dev/sda1 rw".to_string()),
                'k' => ("8:161", "ext4 /dev/sdk1 rw".to_string()),
                'l' => ("8:177", "ext4 /dev/sdl1 rw".to_string()),
                'm' => ("8:193", "ext4 /dev/sdm1 rw".to_string()),
                't' => ("0:55", "tmpfs tmpfs rw".to_string()),
                'n' => ("0:56", "nfs4 nas:/export/srv rw".to_string()),
                _ => {
                    let subvol = subvolume(dir);
                    let i = SUBVOLUMES.iter().position(|s| *s == subvol);
                    let id = i.map_or(5, |i| 256 + i);
                    let rest = format!("btrfs /dev/sdn1 rw,subvolid={id},subvol={subvol}");
                    ("0:33", rest)
                }
            };
            let (id, parent, at) = (m.id, m.parent, &m.at);
            let _ = writeln!(out, "{id} {parent} {number} {dir} {at} rw - {rest}");
        }
        out
    }
}

/// Numbers of a sequence that is the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        let next = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = next.wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % n
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

/// A line of fstab: its text, what it mounts, and where.
struct Line {
    text: String,
    files: Files,
    at: &'static str,
}

/// Some lines of fstab, at some of PLACES.
fn lines(any: &mut Random, places: &[&'static str]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for _ in 0..any.below(5) {
        let at = any.of(places);
        let fs = any.of(&['k', 'k', 'l', 'l', 'm', 'b', 'b', 't', 'n']);
        let options = any.of(&["defaults", "defaults", "defaults", "nofail", "noauto"]);
        let subvol = any.of(&["/", "/@a", "/@b", "/@h"]);
        let (text, dir) = match fs {
            'k' => (fstab_line(0x66, at), "/"),
            'l' => (fstab_line(0x44, at), "/"),
            'm' => (fstab_line(0x55, at), "/"),
            'b' => {
                let line = format!("/dev/sdn1 {at} btrfs defaults,subvol={subvol} 0 0\n");
                (line, subvol)
            }
            't' => (format!("tmpfs {at} tmpfs defaults 0 0\n"), "/"),
            _ => (format!("nas:/export/srv {at} nfs4 defaults 0 0\n"), "/"),
        };
        if out.iter().all(|l| l.at != at) {
            out.push(Line {
                text: text.replacen("defaults", options, 1),
                files: (fs, dir.into()),
                at,
            });
        }
    }
    out.sort_by_key(|l| l.at.len());
    out
}

/// A system's fstab, and its mounts: it has mounted most of those lines, and its
/// user has mounted, bound and moved more.
fn state(any: &mut Random) -> (Vec<Line>, Table) {
    let few = match any.below(10) {
        0 | 1 => &PLACES[..],
        2 | 3 => &BOOTS[..],
        _ => &PLACES[..7],
    };
    let lines = lines(any, few);
    let mut table = Table::new();
    for l in &lines {
        if !l.text.contains("noauto") && any.below(8) != 0 {
            table.mount(l.files.clone(), l.at);
        }
    }
    for _ in 0..=any.below(5) {
        let (at, to) = (any.of(few), any.of(few));
        match any.below(8) {
            0..=4 => {
                let fs = any.of(&['k', 'l', 'm', 'k', 'l', 'm', 't', 'n', 'b', 'b']);
                let dir = any.of(&["/", "/", "/@a", "/@b", "/@a/in", "/@h"]);
                let dir = if fs == 'b' { dir } else { "/" };
                table.mount((fs, dir.into()), at);
            }
            5 | 6 => {
                let at = join(at, any.of(&["", "", "sub"]));
                table.mount(table.top(&at).files_at(&at), to);
            }
            _ => table.shift(at, to),
        }
    }
    (lines, table)
}

/// The machine: the root's disk, sdk, sdl, sdm, and the btrfs's, sdn.
pub(super) fn machine() -> Tree {
    let t = two_disks();
    // (The btrfs has the UUID that sdk1 had.)
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x66, "first")));
    data_disk(&t, "sdm", (8, 192), &mbr_disk(&ext4(0x55, "third")));
    data_disk(&t, "sdn", (8, 208), &mbr_disk(&btrfs_of(100, 1 << 20)));
    t
}

/// The btrfs's subvolumes, asked for wherever WAS shows it.
fn subvolumes(was: &Table) -> FakeRunner {
    let mut list = String::new();
    for (i, p) in SUBVOLUMES.iter().enumerate() {
        let (parent, path) = match p.rsplit_once('/') {
            Some(("", path)) => (5, path.to_string()),
            _ => (256, format!("<FS_TREE>{p}")),
        };
        let id = 256 + i;
        let _ = writeln!(
            list,
            "ID {id} gen 99 parent {parent} top level {parent} parent_uuid - uuid 6c8a1b2c-0000-4000-8000-00000000000{i} path {path}"
        );
    }
    let places: BTreeSet<&str> = was.0.iter().map(|m| m.at.as_str()).collect();
    let mut places: Vec<&str> = places.into_iter().collect();
    places.retain(|p| was.top(p).files.0 == 'b');
    places.into_iter().fold(FakeRunner::default(), |r, p| {
        r.with(&format!("btrfs subvolume list -a -p -u -q {p}"), &list)
    })
}

/// What a backup has: the files that were seen at its sources, each without what
/// was mounted below it.
struct Backup<'t> {
    was: &'t Table,
    sources: BTreeSet<String>,
    /// Where the dump has a memory filesystem that was over files.
    over: BTreeSet<String>,
    /// The dump records of no mount what hid it, or that nothing did.
    is_older: bool,
}

impl<'t> Backup<'t> {
    fn of(v: &Value, was: &'t Table) -> Self {
        let sources = v.arr_at(&["storage", "backup_sources"]).iter();
        let sources = sources.filter_map(|s| s.get_str("from"));
        Self {
            was,
            sources: sources.map(str::to_string).collect(),
            over: crate::covered::places_over(v)
                .into_iter()
                .map(|o| o.at)
                .collect(),
            is_older: crate::covered::is_older(v),
        }
    }

    /// The mount that it has the files at P of.
    fn source(&self, p: &str) -> &'t Mount {
        let all = down(p);
        let mut all = all.iter().rev();
        self.was
            .top(all.find(|d| self.sources.contains(**d)).unwrap())
    }

    /// Whether load can't count on what was seen at P: in such a dump, another was
    /// mounted later over a directory above that mount.
    fn is_unsure(&self, p: &str) -> bool {
        let on = self.source(p);
        let is_over = |m: &Mount| m.id > on.id && m.at != on.at && is_under(&on.at, &m.at);
        self.is_older && self.was.0.iter().any(is_over)
    }

    /// Whether it has nothing at P: a mount is there, or above, that is no source,
    /// and load knows of that.
    fn is_unread(&self, p: &str) -> bool {
        let source = self.source(p);
        let over = self.was.under(self.was.top(p)).into_iter();
        let mut over = over.take_while(|m| m.id != source.id);
        over.any(|m| m.files.0 != 't' || self.hides(m) || self.over.contains(&m.at))
    }

    /// Whether T, a memory filesystem's mount, which has no line in the dump,
    /// hides another, whose line says so.
    fn hides(&self, t: &Mount) -> bool {
        let is_under_it = |m: &Mount| {
            let on = self.was.under(m).into_iter();
            let mut beside = on.filter(|x| x.id != t.id && x.parent == t.parent);
            t.parent == m.id && t.at == m.at || beside.any(|x| is_under(&x.at, &t.at))
        };
        let hidden = self.was.0.iter();
        let mut hidden = hidden.filter(|m| self.was.top(&m.at).id != m.id);
        hidden.any(is_under_it)
    }

    /// The files to look for, those at the places and in some directories below
    /// them, and all the paths that have them.
    fn to_look_at(&self) -> (BTreeSet<Files>, BTreeSet<String>) {
        let mounts = &self.was.0;
        let places = PLACES.into_iter().chain(BOOTS);
        let places = places.chain(mounts.iter().map(|m| &m.at[..]));
        let mut out = BTreeSet::new();
        for p in places.flat_map(down) {
            out.insert(p.to_string());
            out.extend(BELOW.map(|sub| join(p, sub)));
        }
        let mut files: BTreeSet<Files> = BTreeSet::new();
        for p in &out {
            files.insert(self.source(p).files_at(p));
            let over = mounts.iter().filter(|m| is_under(p, &m.at));
            files.extend(over.map(|m| m.files_at(p)));
        }
        for (fs, dir) in &files {
            for m in mounts
                .iter()
                .filter(|m| m.files.0 == *fs && is_under(dir, &m.files.1))
            {
                out.insert(join(&m.at, from(dir, &m.files.1)));
            }
        }
        (files, out)
    }

    /// The directories that the system itself mounts something on, by LINES or
    /// where that is done by hand: as a rule there is nothing in them.
    fn points(&self, lines: &[Line]) -> BTreeSet<Files> {
        let by_hand = self.was.seen().map(|m| &m.at[..]);
        let by_hand = by_hand.filter(|at| at.starts_with("/mnt/"));
        let mut out = BTreeSet::new();
        for p in lines.iter().map(|l| l.at).chain(by_hand) {
            out.insert(('r', p.to_string()));
            for l in lines.iter().filter(|l| l.at != p && is_under(p, l.at)) {
                out.insert((l.files.0, join(&l.files.1, from(p, l.at))));
                // (Of a share another directory may be mounted there.)
                let there = self.was.top(l.at);
                if l.files.0 == 'n' && there.files.0 == 'n' && there.at == l.at {
                    out.insert(there.files_at(p));
                }
            }
        }
        // (One that is mounted elsewhere as well is more than that.)
        for m in self.was.seen().filter(|m| self.sources.contains(&m.at)) {
            out.remove(&m.files);
        }
        out
    }
}

/// What the restore of plan B of dump V mounts, as a table.
fn restored(v: &Value, b: &Built) -> Table {
    // (`planned` gives sdq to the first disk that is used, sdr to the next.)
    let layout = Layout::from_json(v.clone()).unwrap();
    let used = layout.disks.iter().filter(|d| d.used);
    let used: Vec<String> = used.map(|d| format!("{}1", d.name)).collect();
    let mut out = Table::new();
    for c in b.stage(Stage::Mount) {
        let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        let ["mount", .., on, at] = argv[..] else {
            continue;
        };
        let at = at.strip_prefix("/mnt/bko-target").unwrap();
        let its = &used[usize::from(on.as_bytes()[7] - b'q')];
        let (fs, _) = DISKS.iter().find(|(_, d)| d == its).unwrap();
        let mut options = argv.iter().flat_map(|a| a.split(','));
        let subvol = options.find_map(|o| o.strip_prefix("subvol="));
        if !at.is_empty() {
            out.mount((*fs, join("/", subvol.unwrap_or_default())), at);
        }
    }
    out
}

/// What the restore of plan B lets through and leaves out, but for the backup
/// tool's own files, of a backup that has files wherever the plan asks.
pub(super) fn globs(b: &Built) -> Vec<String> {
    globs_by(b, "echo f")
}

/// The same of a backup of which SCRIPT gives the names of the files that the
/// archiver lists.
fn globs_by(b: &Built, script: &str) -> Vec<String> {
    use crate::load::commands::tests::fakes;
    use crate::load::secondview::tests::asked;
    let stage = b.stage(Stage::Restore);
    let is_ask = |c: &&Cmd| c.argv.get(2).is_some_and(|s| s.contains("/restore.ls "));
    let asks: Vec<&Cmd> = stage.iter().filter(is_ask).collect();
    let mut out = Vec::new();
    for c in stage {
        let file = c.write.as_ref().filter(|w| w.ends_with("restore.globs"));
        let mut lines = file.and(c.stdin.clone()).unwrap_or_default();
        if file.is_some() && !asks.is_empty() {
            let t = crate::testutil::TempDir::new("asked-globs");
            let long = r#"case " $* " in *" --long "*) sed 's/.*/-rw 0 0 "&" /';; *) cat;; esac"#;
            let script =
                format!("out=$({script}) || exit 1\n[ -z \"$out\" ] || echo \"$out\" | {long}");
            let bin = fakes(t.path(), &[("rustic-bko", script)]);
            let (now, last) = asked(t.path(), &lines, &asks, &bin);
            assert!(last.status.success(), "{last:?}");
            lines = now;
        }
        out.extend(lines.lines().map(str::to_string));
        let its = c.argv.windows(2).filter(|a| a[0] == "--glob");
        out.extend(its.map(|a| a[1].clone()));
    }
    out.retain(|g| !g.contains("/.bko-holt"));
    out
}

/// Whether GLOBS leave P out: the last that has it says so.
fn is_out(globs: &[String], p: &str) -> bool {
    let mut out = false;
    for g in globs {
        let (not, dir) = g.strip_prefix('!').map_or((false, &g[..]), |g| (true, g));
        let dir = dir.strip_suffix("/**");
        if dir.is_some_and(|dir| is_under(p, dir)) {
            out = not;
        }
    }
    out
}

/// What the model says of a place of the backup.
struct Place {
    /// Whose files it has there, and what the source that it has them of shows.
    files: Files,
    source: Files,
    /// Where the restore puts them, and what it mounts there; None: nowhere.
    onto: Option<(Files, Files)>,
    is_unsure: bool,
    /// They are a share's, and go into the directory that it was mounted on.
    is_share: bool,
}

impl Place {
    fn is_back(&self) -> bool {
        self.onto.as_ref().is_some_and(|(to, _)| *to == self.files)
    }
}

/// A state and its plan.
struct Case {
    /// The files that are looked for.
    files: BTreeSet<Files>,
    places: BTreeMap<String, Place>,
    /// The directories that the system itself mounts something on.
    points: BTreeSet<Files>,
    notes: Vec<String>,
}

impl Case {
    fn new(lines: &[Line], was: &Table, v: &Value, b: &Built) -> Self {
        let (globs, is) = (globs(b), restored(v, b));
        let backup = Backup::of(v, was);
        let place = |p: String| {
            let source = backup.source(&p);
            let on = (!is_out(&globs, &p)).then(|| is.top(&p));
            let onto = on.map(|on| (on.files_at(&p), on.files.clone()));
            let (seen, to) = (was.top(&p), on.map(|on| on.files_at(&p)));
            // (Not through a disk that hid others there; and the root's own is as
            // good.  The dump has no memory filesystem.)
            let mut below = was.under(seen).into_iter().filter(|m| m.at != seen.at);
            let below = below.find(|m| !m.is_no_disks() && m.files.0 != 't');
            let is_there = |(fs, dir): &Files| {
                *fs == 'r' || below.is_some_and(|m| m.files_at(&p) == (*fs, dir.clone()))
            };
            let place = Place {
                files: source.files_at(&p),
                source: source.files.clone(),
                onto,
                is_unsure: backup.is_unsure(&p),
                is_share: device(source.files.0).is_none() && to.as_ref().is_some_and(is_there),
            };
            (p, place)
        };
        let (files, mut paths) = backup.to_look_at();
        paths.retain(|p| !backup.is_unread(p));
        Self {
            files,
            places: paths.into_iter().map(place).collect(),
            points: backup.points(lines),
            notes: b.notes.clone(),
        }
    }

    /// Whether the system itself mounts something on that directory, or above.
    fn is_point(&self, (fs, dir): &Files) -> bool {
        let mut all = self.points.iter();
        all.any(|(x, point)| x == fs && is_under(dir, point))
    }

    /// The files of disks that come back at none of their places, with those.
    fn lost(&self) -> BTreeMap<&Files, Vec<&String>> {
        let mut all: BTreeMap<&Files, Vec<&String>> = BTreeMap::new();
        for (p, x) in &self.places {
            if device(x.files.0).is_some() && self.files.contains(&x.files) {
                all.entry(&x.files).or_default().push(p);
            }
        }
        all.retain(|_, places| !places.iter().any(|p| self.places[*p].is_back()));
        all
    }

    /// The places whose files go onto a filesystem that isn't theirs (of the
    /// btrfs, onto another subvolume), and that filesystem.
    fn mixed(&self) -> impl Iterator<Item = (&str, char)> {
        let own = |(fs, dir): &Files| (*fs, if *fs == 'b' { subvolume(dir) } else { "" });
        self.places.iter().filter_map(move |(p, x)| {
            let (_, on) = x.onto.as_ref()?;
            let is_one = own(&x.source) != own(on) && !self.is_point(&x.files);
            // (A mount of the whole btrfs shows them in their own subvolume.)
            (is_one && !x.is_back() && !x.is_share).then_some((&p[..], on.0))
        })
    }

    /// Whether a WARNING names FS, and P or a directory above it.
    fn is_warned(&self, fs: char, p: &str) -> bool {
        let device = device(fs).unwrap_or("?");
        let start = format!("{device}: WARNING: ");
        self.notes.iter().filter(|n| names_over(n, p)).any(|n| {
            let is_empty =
                n.contains(" is made again empty: ") && n.contains(&format!(" on {device}"));
            let is_out = n.starts_with("WARNING: ") && n.contains(&format!("/dev/{device} "));
            n.starts_with(&start) || is_empty || is_out
        })
    }

    /// What no note says: of the files that are lost, a WARNING is to; of those
    /// that go onto another's, any that names it.
    fn unsaid(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (f, places) in self.lost() {
            let is_known = |p: &&String| self.places[*p].is_unsure || self.is_warned(f.0, p);
            if !self.is_point(f) && !places.iter().any(is_known) {
                out.push(format!("{f:?}, at {places:?} in the backup, aren't back"));
            }
        }
        for (p, on) in self.mixed() {
            let (x, on) = (&self.places[p], device(on).unwrap());
            let is_said =
                |n: &&String| names_over(n, p) && (n.contains(on) || n.contains(" below it"));
            let is_warned = on == "sda1" && self.is_warned(x.files.0, p);
            if !x.is_unsure && !is_warned && !self.notes.iter().any(|n| is_said(&n)) {
                out.push(format!("{:?}, at {p} in the backup, go onto {on}", x.files));
            }
        }
        out
    }

    /// The filesystems that were hidden at a place, but seen whole at another, and
    /// that don't get their own files back, or get what was seen where they were
    /// hidden.  Not one that was seen only where the restore needs another disk of
    /// fstab's (LINES) for the boot.
    fn not_as_it_was(&self, lines: &[Line], was: &Table) -> Vec<String> {
        let is_whole = |(fs, dir): &Files| {
            device(*fs).is_some() && dir == if *fs == 'b' { subvolume(dir) } else { "/" }
        };
        let is_taken = |at: &str, files: &Files| {
            let is_boots = is_under(at, "/boot") || at == "/usr";
            let mut there = lines.iter().filter(|l| l.at == at);
            is_boots && there.any(|l| device(l.files.0).is_some() && l.files != *files)
        };
        let mut out = Vec::new();
        for m in was.0[1..].iter().filter(|m| is_whole(&m.files)) {
            let (files, at) = (&m.files, &m.at);
            let mut read = was.seen().filter(|x| x.files == *files);
            if was.top(at).files == *files || !read.any(|x| !is_taken(&x.at, files)) {
                continue;
            }
            if !self
                .places
                .values()
                .any(|x| x.files == *files && x.is_back())
            {
                out.push(format!("{files:?}, hidden at {at}, isn't back"));
            }
            let mut there = self.places.iter().filter(|(p, _)| is_under(p, at));
            let gets = there.find(|(p, x)| {
                let its = (files.0, join(&files.1, from(p, at)));
                x.source != *files && x.onto == Some((its, files.clone()))
            });
            if let Some((p, x)) = gets {
                out.push(format!(
                    "{files:?}, hidden at {at}, gets {:?}, seen at {p}",
                    x.files
                ));
            }
        }
        out
    }

    /// The disks of LINES that get what the backup has at their places from what is
    /// below, as nothing was mounted there: not where the boot may need them.
    fn on_the_wrong_disk(&self, lines: &[Line], was: &Table) -> Vec<String> {
        let is_boots = |at: &str| is_under(at, "/boot") || is_under(at, "/usr");
        let is_free = |l: &&Line| was.0.iter().all(|m| m.at != l.at) && !is_boots(l.at);
        let mut out = Vec::new();
        for l in lines.iter().filter(is_free) {
            for (p, x) in self.places.iter().filter(|(p, _)| is_under(p, l.at)) {
                let gets = x.onto.as_ref().is_some_and(|(_, on)| *on == l.files);
                if gets && x.source != l.files && !x.is_back() {
                    out.push(format!("{:?} gets {:?}, seen at {p}", l.files, x.files));
                }
            }
        }
        out
    }

    /// What the notes say that isn't so.
    fn untrue(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, n) in self.notes.iter().enumerate() {
            if self.notes[..i].contains(n) {
                out.push(format!("said twice: {n}"));
            }
            if let Some(why) = self.is_untrue(n) {
                out.push(format!("{why}: {n}"));
            }
        }
        out
    }

    /// Why NOTE isn't true; None: nothing speaks against it.
    fn is_untrue(&self, note: &str) -> Option<String> {
        let of = DISKS
            .iter()
            .find(|(_, d)| note.starts_with(&format!("{d}: ")));
        let of = of.map(|(fs, _)| *fs);
        let is_back = |p: &str| self.places.get(p).is_none_or(Place::is_back);
        let places = self.places.iter();
        if note.contains(" made anew, EMPTY") {
            let subvol = between(note, "subvolume ", " of its").map(|s| format!("/{s}"));
            let is_its = |(fs, dir): &Files| {
                Some(*fs) == of && subvol.as_ref().is_none_or(|s| s == subvolume(dir))
            };
            let mut filled = places.clone().filter(|(_, x)| {
                let is_there = x.onto.as_ref().is_some_and(|(to, _)| is_its(to));
                is_there && !x.is_unsure && !self.is_point(&x.files)
            });
            if let Some((p, _)) = filled.next() {
                return Some(format!("what the backup has at {p} goes there"));
            }
        }
        let at = between(note, " was mounted at ", " when backed up, though fstab");
        let at = at.filter(|_| note.contains(" so that its files go back on it"));
        let at = at.or(between(note, "its files are restored at ", " only,"));
        if let Some(p) = at.filter(|p| !is_back(p)) {
            return Some(format!("not at {p}"));
        }
        let itself = between(note, "; the backup's ", " itself (");
        if let Some(x) = itself.and_then(|p| self.places.get(p)) {
            let onto = x.onto.as_ref().and_then(|(to, _)| device(to.0));
            let end = onto.map_or("filesystem's root".to_string(), |d| format!(" on {d}"));
            if !note.ends_with(&end) {
                return Some(format!("the files in it go onto {onto:?}"));
            }
        }
        let (astray, mixed) = (
            "is made anew, but what the ",
            "gets files that aren't its own",
        );
        let (_, has) = note.split_once("what the backup has ")?;
        for part in has.split("under ").skip(1) {
            let p = part.split([' ', ',', ';']).next().unwrap();
            let says = |what: &str| part.split(';').next().unwrap().contains(what);
            let x = self.places.get(p)?;
            let onto = x.onto.as_ref().map(|(to, _)| to.0);
            let is_so = if note.contains(astray) {
                let mut lost = self.lost().into_iter().filter(|(f, _)| Some(f.0) == of);
                lost.any(|(_, places)| places.iter().any(|at| is_under(at, p)))
            } else if note.contains(mixed) {
                self.mixed()
                    .any(|(at, on)| Some(on) == of && is_under(at, p))
            } else {
                true
            };
            if !is_so
                || says("goes back onto") && !x.is_back()
                || says("left out of the restore") && onto.is_some()
                || says("goes into the directory there") && onto != Some('r')
            {
                return Some(format!("what the backup has at {p} goes onto {onto:?}"));
            }
        }
        None
    }
}

/// Whether NOTE names a path that P is at or below.
fn names_over(note: &str, p: &str) -> bool {
    let mut words = note.split([' ', ',', ';', ':', ')']);
    words.any(|w| w.starts_with('/') && !w.starts_with("/dev/") && is_under(p, w))
}

/// What is between A and B in NOTE.
fn between<'n>(note: &'n str, a: &str, b: &str) -> Option<&'n str> {
    let (_, rest) = note.split_once(a)?;
    Some(rest.split_once(b)?.0)
}

/// The dump of T (`machine`) with FSTAB for the lines after the root's, and the
/// mounts WAS.
fn dump_of(t: &Tree, fstab: &str, was: &Table) -> Value {
    let root = format!("UUID={} / ext4 errors=remount-ro 0 1\n", uuid(0x11));
    let mounts = "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n";
    t.file("/etc/fstab", root + fstab);
    t.file(
        "/proc/self/mountinfo",
        mounts.to_string() + &was.mountinfo(),
    );
    let mut v = dump(t, subvolumes(was), &[]);
    // (On Linux the dump has the size of the build host's disk for each mount
    // whose directory T has.)
    for_mounts(&mut v, |e| {
        e.retain(|(k, _)| k != "size_bytes" && k != "used_bytes");
    });
    v
}

/// Does F to each entry of V's `storage.mounts`.
fn for_mounts(v: &mut Value, f: impl Fn(&mut Vec<(String, Value)>)) {
    let Some(Value::Arr(all)) = v.at_mut(&["storage", "mounts"]) else {
        panic!("no mounts");
    };
    for e in all {
        if let Value::Obj(e) = e {
            f(e);
        }
    }
}

/// What to say of a state that has FAULTS.
fn shown(i: usize, faults: &[String], fstab: &str, was: &Table, b: &Built) -> String {
    let mounts = b.stage(Stage::Mount).iter().map(|c| c.argv.join(" "));
    let mounts: Vec<String> = mounts.filter(|c| c.starts_with("mount ")).collect();
    let (table, globs) = (was.mountinfo(), globs(b));
    format!(
        "state {i}: {faults:#?}\n{fstab}{table}{globs:?}\n{mounts:#?}\n{:#?}",
        b.notes
    )
}

/// `mount --move` puts one over what was mounted at that place later.  It is
/// what was seen there, so that it has its own files back from there if fstab's
/// place for it was hidden; the other is in no backup.  So it is where one of
/// its directories was under that other.
#[test]
fn one_that_was_moved_over_another_is_what_was_seen_there() {
    let t = machine();
    let fstab = fstab_line(0x66, "/srv");
    for (under, disk) in [
        (&[('m', "/")][..], "sdm1"),
        (&[('b', "/@a")], "sdn1"),
        (&[('k', "/sub"), ('b', "/@a")], "sdn1"),
    ] {
        let mut was = Table::new();
        for (fs, at) in [('k', "/srv"), ('l', "/srv"), ('k', "/mnt/y")] {
            was.mount((fs, "/".to_string()), at);
        }
        for (fs, dir) in under {
            was.mount((*fs, (*dir).to_string()), "/mnt/x");
        }
        was.shift("/mnt/y", "/mnt/x");
        let b = planned(&dump_of(&t, &fstab, &was));
        assert_eq!(places(&b)[1..], ["sds1 /srv", "sdr1 /mnt/x"], "{disk}");
        assert_eq!(whats(&hidden_notes(&b)), [("covered", disk)]);
        assert!(last_notes(&b).is_empty(), "{:#?}", b.notes);
    }
}

/// An older dump has only the order of its mounts, and their sizes, to tell which
/// of two was seen.  Where it has two such, the last look's notes say so.
#[test]
fn what_goes_by_an_older_dumps_order_says_so() {
    let t = machine();
    let fstab = [
        "tmpfs /mnt/y tmpfs defaults 0 0\n".to_string(),
        subvol_line("/@b", "/boot/srv"),
        fstab_line(0x66, "/home/data"),
    ];
    let mounts = [
        ('m', "/", "/opt"),
        ('m', "/", "/mnt/y"),
        ('b', "/", "/mnt/x"),
    ];
    let notes = |more: &[(char, &str, &str)], is_older: bool| {
        let v = dump_with(&t, &(fstab.concat(), &[&mounts[..], more].concat()));
        last_notes(&planned(&if is_older { unrecorded(&v) } else { v }))
    };
    let says = |older: &str| {
        [
            format!(
                "sdn1: WARNING: its btrfs \"old\" is made anew, but what the backup has of it under /mnt/x/@b (if anything) is left out of the restore{older}; to have that on it again, restore it there by hand afterwards"
            ),
            format!(
                "sda1: WARNING: its ext4 gets files that aren't its own: what the backup has under /mnt/y, of the ext4 \"third\" on sdm1, goes onto it{older}"
            ),
        ]
    };
    assert_eq!(notes(&[], true), says(""));
    let at_one = [('k', "/", "/boot/data"), ('l', "/", "/boot/data")];
    let below = [
        ('k', "/", "/home/data"),
        ('l', "/", "/home"),
        ('k', "/", "/boot/data"),
    ];
    for two in [&at_one[..], &below] {
        assert_eq!(notes(two, false), says(""), "{two:?}");
        assert_eq!(notes(two, true), says(AS_SHOWN), "{two:?}");
    }
}

/// Over random layouts: no filesystem ends up without files that the backup has
/// of it, or with another's, but a note says so, and no note says what isn't so.
/// One that was hidden, but seen at a second place, has its own files back.  And
/// where nothing was mounted at fstab's place for one, it gets no others' there.
#[test]
fn no_file_goes_elsewhere_in_silence() {
    let t = machine();
    let mut any = Random(1);
    let mut warned = 0;
    for i in 0..250 {
        let (lines, was) = state(&mut any);
        let fstab: String = lines.iter().map(|l| l.text.as_str()).collect();
        let v = dump_of(&t, &fstab, &was);
        let b = planned_with(&v, &["--repo", "/r"]);
        let case = Case::new(&lines, &was, &v, &b);
        let lost = case.not_as_it_was(&lines, &was);
        let wrong = case.on_the_wrong_disk(&lines, &was);
        let faults = [case.unsaid(), case.untrue(), lost, wrong].concat();
        assert!(faults.is_empty(), "{}", shown(i, &faults, &fstab, &was, &b));
        let is_astray = |n: &String| n.contains(" is made anew, but what the backup has of it ");
        warned += usize::from(b.notes.iter().any(is_astray));
        // The sizes of the filesystems, whatever they are, change none of it.
        if i % 5 == 1 {
            let sizes = [
                ("sdk1", 5),
                ("sdl1", 9_000_000),
                ("sdm1", 60),
                ("sdn1", 1),
                ("nfs4", 7),
            ];
            let of = |v: &Value| last_notes(&planned_with(v, &["--repo", "/r"]));
            assert_eq!(
                of(&sized(&v, &sizes)),
                of(&v),
                "{}",
                shown(i, &[], &fstab, &was, &b)
            );
        }
        // An older dump leaves some of that open, and shows no memory filesystem,
        // nor that one was moved.  What the last look says of the rest is so.
        if i % 5 == 0 && was.is_in_order() && was.0.iter().all(|m| m.files.0 != 't') {
            let v = unrecorded(&v);
            let b = planned_with(&v, &["--repo", "/r"]);
            let (last, mut faults) = (last_notes(&b), Case::new(&lines, &was, &v, &b).untrue());
            faults.retain(|f| last.iter().any(|n| f.contains(n)));
            assert!(faults.is_empty(), "{}", shown(i, &faults, &fstab, &was, &b));
        }
    }
    assert!(warned > 10, "{warned} states with files that go astray");
}

/// The same where every directory has files: under a memory filesystem too, which
/// the dump then has if another mount shows them.
#[test]
fn no_file_under_a_memory_filesystem_is_lost_in_silence() {
    let t = machine();
    let places = PLACES.into_iter().chain(BOOTS);
    for p in places.chain(["/srv/sub", "/mnt/x/sub", "/home/sub"]) {
        for below in BELOW {
            t.file(&join(&join(p, below), "f"), "");
        }
    }
    let mut any = Random(7);
    let mut under = 0;
    for i in 0..120 {
        let (lines, mut was) = state(&mut any);
        // More that is seen twice, and more over it.
        let whole = any.of(&['b', 'b', 'k', 'l']);
        was.mount((whole, "/".into()), any.of(&["/mnt/x", "/mnt/y"]));
        for _ in 0..2 {
            let at = join(any.of(&PLACES[..7]), any.of(&["data", "sub", "in"]));
            was.mount(('t', "/".into()), &at);
        }
        let fstab: String = lines.iter().map(|l| l.text.as_str()).collect();
        let v = dump_of(&t, &fstab, &was);
        let b = planned_with(&v, &["--repo", "/r"]);
        let case = Case::new(&lines, &was, &v, &b);
        let faults = [case.unsaid(), case.untrue()].concat();
        assert!(faults.is_empty(), "{}", shown(i, &faults, &fstab, &was, &b));
        under += usize::from(!crate::covered::places_over(&v).is_empty());
    }
    assert!(under > 10, "{under} states with files under such a one");
}

/// Files under a memory filesystem, or under an overlay of other directories, are
/// in the backup where the top level of their btrfs shows them, below the
/// subvolume that is left out there as it is mounted by itself.  They go back from
/// there, as those under a disk do.
#[test]
fn files_under_a_memory_filesystem_come_back() {
    const TMPFS: &str = "40 30 0:55 / /srv/data rw - tmpfs tmpfs rw\n";
    const OVER: &str = "0:58 / /srv/data rw - overlay overlay rw,lowerdir=";
    let a = "30 22 0:33 /@a /srv rw - btrfs /dev/sdn1 rw,subvolid=256,subvol=/@a\n";
    let top = "31 22 0:33 / /mnt/top rw - btrfs /dev/sdn1 rw,subvolid=5,subvol=/\n";
    let twice = TMPFS.to_string() + "41 40 0:57 / /srv/data rw - tmpfs tmpfs rw\n";
    let overlay = |dirs: &str| format!("40 30 {OVER}{dirs},workdir=/w\n");
    let disk = "42 40 8:161 / /srv/data/k rw - ext4 /dev/sdk1 rw\n";
    // (What is seen at the place itself isn't those files, or is them again.)
    let through = [
        "!/srv/data",
        "!/srv/data/**",
        "/mnt/top/@a/data",
        "/mnt/top/@a/data/**",
    ];
    let root = "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n";
    for (over, fstype) in [
        (TMPFS.to_string(), Some("tmpfs")),
        (twice, Some("tmpfs")),
        (TMPFS.to_string() + disk, Some("tmpfs")),
        (overlay("/a:/b,upperdir=/c"), Some("overlay")),
        // What is seen there may be those files.
        (overlay("/srv/data:/b"), None),
        (overlay("/a,upperdir=/srv/data/up"), None),
        // The automounter's: what it mounts there, a backup reads.
        (
            "40 30 0:59 / /srv/data rw - autofs systemd-1 rw\n".into(),
            None,
        ),
        (String::new(), None),
    ] {
        for (has_files, is_seen) in [(true, true), (false, true), (true, false)] {
            let t = machine();
            t.dir("/mnt/top/@a/data");
            if has_files {
                t.file("/mnt/top/@a/data/f", "");
            }
            let top = if is_seen { top } else { "" };
            t.file("/proc/self/mountinfo", format!("{root}{a}{top}{over}"));
            t.file(
                "/etc/fstab",
                format!(
                    "UUID={} / ext4 errors=remount-ro 0 1\n{}",
                    uuid(0x11),
                    subvol_line("/@a", "/srv")
                ),
            );
            let asked = Table(vec![Mount {
                id: 31,
                parent: 22,
                files: ('b', "/".into()),
                at: "/mnt/top".into(),
            }]);
            let v = dump(&t, subvolumes(&asked), &[]);
            let is = fstype.filter(|_| has_files && is_seen);
            let recorded = v.arr_at(&["storage", crate::covered::MOUNTED_OVER]).iter();
            let recorded: Vec<String> = recorded.map(Value::compact).collect();
            let one = is.map(|ty| {
                format!(
                    r#"{{"target":"/srv/data","source":"{ty}","fstype":"{ty}","seen_at":"/mnt/top/@a/data"}}"#
                )
            });
            assert_eq!(recorded, one.into_iter().collect::<Vec<_>>(), "{over}");
            let b = planned_with(&v, &["--repo", "/r"]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert!(last_notes(&b).is_empty(), "{:#?}", b.notes);
            let globs = globs(&b);
            let at = |g: &str| globs.iter().position(|x| x == g);
            assert_eq!(at("!/mnt/top/@a/**").is_some(), is_seen, "{globs:?}");
            for g in through {
                assert_eq!(at(g).is_some(), is.is_some(), "{over}{globs:?}");
            }
            assert!(is.is_none() || at(through[2]) > at("!/mnt/top/@a/**"));
            assert!(is.is_none() || globs[..3] == ["**", through[0], through[1]]);
            // Without that mount in the backup, what it has at the place is.
            let none = "case $* in *:/) ;; *) exit 1;; esac";
            let old = globs_by(&b, none);
            assert!(!old.contains(&through[0].into()), "{over}{old:?}");
            assert!(is.is_none() || old == [&globs[..1], &old[1..]].concat());
            assert_eq!(globs.len() > old.len(), is.is_some());
            assert!(old.iter().all(|g| globs.contains(g)), "{globs:?} {old:?}");
            // What was mounted below is restored.
            for g in ["/srv/data/k", "/srv/data/k/**"] {
                let is_below = is.is_some() && over.contains("/srv/data/k ");
                assert_eq!(at(g) > at("!/srv/data/**"), is_below, "{globs:?}");
            }
            let says = is.map(|ty| {
                let a = if ty == "overlay" { "an" } else { "a" };
                format!(
                    "{a} {ty} was mounted at /srv/data when the source was dumped, over a directory with files: if the backup has files at /mnt/top/@a/data, they are restored into it from there, and what the backup has at /srv/data itself is left out; if not, /srv/data comes back as the backup has it (the restore stage asks the backup, and says so)"
                )
            });
            let said = b
                .notes
                .iter()
                .filter(|n| n.contains(" over a directory with files: "));
            assert_eq!(said.collect::<Vec<_>>(), says.iter().collect::<Vec<_>>());
            // Nothing is mounted for the restore where it was.
            let made = places(&b);
            assert!(!made.iter().any(|p| p.ends_with(" /srv/data")), "{made:?}");
        }
    }
}

/// Of an ext4 that was mounted at two places the restore has only one.  Files that
/// the backup has at the other alone, as a memory filesystem was over them, don't
/// come back: a WARNING says so.
#[test]
fn files_under_a_memory_filesystem_that_dont_come_back_are_said() {
    let t = machine();
    t.file("/mnt/y/data/f", "");
    let mounts = [
        ('k', "/", "/srv"),
        ('k', "/", "/mnt/y"),
        ('t', "/", "/srv/data"),
    ];
    let b = plan_of(&t, &(fstab_line(0x66, "/srv"), &mounts));
    let text = format!(
        "{FIRST} is made anew, but what the backup has of it under /mnt/y/data (if anything) is left out of the restore (what it has at /srv/data goes into that directory instead: if nothing was mounted there in the tree that was backed up, those are the same files, and nothing is missing); to have that on it again, restore it there by hand afterwards"
    );
    assert_eq!(last_notes(&b), [text], "{:#?}", b.notes);
    // Nor where the btrfs that shows them comes back as an ext4, without its top
    // level's view: what is at the place itself does.
    let t = machine();
    reformat_tools(&t);
    t.file("/srv/k/@a/data/f", "");
    let mounts = [
        ('b', "/@a", "/srv"),
        ('b', "/", "/srv/k"),
        ('t', "/", "/srv/data"),
    ];
    let lines = subvol_line("/@a", "/srv") + &subvol_line("/", "/srv/k");
    let v = dump_with(&t, &(lines, &mounts));
    let b = planned_with(&reformatted(v, "/srv", "ext4"), &["--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let notes = last_notes(&b);
    let its = notes.iter().find(|n| n.contains(" under /srv/k/@a/data "));
    let says =
        " is left out of the restore (what it has at /srv/data goes into that directory instead: ";
    assert!(its.is_some_and(|n| n.contains(says)), "{:#?}", b.notes);
    assert!(!globs(&b).contains(&"!/srv/data".into()));
}

/// Of two mounts that show the files under a memory filesystem the restore takes
/// one, the first that the backup has files of: a link restored twice is an error.
#[test]
fn files_under_a_memory_filesystem_come_back_once() {
    let t = machine();
    t.file("/mnt/x/@a/data/f", "").file("/mnt/y/@a/data/f", "");
    let mounts = [
        ('b', "/@a", "/srv"),
        ('b', "/", "/mnt/x"),
        ('b', "/", "/mnt/y"),
        ('t', "/", "/srv/data"),
    ];
    let tops = subvol_line("/", "/mnt/x") + &subvol_line("/", "/mnt/y");
    let v = dump_with(&t, &(subvol_line("/@a", "/srv") + &tops, &mounts));
    let all = v.arr_at(&["storage", crate::covered::MOUNTED_OVER]);
    let from = all[0].get_str("seen_at").unwrap();
    let b = planned_with(&v, &["--repo", "/r"]);
    let views = ["/mnt/x/@a/data", "/mnt/y/@a/data"];
    let other = views.into_iter().find(|v| *v != from).unwrap();
    let only_y =
        "case $* in *:/) echo mnt;; *:/mnt) echo y;; *:/mnt/y/*) echo f;; *) exit 1;; esac";
    let only_x = &only_y.replace('y', "x");
    let scripts = [("echo f", from), (only_x, views[0]), (only_y, views[1])];
    for (script, one) in scripts {
        let globs = globs_by(&b, script);
        let is_there = |v: &&&str| !is_out(&globs, &format!("{v}/f"));
        let there: Vec<_> = views.iter().filter(is_there).collect();
        assert_eq!(there, [&one], "{script}: {globs:?}");
        assert!(is_out(&globs, "/srv/data/f") && !is_out(&globs, "/srv/f"));
    }
    // (With none, the first directory is all that may be there.)
    let globs = globs_by(&b, "case $* in *:/) echo etc;; *) exit 1;; esac");
    assert!(!is_out(&globs, "/srv/data/f") && is_out(&globs, &format!("{other}/f")));
    let says = format!(" at {from} or {other}, they are restored into it from one of these, ");
    assert!(b.notes.iter().any(|n| n.contains(&says)), "{:#?}", b.notes);
    // By hand it is as in a restore by load.
    let b = planned_with(&v, &[]);
    let asks = format!(
        "if the backup has files at {from}, or else at {other}, restore those into /srv/data, "
    );
    let is_it = |c: &Cmd| c.why.as_ref().is_some_and(|w| w.contains(&asks));
    assert!(
        b.stage(Stage::Restore).iter().any(is_it),
        "{:?}",
        b.stage(Stage::Restore)
    );
}

/// Such a mount that another one hid shows others' files in the backup, or what it
/// shows is left out as that other one's: it isn't asked for them.  If there is no
/// other, the place itself comes back.
#[test]
fn others_files_arent_taken_for_those_under_a_memory_filesystem() {
    let t = machine();
    for v in ["/mnt/x", "/opt/w"] {
        t.file(&format!("{v}/@a/in/f"), "");
    }
    let (home, x, w) = (
        ('b', "/@a", "/home"),
        ('b', "/", "/mnt/x"),
        ('b', "/", "/opt/w"),
    );
    let (disk, over_x) = (('k', "/", "/mnt/x"), ('k', "/", "/mnt"));
    let (memory, w_too) = (('t', "/", "/home/in"), ('b', "/@a", "/opt/w"));
    t.file("/opt/w/in/f", "");
    let its = |views: &[&str]| {
        views
            .iter()
            .map(|v| format!("{v}/@a/in"))
            .collect::<Vec<_>>()
    };
    let top = subvol_line("/", "/mnt/x");
    for (line, mounts, views) in [
        // The disk goes back to /mnt/x, and the btrfs' mount there and any second
        // one of it are left out.
        ("/mnt/x", vec![home, disk, x, w, memory], vec![]),
        ("/mnt/x", vec![home, disk, x, memory], vec![]),
        ("/mnt/x", vec![home, x, w, memory], vec![]),
        // The disk alone was at /mnt/x, or above it, over the btrfs' mount.
        ("/mnt/x", vec![home, disk, w, memory], its(&["/opt/w"])),
        ("/mnt", vec![home, x, over_x, w, memory], its(&["/opt/w"])),
        ("/mnt", vec![home, x, w_too, memory, over_x], vec![]),
        ("", vec![home, x, over_x, w, memory], its(&["/opt/w"])),
        ("", vec![home, x, w, memory], its(&["/mnt/x", "/opt/w"])),
    ] {
        let lines = match line {
            "" => top.clone() + &subvol_line("/", "/opt/w"),
            "/mnt" => fstab_line(0x66, "/mnt") + &top,
            at => fstab_line(0x66, at),
        };
        let lines = subvol_line("/@a", "/home") + &lines;
        let b = planned_with(&dump_with(&t, &(lines, &mounts)), &["--repo", "/r"]);
        assert!(b.problems.is_empty(), "{mounts:?} {:?}", b.problems);
        let asks = b.stage(Stage::Restore).iter().filter(|c| c.asks);
        let mut asked: Vec<String> = asks
            .flat_map(|c| {
                c.argv[13..]
                    .iter()
                    .step_by(2)
                    .take(c.argv[12].parse().unwrap())
            })
            .cloned()
            .collect();
        asked.sort();
        assert_eq!(asked, views, "{mounts:?}");
        for script in ["echo f", "exit 1"] {
            let globs = globs_by(
                &b,
                &format!("case $* in *:/) echo etc;; *) {script};; esac"),
            );
            let there = views.iter().filter(|v| !is_out(&globs, &format!("{v}/f")));
            let is_back = !is_out(&globs, "/home/in/f");
            let has = script == "echo f" && !views.is_empty();
            assert_eq!(is_back, !has, "{mounts:?} {globs:?}");
            assert!(
                views.is_empty() || there.count() == 1,
                "{mounts:?} {globs:?}"
            );
        }
    }
}

/// Where a memory filesystem was over directories without a file, the dump says so.
#[test]
fn directories_alone_under_a_memory_filesystem_are_said_to_be() {
    let t = machine();
    let mounts = [
        ('b', "/@a", "/srv"),
        ('b', "/", "/mnt/x"),
        ('t', "/", "/srv/data"),
    ];
    let lines = subvol_line("/@a", "/srv") + &subvol_line("/", "/mnt/x");
    t.dir("/mnt/x/@a/data/d/e");
    for is_bare in [true, false] {
        if !is_bare {
            t.file("/mnt/x/@a/data/d/e/f", "");
        }
        let v = dump_with(&t, &(lines.clone(), &mounts));
        let over = crate::covered::places_over(&v);
        assert_eq!(over.len(), 1);
        assert_eq!(over[0].only_dirs, is_bare);
        let b = planned_with(&v, &["--repo", "/r"]);
        let mut asks = b.stage(Stage::Restore).iter().filter(|c| c.asks);
        assert_eq!(asks.next().unwrap().argv[9].is_empty(), is_bare);
    }
}

/// A line of fstab names the place where its filesystem was mounted in another way:
/// no note says that it wasn't mounted, or that fstab has no line for it.  It is
/// mounted at the place itself for the restore.
#[test]
fn another_name_of_a_place_is_no_other_place() {
    // An older dump has the mount point as the line writes it.
    let as_written = |mut v: Value, file: &str| {
        let line = v.at_mut(&["storage", "fstab", "1"]).unwrap();
        line.put("file", file);
        v
    };
    let t = machine();
    t.dir("/mnt/data");
    t.dir("/srv/data");
    t.symlink("/data", "mnt/data");
    for (file, place, to) in [
        ("/srv//data", "/srv/data", None),
        ("/srv/./data/", "/srv/data", None),
        ("/data", "/mnt/data", Some("/mnt/data")),
        ("/data/", "/mnt/data", Some("/mnt/data")),
    ] {
        let layout = (fstab_line(0x66, file), &[('k', "/", place)][..]);
        let v = dump_with(&t, &layout);
        let line = &v.arr_at(&["storage", "fstab"])[1];
        assert_eq!(line.get_str("leads_to"), to, "{file}");
        if to.is_none() {
            // The dump has the place itself: it is a line like any other.
            assert_eq!(line.get_str("file"), Some(place), "{file}");
            let b = plan_of(&t, &layout);
            assert!(
                !b.notes.iter().any(|n| n.contains("sdk1")),
                "{:#?}",
                b.notes
            );
        }
        let b = planned(&as_written(v, file));
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let its: Vec<&String> = b.notes.iter().filter(|n| n.contains("sdk1")).collect();
        let name = file.trim_end_matches('/');
        let texts = [
            format!(
                "fstab's {name} (sdk1) is another name of {place}, where it was mounted when the source was dumped"
            ),
            format!(
                "the ext4 on sdk1 was mounted at {place} when backed up, by fstab's line for {name}: mounted there for the restore, so that its files go back on it"
            ),
        ];
        assert_eq!(its, texts.iter().collect::<Vec<_>>(), "{:#?}", b.notes);
        let made = places(&b);
        let made: Vec<&String> = made.iter().filter(|p| !p.ends_with(' ')).collect();
        assert!(
            made.len() == 1 && made[0].ends_with(&format!(" {place}")),
            "{made:?}"
        );
    }
    // Another filesystem there isn't its own: nothing of it was mounted.
    let lines = fstab_line(0x66, "/srv//data");
    let v = dump_with(&t, &(lines, &[('l', "/", "/srv/data")]));
    let b = planned(&as_written(v, "/srv//data"));
    let is_said = |n: &String| n.starts_with("fstab's /srv//data (sdk1) wasn't mounted when ");
    assert!(b.notes.iter().any(is_said), "{:#?}", b.notes);
}

/// A filesystem that isn't mounted for the restore, as it wasn't when the source
/// was dumped, but which the restored system mounts, has the directory for what is
/// mounted below it: a plain `mount -a` makes none.
#[test]
fn an_unmounted_disk_has_the_mount_points_below_it() {
    let t = machine();
    let second = || fstab_line(0x77, "/srv/data/a'b");
    let dirs = |lines: String, mounts: &[(char, &'static str, &'static str)]| {
        let b = plan_of(&t, &(lines, mounts));
        let is_it = |c: &&Cmd| c.argv.get(2).is_some_and(|s| s.contains("/bare "));
        let all = b.stage(Stage::Mount).iter().filter(is_it);
        let labels = b.stage(Stage::Boot).iter().filter(|c| {
            c.argv
                .iter()
                .any(|a| a.contains(" \"$r\"/srv; then ") && !a.contains("--bind /srv "))
        });
        let labels = labels.count();
        let all: Vec<Vec<String>> = all.map(|c| c.argv.clone()).collect();
        assert_eq!(labels, all.len(), "{all:?}");
        all
    };
    let l = [('l', "/", "/srv/data/a'b")];
    let its = dirs(fstab_line(0x66, "/srv") + &second(), &l);
    assert_eq!(its.len(), 1, "{its:?}");
    // Its subvolume, of a btrfs.
    let its = dirs(subvol_line("/@a", "/srv") + &second(), &l);
    assert!(
        its.len() == 1 && its[0].contains(&"subvol=/@a".into()),
        "{its:?}"
    );
    // None where nothing mounts it at the boot, where it is mounted for the
    // restore, or has its files, and its directories, from another place.
    let noauto = fstab_line(0x66, "/srv").replace("defaults", "noauto");
    assert!(noauto.contains("noauto"));
    assert!(dirs(noauto + &second(), &l).is_empty());
    let both = [('k', "/", "/srv"), l[0]];
    assert!(dirs(fstab_line(0x66, "/srv") + &second(), &both).is_empty());
    let there = [('k', "/", "/mnt/y"), l[0]];
    assert!(dirs(fstab_line(0x66, "/srv") + &second(), &there).is_empty());
}

/// The dump of T with fstab's /srv, an ext4 or an XFS with an external log, that
/// wasn't mounted, but a disk below it.
fn with_a_bare_disk(t: &Tree, is_xfs: bool) -> Value {
    let lines = fstab_line(0x66, "/srv") + &fstab_line(0x77, "/srv/data/a'b");
    let mut v = dump_with(t, &(lines, &[('l', "/", "/srv/data/a'b")]));
    if !is_xfs {
        return v;
    }
    let Some(Value::Arr(disks)) = v.at_mut(&["storage", "disks"]) else {
        panic!("no disks");
    };
    let disk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk"));
    let Some(Value::Arr(parts)) = disk.unwrap().at_mut(&["partitions"]) else {
        panic!("no partitions");
    };
    let content = parts[0].get("content").unwrap();
    let uuid = content.get_str("uuid").unwrap().to_string();
    let xfs = format!(
        r#"{{"type": "xfs", "usage": "filesystem", "uuid": "{uuid}", "block_size": 4096, "sector_size": 512}}"#
    );
    parts[0].put("content", crate::json::parse(&xfs).unwrap());
    let log = format!(r#"[{{"filesystem_uuid": "{uuid}", "log_device": "sdm1"}}]"#);
    let Some(storage) = v.at_mut(&["storage"]) else {
        panic!("no storage");
    };
    storage.put("xfs_external_logs", crate::json::parse(&log).unwrap());
    v
}

/// The step that makes the directories on such a disk: only where load made that
/// anew in this session; with an XFS's log; and what fails is said, no more.
#[test]
fn an_unmounted_disk_is_changed_only_if_load_made_it() {
    let t = machine();
    for is_xfs in [false, true] {
        let v = with_a_bare_disk(&t, is_xfs);
        let b = planned(&v);
        let is_it = |c: &&Cmd| c.argv.get(2).is_some_and(|s| s.contains("/bare "));
        let step = b.stage(Stage::Mount).iter().find(is_it).unwrap();
        assert!(step.warns);
        let run = t.root().join(format!("run-bare-{is_xfs}"));
        let ask = |mount: &str, umount: &str| {
            let tools = [
                ("mount", format!("echo mount $*\n{mount}")),
                ("umount", format!("echo umount $*\n{umount}")),
            ];
            let bin = crate::load::commands::tests::fakes(t.root(), &tools);
            let args = step.argv[1..].iter();
            let args = args.map(|a| a.replace(crate::load::RUN_DIR, run.to_str().unwrap()));
            let mut sh = std::process::Command::new("sh");
            let path = format!("{bin}:{}", std::env::var("PATH").unwrap());
            let out = sh.args(args).env("PATH", path).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let text = |b| String::from_utf8(b).unwrap();
            (text(out.stdout), text(out.stderr))
        };
        let dir = run.join("bare/data/a'b");
        // The record is of the partition stage's; another backup's isn't its.
        let its = step.argv.iter().position(|a| a.contains("\nsource sdk\n"));
        let (target, head) = (&step.argv[its.unwrap() - 1], &step.argv[its.unwrap()]);
        assert!(head.lines().count() == 3 && head.contains(&format!("\ntarget {target} size=")));
        let record = run.join("partitioned").join(target);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        for text in [
            None,
            Some(head.replace("\nsource sdk\n", "\nsource sdl\n")),
            Some(head.replacen("layout ", "layout x", 1)),
            // (Another disk has the target's name now.)
            Some(head.replace(" size=", " size=1")),
            Some(head.replace(" serial=", " serial=x")),
            Some(head.clone() + "x"),
        ] {
            if let Some(text) = text {
                std::fs::write(&record, text + "\ntable x\n").unwrap();
            }
            let (out, err) = ask("", "");
            assert!(out.is_empty() && !dir.exists(), "{out}");
            let says = "bko-holt: warning: fstab's /srv (/dev/";
            assert!(
                err.starts_with(says) && err.contains(") is left as it is, "),
                "{err}"
            );
            assert!(
                err.contains(" the directories for /srv/data/a'b, "),
                "{err}"
            );
        }
        std::fs::write(&record, head.clone() + "\ntable x\n").unwrap();
        // What fails is a warning.
        for (mount, umount) in [("exit 32", ""), ("", "[ $1 = -l ]")] {
            let (_, err) = ask(mount, umount);
            let says = "bko-holt: warning: couldn't make the directories for /srv/data/a'b on fstab's /srv (";
            assert!(err.starts_with(says) && err.lines().count() == 1, "{err}");
            assert_eq!(dir.exists(), mount.is_empty());
        }
        std::fs::remove_dir_all(run.join("bare")).unwrap();
        let (out, err) = ask("", "");
        let options = if is_xfs {
            "logdev=/dev/"
        } else {
            "defaults /dev/"
        };
        assert!(out.starts_with(&format!("mount -o {options}")), "{out}");
        assert!(err.is_empty() && dir.is_dir(), "{err}");
        let labels = b.stage(Stage::Boot).iter().flat_map(|c| &c.argv);
        let mut labels = labels.filter(|a| a.contains(" \"$r\"/srv; then "));
        let labels = labels.next().unwrap();
        assert_eq!(labels.contains(" -o logdev=/dev/"), is_xfs, "{labels}");
    }
}

/// The boot stage gives such a disk's directories their labels: not where it has
/// anything else, or load didn't make it.
#[test]
fn only_directories_get_labels() {
    let t = machine();
    let b = planned(&with_a_bare_disk(&t, false));
    let all = b.stage(Stage::Boot).iter().flat_map(|c| &c.argv);
    let mut all = all.filter(|a| a.contains(" \"$r\"/srv; then "));
    let script = all.next().unwrap();
    let from = script.rfind("; if [").unwrap();
    let script = &script[from + 2..];
    let run = t.root().join("run-labels");
    let script = script.replace(crate::load::RUN_DIR, run.to_str().unwrap());
    let at = run.join("mount-points/srv");
    std::fs::create_dir_all(at.join("lost+found")).unwrap();
    std::fs::create_dir_all(at.join("data/a'b")).unwrap();
    let ask = |mount: &str| {
        let say = |x: &str| format!("echo {x} $*");
        let tools = [
            ("mount", mount.to_string()),
            ("umount", "exit 0".into()),
            ("setfiles", say("labels")),
        ];
        let bin = crate::load::commands::tests::fakes(t.root(), &tools);
        let path = format!("{bin}:{}", std::env::var("PATH").unwrap());
        let script = format!(
            "f=/contexts r={}\n{script}",
            run.join("mount-points").display()
        );
        let out = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", path)
            .output();
        let out = out.unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(ask(""), "", "load didn't make it");
    let i = script.find("/partitioned/").unwrap() + "/partitioned/".len();
    let target = script[i..].split(')').next().unwrap();
    let head = script.split_once(" = '").unwrap().1;
    let head = head.split_once("' ]").unwrap().0;
    assert_eq!(head.lines().count(), 3, "{head}");
    std::fs::create_dir_all(run.join("partitioned")).unwrap();
    std::fs::write(
        run.join("partitioned").join(target),
        format!("{head}\ntable x\n"),
    )
    .unwrap();
    let its = format!(
        "labels -r {0} /contexts {0}/srv\n",
        run.join("mount-points").display()
    );
    assert_eq!(ask(""), its);
    assert_eq!(ask("exit 32"), "", "it can't be mounted");
    std::fs::write(at.join("lost+found/#12"), "").unwrap();
    assert_eq!(ask(""), "", "it has a file");
}

/// A layout: fstab's lines after the root's, and what was mounted, one after the
/// other: which directory of which filesystem, and where.
type Layouts<'a> = (String, &'a [(char, &'a str, &'a str)]);

/// The dump of T (`machine`) with such a one.
pub(super) fn dump_with(t: &Tree, (fstab, mounts): &Layouts<'_>) -> Value {
    let mut was = Table::new();
    for (fs, dir, at) in *mounts {
        was.mount((*fs, (*dir).to_string()), at);
    }
    dump_of(t, fstab, &was)
}

/// The plan of T (`machine`) with such a one.
fn plan_of(t: &Tree, layout: &Layouts<'_>) -> Built {
    let b = planned(&dump_with(t, layout));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

/// load's notes of its last look at a plan.
pub(super) fn last_notes(b: &Built) -> Vec<String> {
    let mut n = not_restored(b);
    n.retain(|n| matches!(n.str_field("what"), Some("astray" | "mixed")));
    n.into_iter().map(|n| n.text).collect()
}

/// fstab's line that mounts the btrfs's SUBVOL at AT.
pub(super) fn subvol_line(subvol: &str, at: &str) -> String {
    format!("/dev/sdn1 {at} btrfs defaults,subvol={subvol} 0 0\n")
}

/// How notes name the filesystems of `machine`.
const FIRST: &str = "sdk1: WARNING: its ext4 \"first\"";
const SECOND: &str = "sdl1: WARNING: its ext4 \"new\"";
const TOP: &str = "sdn1: WARNING: its btrfs \"old\"";
const SUBVOL_A: &str = "sdn1: WARNING: subvolume @a of its btrfs \"old\"";
const SUBVOL_H: &str = "sdn1: WARNING: subvolume @h of its btrfs \"old\"";
/// A share where fstab has none mounted at the boot.
const NO_SHARE: &str = "nas:/export/srv /srv/data nfs4 noauto 0 0\n";

/// A filesystem was mounted, the backup has files of it at one place only, and
/// the restore doesn't put them back on it: they go onto what it mounts there,
/// into another directory, or nowhere.  Nothing else says so: a WARNING does,
/// with where they are, and what of them is back all the same.
#[test]
fn files_that_dont_come_back_are_said() {
    let t = machine();
    let (k, h) = (|at| fstab_line(0x66, at), |at| subvol_line("/@h", at));
    let again = "/boot/data/deep/@h";
    for (layout, subject, places) in [
        // Below what it hid, which is mounted there again.
        (
            (k("/srv/data"), &[('k', "/", "/srv/data"), ('l', "/", "/srv")][..]),
            SECOND,
            "under /srv/data (if anything) goes onto sdk1".to_string(),
        ),
        // Below the place of one that wasn't mounted, and that the boot needs.
        (
            (k("/usr/lib/d"), &[('b', "/@a", "/usr/lib")]),
            SUBVOL_A,
            "under /usr/lib/d (if anything) goes onto sdk1".to_string(),
        ),
        (
            (h("/usr/lib/d"), &[('b', "/@a", "/usr/lib")]),
            SUBVOL_A,
            "under /usr/lib/d (if anything) goes onto subvolume @h of sdn1".to_string(),
        ),
        // Only a directory of it was seen.
        (
            (String::new(), &[('k', "/", "/srv"), ('k', "/sub", "/srv")]),
            FIRST,
            "under /srv goes into another directory of it".to_string(),
        ),
        // It was mounted over a directory of its own.
        (
            (String::new(), &[('l', "/", "/srv/data"), ('l', "/", "/srv/data/deep")]),
            SECOND,
            "under /srv/data/deep/deep (if anything) is left out of the restore".to_string(),
        ),
        // (Of its files at /boot/data another note says where they go.)
        (
            (
                NO_SHARE.to_string() + &fstab_line(0x44, "/boot/data"),
                &[('l', "/", "/boot/data"), ('k', "/", "/srv/data"), ('k', "/deep", "/boot/data")],
            ),
            FIRST,
            "under /srv/data goes into the directory there".to_string(),
        ),
        // Where it comes back, something was mounted over that directory: one of
        // the root's, or a memory filesystem that the dump has as it hid another.
        (
            (String::new(), &[('l', "/", "/mnt/x"), ('l', "/", "/srv"), ('r', "/opt", "/mnt/x/data")]),
            SECOND,
            "under /srv/data (if anything) is left out of the restore".to_string(),
        ),
        (
            (
                String::new(),
                &[('l', "/", "/mnt/x"), ('l', "/", "/srv"), ('k', "/", "/mnt/x/data"), ('t', "/", "/mnt/x/data")],
            ),
            SECOND,
            "under /srv/data (if anything) is left out of the restore".to_string(),
        ),
        // A share's that it was itself mounted over hides none of its files.
        (
            (
                fstab_line(0x44, "/boot/data"),
                &[('n', "/", "/home"), ('n', "/local", "/boot/data"), ('l', "/", "/boot")],
            ),
            SECOND,
            "under /boot/data (if anything) goes into another directory of it".to_string(),
        ),
        // The subvolume that fstab has there was seen in the whole btrfs only: it is
        // mounted there all the same, below /boot.
        (
            (h("/boot/data"), &[('b', "/", "/mnt/top")]),
            TOP,
            "under /mnt/top/@h (if anything) is left out of the restore".to_string(),
        ),
        (
            (h("/boot/data"), &[('b', "/", "/boot")]),
            TOP,
            "under /boot/@h (if anything) is left out of the restore, and under /boot/data (if anything) goes onto subvolume @h of sdn1".to_string(),
        ),
        (
            (h("/boot/data"), &[('b', "/", "/boot/data/deep")]),
            TOP,
            format!("under {again} (if anything; except {again}/deep, which is back) is left out of the restore"),
        ),
        (
            (h("/boot/data"), &[('b', "/", "/boot/data/deep"), ('l', "/", "/boot/data/k")]),
            TOP,
            format!("under {again} (if anything; except {again}/deep and 1 more, which are back) is left out of the restore"),
        ),
    ] {
        let b = plan_of(&t, &layout);
        let text = format!(
            "{subject} is made anew, but what the backup has of it {places}; to have that on it again, restore it there by hand afterwards"
        );
        assert_eq!(last_notes(&b), [text], "{layout:?}{:#?}", b.notes);
    }
}

/// fstab has sdk1, or a subvolume, at /srv/data, where nothing was mounted, and
/// what is below that has files of its own there.  Those go back into it, and not
/// onto what fstab has there, which has its own back from where it was read: every
/// file that the backup has is where it was (a guest, 2026-12-24: 17 files of one
/// disk were on the other, over 8 of its own).
#[test]
fn files_at_an_unmounted_fstab_place_go_back() {
    let t = machine();
    let (k, l) = (|at| fstab_line(0x66, at), |at| fstab_line(0x44, at));
    let not_mounted = |line: &str| {
        format!("fstab's /srv/data ({line}) wasn't mounted when the source was dumped")
    };
    let through = |at: &str| {
        format!(", so it isn't mounted for the restore: its files come back through {at}, where ")
    };
    const HAD: &str = "the source had it mounted with no fstab line and ";
    const NONE: &str =
        ": the backup has none of its files, so it is made empty and not mounted for the restore; ";
    const HAS: &str = "the backup has them; ";
    let back = |disk: &str, then: &str| {
        format!(
            "what the backup has under /srv/data is the filesystem below's own, and goes back there; the restored system mounts {disk} there, as fstab says, and those files are {then}"
        )
    };
    let by_itself = "on sdl1, which it doesn't mount at /srv by itself";
    let over = ('l', "/", "/srv");
    for (fstab, mounts, at, says) in [
        // It was mounted elsewhere, by hand or by another line.
        (
            k("/srv/data"),
            &[over, ('k', "/", "/mnt/old")][..],
            &["sdr1 /mnt/old", "sds1 /srv"][..],
            not_mounted("sdk1") + &through("/mnt/old") + HAD + HAS + &back("sdk1", by_itself),
        ),
        (
            k("/srv/data") + &k("/mnt/old"),
            &[over, ('k', "/", "/mnt/old")],
            &["sdr1 /mnt/old", "sds1 /srv"],
            not_mounted("sdk1") + &through("/mnt/old") + HAS + &back("sdk1", by_itself),
        ),
        // What is below has a line of its own.
        (
            l("/srv") + &k("/srv/data"),
            &[over, ('k', "/", "/mnt/old")],
            &["sdr1 /mnt/old", "sds1 /srv"],
            not_mounted("sdk1")
                + &through("/mnt/old")
                + HAD
                + HAS
                + &back("sdk1", "then below it, on sdl1"),
        ),
        // Or is the root.
        (
            k("/srv/data"),
            &[('k', "/", "/mnt/old")],
            &["sdr1 /mnt/old"],
            not_mounted("sdk1")
                + &through("/mnt/old")
                + HAD
                + HAS
                + &back("sdk1", "then below it, on sda1"),
        ),
        // It was mounted nowhere.
        (
            l("/srv") + &k("/srv/data"),
            &[over],
            &["sds1 /srv"],
            not_mounted("sdk1") + NONE + &back("sdk1", "then below it, on sdl1"),
        ),
        // The subvolume was seen by itself, or in the whole btrfs.
        (
            subvol_line("/@a", "/srv/data"),
            &[over, ('b', "/@a", "/mnt/old")],
            &["sds1 /srv", "sdu1 /mnt/old"],
            not_mounted("sdn1, btrfs subvolume @a")
                + &through("/mnt/old")
                + HAS
                + &back("sdn1", by_itself),
        ),
        (
            subvol_line("/@a", "/srv/data"),
            &[over, ('b', "/", "/mnt/old")],
            &["sds1 /srv", "sdu1 /mnt/old"],
            not_mounted("sdn1, btrfs subvolume @a")
                + &through("/mnt/old/@a")
                + HAS
                + &back("sdn1", by_itself),
        ),
        // Another subvolume of its own btrfs is below.
        (
            subvol_line("/@b", "/srv") + &subvol_line("/@a", "/srv/data"),
            &[('b', "/@b", "/srv"), ('b', "/@a", "/mnt/old")],
            &["sdu1 /mnt/old", "sdu1 /srv"],
            not_mounted("sdn1, btrfs subvolume @a")
                + &through("/mnt/old")
                + HAS
                + &back("sdn1", "then below it, on subvolume @b of sdn1"),
        ),
        // The place where it was read is one that the boot needs, by its line, but
        // it was read at another.
        (
            k("/usr/share/data"),
            &[('k', "/", "/mnt/old")],
            &["sdr1 /mnt/old"],
            String::new(),
        ),
        // A disk was hidden at the place by what is seen there.
        (
            fstab_line(0x55, "/srv/data"),
            &[('k', "/", "/srv/data"), over, ('k', "/", "/mnt/old")],
            &["sdr1 /mnt/old", "sds1 /srv"],
            not_mounted("sdm1") + NONE + &back("sdm1", by_itself),
        ),
    ] {
        let mut was = Table::new();
        for (fs, dir, at) in mounts {
            was.mount((*fs, (*dir).to_string()), at);
        }
        let v = dump_of(&t, &fstab, &was);
        // As a real machine's dump has it, with the sizes of the filesystems; they
        // may be much smaller than their partitions.
        let sizes = |mib: u64| {
            let mut v = v.clone();
            for_mounts(&mut v, |e| {
                e.push(("size_bytes".into(), Value::from(mib << 20)));
                e.push(("used_bytes".into(), Value::from(1_u64 << 20)));
            });
            v
        };
        for v in [v.clone(), sizes(60), sizes(3)] {
            let b = planned_with(&v, &["--repo", "/r"]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let mut made = places(&b)[1..].to_vec();
            made.sort();
            assert_eq!(made, at, "{fstab}{mounts:?}");
            let case = Case::new(&[], &was, &v, &b);
            let mixed: Vec<(&str, char)> = case.mixed().collect();
            assert!(
                case.lost().is_empty() && mixed.is_empty(),
                "{fstab}{mounts:?}{:?}{mixed:?}",
                case.lost()
            );
            assert!(last_notes(&b).is_empty(), "{:#?}", b.notes);
            assert!(
                says.is_empty() || b.notes.contains(&says),
                "{says}{:#?}",
                b.notes
            );
        }
    }
}

/// Such a line is mounted for the restore all the same where the boot needs what
/// it mounts and that was read nowhere else, and where the system itself mounts it
/// at the first access; and where the dump doesn't tell what was at its place.
#[test]
fn what_the_boot_needs_is_mounted_though_it_was_not() {
    let t = machine();
    let line = |at: &str, options: &str| fstab_line(0x66, at).replace("defaults", options);
    let (kept, left) = (true, false);
    for (fstab, mounts, is_mounted) in [
        (line("/usr", "defaults"), &[][..], kept),
        (line("/etc/app", "nofail"), &[], kept),
        (line("/usr/local", "defaults"), &[], left),
        (line("/usr", "defaults"), &[('k', "/", "/mnt/old")], left),
        (line("/boot", "defaults"), &[('k', "/", "/mnt/old")], kept),
        (line("/boot/data", "defaults"), &[], kept),
        (line("/srv", "x-systemd.automount"), &[], kept),
        (line("/srv", "noauto,x-systemd.automount"), &[], kept),
        (line("/srv", "nofail"), &[], left),
        (
            subvol_line("/@a", "/usr"),
            &[('b', "/@b", "/mnt/old")],
            kept,
        ),
        (
            subvol_line("/@a", "/usr"),
            &[('b', "/@a", "/mnt/old")],
            left,
        ),
        (subvol_line("/@a", "/usr"), &[('b', "/", "/mnt/old")], left),
        // Nothing of the backup's is there: a memory filesystem was over it.
        (
            line("/srv", "defaults"),
            &[
                ('l', "/", "/srv"),
                ('t', "/", "/srv"),
                ('l', "/", "/mnt/new"),
            ],
            kept,
        ),
    ] {
        let at = fstab.split(' ').nth(1).unwrap();
        let is_at = |b: &Built| {
            let all = places(b);
            all.iter()
                .any(|p| p.split_once(' ').is_some_and(|(_, p)| p == at))
        };
        let v = dump_with(&t, &(fstab.clone(), mounts));
        assert_eq!(is_at(&planned(&v)), is_mounted, "{fstab}{mounts:?}");
        // An older layout has no backup sources, or none for /.
        let mut v = v;
        let Some(Value::Arr(all)) = v.at_mut(&["storage", "backup_sources"]) else {
            panic!("no backup sources");
        };
        all.retain(|s| s.get_str("path") != Some("/"));
        assert!(is_at(&planned(&v)), "{fstab}{mounts:?}");
    }
}

/// V with a size for each entry of `storage.mounts` but the root's that OF has
/// one of, in MiB: by its device, or its type where it has none.
fn sized(v: &Value, of: &[(&str, u64)]) -> Value {
    let mut v = v.clone();
    for_mounts(&mut v, |e| {
        let e_of = |k: &str| e.iter().find(|(x, _)| x == k).and_then(|(_, x)| x.as_str());
        let name = e_of("device").or(e_of("fstype")).unwrap_or_default();
        let size = of.iter().find(|(x, _)| *x == name).map(|(_, n)| n << 20);
        if let Some(size) = size {
            e.push(("size_bytes".into(), Value::from(size)));
            e.push(("used_bytes".into(), Value::from(1_u64 << 20)));
        }
    });
    v
}

/// A new dump that has nothing hidden says so (`covered_by_recorded`): the size of
/// a filesystem that takes up little of its partition, or of a share, which has
/// none, leaves nothing open.
#[test]
fn sizes_leave_nothing_open_in_a_new_dump() {
    let t = machine();
    let (k, h) = (|at| fstab_line(0x66, at), |at| subvol_line("/@h", at));
    let sizes = [
        ("sda1", 60),
        ("sdk1", 20),
        ("sdl1", 20),
        ("sdn1", 5),
        ("nfs4", 9_000_000),
    ];
    let astray = |what: &str, goes: &str| {
        format!(
            "{what} is made anew, but what the backup has of it {goes}; to have that on it again, restore it there by hand afterwards"
        )
    };
    let theirs = |what: &str, at: &str| {
        format!(
            "{what} gets files that aren't its own: what the backup has under {at}, of nas:/export/srv (nfs4), goes onto it"
        )
    };
    let tmpfs = "tmpfs /srv tmpfs noauto 0 0\n".to_string();
    for (fstab, mounts, says) in [
        // A share was mounted where fstab has a disk, or above.
        (k("/srv"), &[('n', "/", "/srv")][..], vec![theirs(FIRST, "/srv")]),
        (
            k("/boot/data"),
            &[('n', "/", "/boot")],
            vec![theirs(FIRST, "/boot/data (if anything)")],
        ),
        // The whole btrfs was, and one of its subvolumes has a line.
        (
            h("/boot/data"),
            &[('b', "/", "/mnt/x")],
            vec![astray(
                TOP,
                "under /mnt/x/@h (if anything) is left out of the restore",
            )],
        ),
        // A disk was, twice, once where fstab has a memory filesystem.
        (
            tmpfs,
            &[('k', "/", "/mnt/y"), ('k', "/", "/srv")],
            vec!["sda1: WARNING: its ext4 gets files that aren't its own: what the backup has under /srv, of the ext4 \"first\" on sdk1, goes onto it".to_string()],
        ),
    ] {
        let v = dump_with(&t, &(fstab, mounts));
        let recorded = v.at(&["storage", "covered_by_recorded"]);
        assert_eq!(recorded, Some(&Value::from(true)));
        for v in [&v, &sized(&v, &sizes)] {
            let b = planned(v);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert_eq!(last_notes(&b), says, "{mounts:?}{:#?}", b.notes);
        }
    }
}

/// Nor does the size of a share in an older one: there is no device to hold it
/// against.
#[test]
fn a_shares_size_leaves_nothing_open_in_an_older_dump() {
    let t = machine();
    let layout = (fstab_line(0x66, "/srv"), &[('n', "/", "/srv")][..]);
    let v = dump_with(&t, &layout);
    let says = last_notes(&planned(&v));
    assert_eq!(says.len(), 1, "{says:?}");
    let older = unrecorded(&sized(&v, &[("nfs4", 9_000_000)]));
    assert!(crate::covered::is_older(&older));
    assert_eq!(last_notes(&planned(&older)), says);
}

/// `/` is never taken for hidden, whatever sizes an older dump has for it and for a
/// second mount of its filesystem.
#[test]
fn the_root_isnt_taken_for_hidden() {
    let t = machine();
    let mut v = unrecorded(&dump_with(
        &t,
        &(String::new(), &[('r', "/", "/mnt/chroot")]),
    ));
    for_mounts(&mut v, |e| {
        let is_root = e
            .iter()
            .any(|(k, x)| k == "target" && x.as_str() == Some("/"));
        let size = if is_root { 2_u64 } else { 60 } << 20;
        e.push(("size_bytes".into(), Value::from(size)));
        e.push(("used_bytes".into(), Value::from(1_u64 << 20)));
    });
    let none: [usize; 0] = [];
    assert_eq!(crate::load::elsewhere::taken_for_hidden(&v), none);
    let b = planned(&v);
    assert_eq!(places(&b), ["sdq1 "], "{:#?}", b.notes);
    assert!(moved_notes(&b).is_empty(), "{:#?}", b.notes);
}

/// The note on a filesystem that fstab mounts at one place, and that was read at
/// another, says of the first what was so: it was mounted there, but an overlay of
/// its own directory hid it, which the dump doesn't list; or only a directory of
/// it was.
#[test]
fn what_was_at_an_unread_fstab_place_is_said_as_it_was() {
    let t = machine();
    let overlay =
        "31 30 0:58 / /srv rw - overlay overlay rw,lowerdir=/srv,upperdir=/var/u,workdir=/var/w\n";
    let root = "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n";
    let first = "30 22 8:161 / /srv rw - ext4 /dev/sdk1 rw\n";
    let second = "32 22 8:161 / /mnt/k rw - ext4 /dev/sdk1 rw\n";
    let bind = "30 22 8:161 /sub /srv rw - ext4 /dev/sdk1 rw\n";
    let not_there = "though it wasn't mounted there when backed up";
    let of_it = "though only a directory of it was mounted there when backed up";
    for (place, mounted, was, below) in [
        (
            "/srv",
            format!("{first}{overlay}"),
            "where another mount hid it when backed up",
            "what was mounted over it",
        ),
        ("/srv", bind.to_string(), of_it, "that directory"),
        (
            // (Mounted all the same: the boot needs it.)
            "/boot/srv",
            String::new(),
            not_there,
            "the directory of the filesystem below",
        ),
    ] {
        let line = fstab_line(0x66, place);
        let top = uuid(0x11);
        t.file(
            "/etc/fstab",
            format!("UUID={top} / ext4 errors=remount-ro 0 1\n{line}"),
        );
        t.file("/proc/self/mountinfo", format!("{root}{mounted}{second}"));
        let b = planned(&dump(&t, FakeRunner::default(), &[]));
        let start = format!("the ext4 on sdk1 is mounted at {place} ");
        let is_it = |n: &&String| n.starts_with(&start);
        let n = b.notes.iter().find(is_it);
        let n = n.unwrap_or_else(|| panic!("{mounted}{:#?}", b.notes));
        for part in [
            format!(" at {place} by an fstab line, {was}, and was mounted at /mnt/k by none: "),
            format!("; the backup's {place} itself ({below}) is left out, "),
        ] {
            assert!(n.contains(&part), "{n}");
        }
    }
    let mounts = [('l', "/", "/srv"), ('b', "/@h", "/mnt/k")];
    let b = plan_of(&t, &(subvol_line("/@h", "/srv"), &mounts));
    let said = format!(
        " at /srv by an fstab line, {not_there}, and was mounted at /mnt/k by none: mounted at both for the restore, its files restored at /mnt/k; the backup's /srv itself (the ext4 \"new\" on sdl1 was mounted there) is left out, "
    );
    assert!(b.notes.iter().any(|n| n.contains(&said)), "{:#?}", b.notes);
}

/// What the backup has of one filesystem, or of a share, goes onto another that
/// the restore makes, and nothing else says so: a WARNING does.
#[test]
fn others_files_on_a_filesystem_are_said() {
    let t = machine();
    let k = |at| fstab_line(0x66, at);
    let no_tmpfs = |at: &str| format!("tmpfs {at} tmpfs noauto 0 0\n");
    let twice = "under /mnt/y, of the ext4 \"first\" on sdk1, and under /srv, of the ext4 \"first\" on sdk1";
    for (layout, subject, places) in [
        // A share was mounted where fstab has a disk, or above that.
        (
            (k("/srv"), &[('n', "/", "/srv")][..]),
            FIRST,
            "under /srv, of nas:/export/srv (nfs4)",
        ),
        (
            (k("/boot/data"), &[('n', "/", "/boot")]),
            FIRST,
            "under /boot/data (if anything), of nas:/export/srv (nfs4)",
        ),
        (
            (subvol_line("/@h", "/srv/data"), &[('n', "/", "/srv/data")]),
            SUBVOL_H,
            "under /srv/data, of nas:/export/srv (nfs4)",
        ),
        // Files that are back at another place too.
        (
            (
                subvol_line("/@a", "/mnt/x") + &k("/srv"),
                &[('b', "/@a", "/mnt/x"), ('b', "/@a/in", "/srv")],
            ),
            FIRST,
            "under /srv, of subvolume @a/in of the btrfs \"old\" on sdn1",
        ),
        (
            (
                no_tmpfs("/srv"),
                &[('k', "/", "/mnt/old"), ('k', "/", "/srv")],
            ),
            "sda1: WARNING: its ext4",
            "under /srv, of the ext4 \"first\" on sdk1",
        ),
        (
            (
                no_tmpfs("/srv") + &no_tmpfs("/mnt/y"),
                &[
                    ('k', "/", "/mnt/old"),
                    ('k', "/", "/srv"),
                    ('k', "/", "/mnt/y"),
                ],
            ),
            "sda1: WARNING: its ext4",
            twice,
        ),
    ] {
        let b = plan_of(&t, &layout);
        let text = format!(
            "{subject} gets files that aren't its own: what the backup has {places}, goes onto it"
        );
        assert_eq!(last_notes(&b), [text], "{layout:?}{:#?}", b.notes);
    }
}

/// Nothing is said where no file goes astray, where another note says it, or
/// where the dump can't tell.
#[test]
fn a_plan_without_a_fault_says_nothing_of_files() {
    let t = machine();
    let (k, l) = (|at| fstab_line(0x66, at), |at| fstab_line(0x44, at));
    let nfs = "nas:/export/srv /srv nfs4 defaults 0 0\n".to_string();
    let a_at_x = subvol_line("/@a", "/mnt/x");
    for layout in [
        // Each at its place, with fstab's line or without one.
        (
            (l("/srv") + &k("/srv/data")),
            &[('l', "/", "/srv"), ('k', "/", "/srv/data")][..],
        ),
        (
            String::new(),
            &[('k', "/", "/srv"), ('l', "/", "/srv/data")],
        ),
        // A directory for a mount is empty, as a rule.
        (k("/srv") + &l("/srv/data"), &[('k', "/", "/srv")]),
        // A share's files go into the directory that it was mounted on.
        (String::new(), &[('n', "/", "/srv")]),
        (
            nfs.clone() + &k("/srv/data"),
            &[('n', "/", "/srv"), ('k', "/", "/srv/data")],
        ),
        (nfs + &k("/srv/data"), &[('n', "/", "/srv")]),
        // The dump doesn't list a memory filesystem.
        (k("/srv"), &[('t', "/", "/srv")]),
        (
            String::new(),
            &[('l', "/", "/srv"), ('t', "/", "/srv/data")],
        ),
        // Seen at two places, they are back at one.
        (String::new(), &[('l', "/", "/srv"), ('l', "/", "/mnt/new")]),
        (
            k("/srv"),
            &[
                ('k', "/", "/srv"),
                ('l', "/", "/srv"),
                ('k', "/", "/mnt/old"),
            ],
        ),
        (
            a_at_x.clone(),
            &[('b', "/@a", "/mnt/x"), ('b', "/@a/in", "/srv")],
        ),
        (
            a_at_x + &subvol_line("/", "/mnt/top"),
            &[('b', "/@a", "/mnt/x"), ('b', "/", "/mnt/top")],
        ),
        // "… is made again empty: …; what the backup has under /srv goes into the
        // filesystem below it".
        (String::new(), &[('l', "/sub", "/srv")]),
    ] {
        let b = plan_of(&t, &layout);
        assert!(last_notes(&b).is_empty(), "{layout:?}{:#?}", b.notes);
    }
}

/// Nor where an older dump leaves open what was seen: one of the root's directories
/// that sdl1 was mounted over, as the order has it, or sdl1's own; or what hid one
/// that was seen elsewhere, where only the size says that it was hidden.
#[test]
fn what_an_older_dump_leaves_open_isnt_said() {
    let t = machine();
    let l = |at| fstab_line(0x44, at);
    let astray = |of: &str| {
        format!(
            "{SECOND} is made anew, but what the backup has of it {of}; to have that on it again, restore it there by hand afterwards"
        )
    };
    let below = [
        ('r', "/opt", "/srv/data"),
        ('l', "/", "/srv"),
        ('l', "/", "/home"),
    ];
    let boot = [('r', "/opt", "/boot/data"), ('l', "/", "/boot")];
    let twice = [
        ('l', "/", "/srv"),
        ('k', "/", "/srv/data"),
        ('t', "/", "/srv/data"),
        ('k', "/", "/mnt/x"),
        ('l', "/", "/home"),
    ];
    let into = "under /boot/data (if anything) goes into another directory of it";
    let out = "under /home/data (if anything) is left out of the restore";
    // (The sizes in MiB, the root's first.)
    let sizes = [40_u64, 60, 1024, 60, 60];
    for (fstab, mounts, says, sizes) in [
        (l("/srv"), &below[..], vec![], &sizes[..0]),
        (l("/boot/data"), &boot, vec![astray(into)], &sizes[..0]),
        (l("/srv"), &twice, vec![astray(out)], &sizes),
    ] {
        let v = dump_with(&t, &(fstab, mounts));
        assert_eq!(last_notes(&planned(&v)), says);
        let mut v = unrecorded(&v);
        if let Some(Value::Arr(all)) = v.at_mut(&["storage", "mounts"]) {
            for (e, size) in all.iter_mut().zip(sizes) {
                e.put("size_bytes", size << 20);
                e.put("used_bytes", 0_u64);
            }
        }
        let b = planned(&v);
        assert!(last_notes(&b).is_empty(), "{:#?}", b.notes);
        assert_eq!(moved_notes(&b).len(), usize::from(!sizes.is_empty()));
    }
}

/// A filesystem that gets another's files doesn't come back empty, and no note
/// says so.
#[test]
fn one_that_gets_others_files_isnt_called_empty() {
    let t = machine();
    let (k, l) = (|at| fstab_line(0x66, at), |at| fstab_line(0x44, at));
    for (layout, subject, is_empty) in [
        // It wasn't mounted, and another was, there or above.
        ((k("/srv"), &[('l', "/", "/srv")][..]), FIRST, false),
        ((k("/boot/data"), &[('l', "/", "/boot")]), FIRST, false),
        // (The files at a place where nothing was mounted go back below it.)
        ((k("/srv/data"), &[('l', "/", "/srv")]), FIRST, true),
        // It was hidden at its place, and from above as well.
        (
            (
                k("/srv/data"),
                &[
                    ('k', "/", "/srv/data"),
                    ('l', "/", "/srv/data"),
                    ('l', "/", "/srv"),
                ],
            ),
            FIRST,
            false,
        ),
        // Nothing goes there: but for a directory that is there for its mount.
        ((k("/srv"), &[('l', "/", "/srv")]), SECOND, true),
        (
            (k("/srv") + &l("/srv/data"), &[('k', "/", "/srv")]),
            SECOND,
            true,
        ),
    ] {
        let b = plan_of(&t, &layout);
        let its = |n: &&String| n.starts_with(subject);
        let coded: Vec<String> = not_restored(&b).into_iter().map(|n| n.text).collect();
        for n in [&b.notes, &coded] {
            let made = n.iter().find(its).unwrap();
            let is = [
                " is made anew, EMPTY",
                " is made anew without the files it had",
            ];
            let is = is.map(|is| made.contains(is));
            assert_eq!(is, [is_empty, !is_empty], "{layout:?}{made}");
        }
    }
}

/// Of a filesystem that was mounted at two places the restore puts back the files
/// of the first.  Where it mounts another there, the note says of the second only
/// what is so, and there is none where another says that already.
#[test]
fn a_second_mount_isnt_said_to_be_restored_at_a_first_that_isnt() {
    let t = machine();
    let k = |at| fstab_line(0x66, at);
    let its = "the ext4 on sdl1 was mounted at";
    let empty_dir =
        "left an empty directory (the restored system mounts it again where it wants it)";
    let hidden = "WARNING: what the backup has under /boot/data is left out of the restore: it is what was seen there, with /dev/sdm1 (ext4 \"third\") mounted over /boot, and not the files of the ext4 on sdm1, which was hidden there; restore it by hand afterwards";
    let twice = [('l', "/", "/srv"), ('l', "/", "/mnt/new")];
    for (layout, note) in [
        (
            (String::new(), &twice[..]),
            Some(format!(
                "{its} /mnt/new and at /srv when backed up: its files are restored at /mnt/new only, /srv {empty_dir}"
            )),
        ),
        (
            (k("/srv"), &twice),
            Some(format!(
                "{its} /mnt/new when backed up: its files there are left out of the restore"
            )),
        ),
        (
            (k("/srv"), &[twice[0], twice[1], ('m', "/", "/mnt/new/in")]),
            Some(format!(
                "{its} /mnt/new when backed up: its files there go into the filesystem below it, since /mnt/new/in is mounted below it"
            )),
        ),
        (
            (
                fstab_line(0x44, "/boot"),
                &[
                    ('m', "/", "/boot"),
                    ('m', "/", "/boot/data"),
                    ('m', "/", "/boot"),
                ],
            ),
            Some(hidden.to_string()),
        ),
        // All that is under /srv goes onto sdk1.
        (
            (
                k("/srv"),
                &[
                    twice[0],
                    ('l', "/", "/srv/data"),
                    ('m', "/", "/srv/data/deep"),
                ],
            ),
            None,
        ),
        // The last look says it.
        (
            (
                subvol_line("/", "/srv"),
                &[
                    ('b', "/", "/srv"),
                    ('l', "/", "/srv"),
                    ('b', "/@h", "/home"),
                ],
            ),
            None,
        ),
    ] {
        let b = plan_of(&t, &layout);
        let mut n = b.notes.clone();
        n.retain(|n| {
            let is_twice = n.contains(" when backed up: ") && !n.contains(" isn't mounted ");
            is_twice || n.contains(" which was hidden there")
        });
        assert_eq!(n, Vec::from_iter(note), "{layout:?}{:#?}", b.notes);
    }
}

/// What load says of a filesystem that it mounts where it was read, and of the
/// files that were seen where it was hidden, is so, whatever becomes of those;
/// and it says it once.
#[test]
fn a_moved_ones_note_says_where_the_files_seen_there_go() {
    let t = machine();
    let (k, m) = (|at| fstab_line(0x66, at), |at| fstab_line(0x55, at));
    let (data, over) = (('k', "/", "/srv/data"), ('l', "/", "/srv"));
    let what = "the ext4 \"first\" on sdk1";
    let by = "/dev/sdl1 (ext4 \"new\") mounted over /srv";
    let back = |seen: &str| back_at("/mnt/old", what, "/srv/data", by, seen);
    let line = |then: &str| {
        format!(
            "fstab's /mnt/old (sdm1) isn't mounted for the restore: {what} was mounted there when the source was dumped, and {then}; the restored fstab is the source's"
        )
    };
    let old = ('k', "/", "/mnt/old");
    for (layout, notes) in [
        (
            (k("/srv/data"), &[data, over, old][..]),
            vec![back("goes back onto sdl1")],
        ),
        // It was mounted there twice.
        (
            (k("/srv/data"), &[data, data, over, old]),
            vec![back("goes back onto sdl1")],
        ),
        // A directory of a third disk was seen there, and that is all of it.
        (
            (
                k("/srv/data"),
                &[data, over, old, ('m', "/sub", "/srv/data")],
            ),
            vec![back("goes onto sdl1")],
        ),
        // The one that hid it has a second place, where it is restored.
        (
            (k("/srv/data"), &[data, ('l', "/", "/home"), over, old]),
            vec![back("is left out of the restore")],
        ),
        // fstab has another where it was read.
        (
            (k("/srv/data") + &m("/mnt/old"), &[data, over, old]),
            vec![
                back("goes back onto sdl1"),
                line("what the backup has under /mnt/old goes back onto that"),
            ],
        ),
        (
            (
                k("/srv/data") + &m("/mnt/old"),
                &[data, over, old, ('k', "/", "/home")],
            ),
            vec![
                back_at("/home", what, "/srv/data", by, "goes back onto sdl1"),
                line("its files are restored at /home"),
            ],
        ),
    ] {
        let mut said = plan_of(&t, &layout).notes;
        said.retain(|n| n.contains(" for the restore") && n.starts_with("fstab's "));
        assert_eq!(said, notes, "{layout:?}");
    }
}

/// The notes of a filesystem that isn't mounted where it was read, and of one
/// that is, say of each layout where its files go.
#[test]
fn where_a_filesystems_files_go_is_so() {
    let t = machine();
    // Nothing is mounted there, but another above.
    let b = plan_of(
        &t,
        &(
            NO_SHARE.to_string(),
            &[('k', "/", "/srv"), ('l', "/", "/srv/data")],
        ),
    );
    let n = hidden_notes(&b);
    let nothing =
        " but the restore mounts nothing at /srv/data, so they go onto sdk1, not back on it; ";
    assert!(
        whats(&n) == [("covering", "sdl1")] && n[0].text.contains(nothing),
        "{n:?}"
    );
    // A subvolume isn't, but the one that it is in.
    let a_at_x = subvol_line("/@a", "/mnt/x") + &fstab_line(0x66, "/srv");
    let b = plan_of(
        &t,
        &(a_at_x, &[('b', "/@a", "/mnt/x"), ('b', "/@a/in", "/srv")]),
    );
    assert!(hidden_notes(&b).is_empty(), "{:#?}", b.notes);
    // Its own files go back on it where it was mounted there twice, but not where
    // only a directory of it was, over the rest.
    let by_hand = |over: &str| {
        let b = plan_of(
            &t,
            &(String::new(), &[('k', "/", "/srv"), ('k', over, "/srv")]),
        );
        let n = b
            .notes
            .iter()
            .find(|n| n.starts_with("the ext4 on sdk1 was mounted at /srv "));
        n.unwrap().clone()
    };
    assert!(by_hand("/").contains(" for the restore, so that its files go back on it; "));
    let sub = by_hand("/sub");
    assert!(sub.contains(" for the restore, so what the backup has under /srv goes onto it: the files that were seen there, with /dev/sdk1 (ext4 \"first\", only its directory /sub) mounted over it, and not the rest of its own, which aren't in the backup; "), "{sub}");
}
