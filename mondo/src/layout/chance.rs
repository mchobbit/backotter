//! Machines with a btrfs or two as chance has them: places in fstab and by hand, several
//! times the same, hidden ones, and the top level.  What each layout says of the files is
//! held against what the kernel would have shown and what `load` mounts.
//! docs/design/mondo-testing.md, "Random machines".

use super::btrfs::tests::{MOUNTED, ROOTFS, SECOND, by_hands, second};
use super::btrfs::{self, KIND};
use super::fdisk::TableKind;
use super::testing::*;
use super::{Facts, Found, make};
use crate::json::{Obj, Value, parse};
use crate::target;
use crate::unpack::is_mounted;
use std::collections::{BTreeMap, BTreeSet};

/// What is mounted somewhere: a device, the place, and the path from its top level.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Mount {
    on: String,
    at: String,
    path: String,
}

type Spot = (String, String);

struct Machine {
    name: String,
    facts: Facts,
    /// The lines of `mount`.
    mounts: Vec<Mount>,
}

impl Machine {
    /// WHAT of this one, with what it is made of.
    fn shown(&self, what: &str) -> String {
        let lines = self.facts.fstab.here().unwrap().iter();
        let lines =
            lines.map(|l| format!("{} {} {}", &l.spec[l.spec.len() - 2..], l.file, l.options));
        let mounts = self
            .mounts
            .iter()
            .map(|m| format!("{} {} {}", m.on, m.at, m.path));
        let none = self.facts.names.below.iter().filter(|(_, n)| **n == 0);
        let none: Vec<_> = none.map(|(at, _)| at.as_str()).collect();
        let list = |all: Vec<String>| all.join("\n    ");
        format!(
            "{}: {what}\n  fstab:\n    {}\n  mount:\n    {}\n  no files: {none:?}",
            self.name,
            list(lines.collect()),
            list(mounts.collect())
        )
    }
}

/// The subvolumes of the first btrfs, and of the second.
const OWN: [&str; 11] = [
    "",
    "@home",
    "@rootfs",
    "@rootfs/.snapshots/1/snapshot",
    "@rootfs/srv/n",
    "@rootfs/srv/n/deep",
    "@x",
    "@x/in",
    "@x/in/it",
    "@new",
    "timeshift-btrfs/snapshots/2026-12-24_10-00-01/@",
];
const OTHER: [&str; 4] = ["", "@d", "@d/in", "@e"];
const PLACES: [&str; 15] = [
    "/.snapshots/1/snapshot",
    "/data",
    "/efi",
    "/home",
    "/mnt/a",
    "/mnt/top",
    "/mnt/top/@home",
    "/mnt/top/@x",
    "/mnt/z",
    "/second",
    "/srv",
    "/srv/n",
    "/srv/n/deep",
    "/usr",
    "/var",
];

/// Random numbers below what is asked for, always the same ones.
fn dice() -> impl FnMut(usize) -> usize {
    let mut seed: u64 = 1;
    move |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from((seed >> 33) % n as u64).unwrap()
    }
}

/// So many of them, always the same.
fn by_chance(many: usize) -> Vec<Machine> {
    let mut next = dice();
    (0..many).map(|i| one(i, &mut next)).collect()
}

#[allow(clippy::too_many_lines)]
fn one(i: usize, next: &mut impl FnMut(usize) -> usize) -> Machine {
    let two = next(3) == 0;
    let id = |n: usize| if n == 0 { 5 } else { 256 + n };
    let mut facts = on_btrfs(&[("/", ROOTFS.1, "subvolid=258,subvol=/@rootfs")]);
    if two {
        let line = [("/second", "subvol=@d", ""), ("/second", "", "")];
        second(&mut facts, &line[next(4).min(1)..][..1]);
    }
    let mut mounts = Vec::new();
    let mut add = |facts: &mut Facts, on: &str, at: &str, n: usize, more: &str| {
        let all = if on == "vda3" { &OWN[..] } else { &OTHER };
        let path = all[n % all.len()];
        let (kind, options) = if on == "vdc1" {
            ("ext4", format!("rw{more}"))
        } else {
            let id = id(n % all.len());
            (KIND, format!("rw{more},subvolid={id},subvol=/{path}"))
        };
        mount(facts, &format!("/dev/{on} {at} {kind} {options}"));
        let path = if on == "vdc1" { "" } else { path };
        mounts.push(Mount {
            on: on.into(),
            at: at.into(),
            path: path.into(),
        });
    };
    here(&mut facts.mounts).retain(|m| m.target != "/");
    add(&mut facts, "vda3", "/", 2, ",relatime");
    let mut some: BTreeSet<&str> = BTreeSet::new();
    // What fstab has, and what the system mounted by that: the upper places first.
    for at in PLACES {
        let listed = here(&mut facts.fstab).iter().any(|l| l.file == at);
        if !listed && next(4) > 0 {
            continue;
        }
        some.insert(at);
        let other = listed || (two && next(4) == 0);
        let all = if other { &OTHER[..] } else { &OWN };
        let (mut n, old) = (next(all.len()), next(all.len()));
        let (on, uuid) = if other {
            ("vdb1", SECOND)
        } else {
            ("vda3", ROOT)
        };
        let how = next(9);
        if listed {
            n = 1;
        } else {
            let path = all[n];
            let options = match how {
                0 => format!("subvol=/{},subvol=/{path}", all[old]),
                1 => format!("subvolid={},subvolid={}", id(old), id(n)),
                2 => format!("noatime,subvol=./{path}"),
                3 => format!("subvolid={}", id(n)),
                4 | 5 => format!("noauto,subvol=/{path}"),
                _ => format!("subvol=/{path}"),
            };
            line(&mut facts, &format!("UUID={uuid} {at} btrfs {options}"));
        }
        let noauto = (4..6).contains(&how) && !listed;
        match next(6) {
            0 => {}
            1..4 if noauto => {}
            1 => add(&mut facts, on, at, old, ",relatime"),
            _ => add(&mut facts, on, at, n, ",relatime"),
        }
    }
    // And what somebody mounted, in any order.
    for _ in 0..next(5) {
        let at = PLACES[next(PLACES.len())];
        let on = match next(8) {
            0 => "vdc1",
            1 | 2 if two => "vdb1",
            _ => "vda3",
        };
        some.insert(at);
        add(&mut facts, on, at, next(OWN.len()), ",noatime");
    }
    // The same once more, with other options.
    if next(4) == 0 {
        let all = here(&mut facts.mounts).clone();
        let last = all.last().unwrap();
        let again = [("/", "vda3", 2), (&last.target[..], "", 0)][next(2)];
        if again.1.is_empty() {
            let of = |p: &str| last.options.ends_with(&format!(",subvol=/{p}"));
            let on = last.source.trim_start_matches("/dev/");
            let all = if on == "vda3" { &OWN[..] } else { &OTHER };
            let n = all.iter().position(|p| of(p)).unwrap_or(0);
            add(&mut facts, on, again.0, n, ",ro");
        } else {
            add(&mut facts, again.1, again.0, again.2, ",ro");
        }
    }
    // Mindi's row has its first line in fstab, or the first place where it was.
    let line = here(&mut facts.fstab)
        .iter()
        .find(|l| l.spec.ends_with(SECOND));
    let line = line.map(|l| l.file.clone());
    let hand = mounts.iter().find(|m| m.on == "vdb1");
    let first = line.or_else(|| hand.map(|m| m.at.clone()));
    let rows = here(&mut facts.mountlist);
    rows.retain(|r| r.device != "/dev/vdb1" || first.is_some());
    for r in rows.iter_mut().filter(|r| r.device == "/dev/vdb1") {
        r.mount = first.clone().unwrap();
    }
    for at in some {
        let whole = ["/usr", "/var"].contains(&at);
        let files = if !whole && next(6) == 0 { 0 } else { 77 };
        below(&mut facts, &at[1..], files);
    }
    Machine {
        name: format!("chance-{i}"),
        facts,
        mounts,
    }
}

/// Whether the place AT is UP or below it.
fn is_below(at: &str, up: &str) -> bool {
    let words = |p: &str| -> Vec<String> {
        let all = p.split('/').filter(|w| !w.is_empty());
        all.map(Into::into).collect()
    };
    words(at).starts_with(&words(up))
}

/// What can be seen of ALL, which were mounted in this order.
fn seen(all: &[Mount]) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for m in all {
        out.retain(|o| {
            if m.at == "/" {
                o.at != "/"
            } else {
                !is_below(&o.at, &m.at)
            }
        });
        out.push(m.clone());
    }
    out
}

/// What is at PLACE where ALL can be seen, and which of them that is.
fn spot<'a>(all: &'a [Mount], place: &str) -> Option<(&'a Mount, Spot)> {
    let own = all.iter().filter(|m| is_below(place, &m.at));
    let own = own.max_by_key(|m| m.at.trim_end_matches('/').len())?;
    let rest = place[own.at.trim_end_matches('/').len()..].trim_matches('/');
    let path = [own.path.as_str(), rest].join("/");
    Some((own, (own.on.clone(), path.trim_matches('/').into())))
}

/// What is on the partition ON in the layout V.
fn content<'a>(v: &'a Value, on: &str) -> Option<&'a Value> {
    let disks = v.arr_at(&["storage", "disks"]).iter();
    let mut parts = disks.flat_map(|d| d.arr_at(&["partitions"]));
    parts
        .find(|p| p.get_str("name") == Some(on))?
        .get("content")
}

/// What `load` mounts by the layout V, in the order of the places.
fn mounted(v: &Value) -> Vec<Mount> {
    let lines = v.arr_at(&["storage", "fstab"]).iter();
    let places: BTreeSet<&str> = lines.clone().filter_map(|l| l.get_str("file")).collect();
    let lines = lines.filter(|l| !btrfs::passed_over(v, l));
    let lines = lines.map(|l| (l.get_str("resolves_to"), l.get_str("file"), l));
    let hand = v.arr_at(&["storage", "backup_sources"]).iter();
    let hand = hand.map(|s| (s.get_str("device"), s.get_str("path"), s));
    let hand = hand.filter(|(_, at, _)| at.is_none_or(|at| !places.contains(at)));
    let mut out: Vec<Mount> = lines
        .chain(hand)
        .filter_map(|(on, at, l)| {
            let (on, at) = (on?, at.filter(|at| at.starts_with('/'))?);
            let content = content(v, on)?;
            let path = if content.get_str("type") == Some(KIND) {
                btrfs::wanted(v, content, l).unwrap()
            } else {
                String::new()
            };
            Some(Mount {
                on: on.into(),
                at: at.into(),
                path,
            })
        })
        .collect();
    out.sort_by(|a, b| a.at.cmp(&b.at));
    out
}

/// A place, what was there, what is there now, and whether the backup has files from it.
struct Probe {
    at: String,
    was: Spot,
    now: Spot,
    /// What it was in was mounted at this very place.
    own: bool,
    files: Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Files {
    No,
    /// Nobody counted them there.
    Maybe,
    Yes,
}

/// Holds what V says of the files of the machine M against where they go.  Returns what
/// isn't said, or isn't so.
fn faults(m: &Machine, v: &Value) -> Vec<String> {
    let (before, after) = (seen(&m.mounts), mounted(v));
    let boot = Mount {
        on: "vda1".into(),
        at: "/boot".into(),
        path: String::new(),
    };
    let before: Vec<Mount> = before.into_iter().chain([boot]).collect();
    let trees = v.arr_at(&["storage", "btrfs"]).iter();
    let made: BTreeSet<Spot> = trees
        .flat_map(|b| {
            let on = b.arr_at(&["devices"])[0].as_str().unwrap();
            let all = b.arr_at(&["subvolumes"]).iter();
            let all = all.map(|s| s.get_str("path").unwrap()).chain([""]);
            all.map(|p| (on.to_string(), p.to_string()))
        })
        .collect();
    let mut places: BTreeSet<String> = before.iter().chain(&after).map(|m| m.at.clone()).collect();
    for m in before.iter().chain(&after) {
        for (_, p) in made.iter().filter(|(on, _)| *on == m.on) {
            if is_below(p, &m.path) && *p != m.path {
                let rest = p[m.path.len()..].trim_matches('/');
                places.insert(format!("{}/{rest}", m.at.trim_end_matches('/')));
            }
        }
    }
    let count = |at: &str| m.facts.names.below.get(&at[1..]).copied();
    let files = |at: &str| match count(at) {
        _ if at == "/" => Files::Yes,
        Some(0) => Files::No,
        Some(_) => Files::Yes,
        None => {
            let mut up = at;
            while let Some((u, _)) = up.rsplit_once('/').filter(|(u, _)| !u.is_empty()) {
                up = u;
                if let Some(n) = count(up) {
                    return if n == 0 { Files::No } else { Files::Maybe };
                }
            }
            Files::Maybe
        }
    };
    let probes: Vec<Probe> = places
        .iter()
        .map(|at| {
            let (by, was) = spot(&before, at).unwrap();
            Probe {
                at: at.clone(),
                was,
                now: spot(&after, at).unwrap().1,
                own: by.at == *at,
                files: files(at),
            }
        })
        .collect();
    let all = v.arr_at(&["mondo", "open"]).iter();
    let points: Vec<[&str; 4]> = all
        .map(|o| ["code", "what", "why", "risk"].map(|k| o.get_str(k).unwrap_or("")))
        .collect();
    let notes = v.arr_at(&["mondo", "notes"]).iter();
    let notes: Vec<&str> = notes.filter_map(|n| n.get_str("text")).collect();
    let mut out = Vec::new();
    for s in &made {
        out.extend(of_one(s, &probes, &points, &notes, &m.mounts));
    }
    out.extend(of_notes(&probes, &notes, &points));
    // Whatever a record names is made, or it is said that it isn't.
    let named = m
        .mounts
        .iter()
        .filter(|m| m.on != "vdc1" && !m.path.is_empty());
    for m in named {
        let said = |[_, what, _, _]: &[&str; 4]| {
            let gone = what.ends_with(&format!("doesn't get the subvolume {}", m.path));
            gone || (what.contains("these snapshots come back as directories")
                && what.contains(&m.path))
        };
        // Nothing of its disk is in the backup.
        let away = points.iter().any(|[code, what, ..]| {
            *code == "disk_left_out" && what.contains(m.on.trim_end_matches('1'))
        });
        let is = made.contains(&(m.on.clone(), m.path.clone()));
        if !is && !away && !points.iter().any(said) {
            out.push(format!(
                "{} of {} isn't made, and that isn't said",
                m.path, m.on
            ));
        }
    }
    out
}

/// What there is to say of the subvolume S.
#[allow(clippy::too_many_lines)]
fn of_one(
    s: &Spot,
    probes: &[Probe],
    points: &[[&str; 4]],
    notes: &[&str],
    rows: &[Mount],
) -> Vec<String> {
    let mut out = Vec::new();
    let (on, path) = s;
    let name = if path.is_empty() {
        "the top level"
    } else {
        path
    };
    let tree = format!("on {on}");
    let had = probes
        .iter()
        .filter(|p| p.was == *s && p.files != Files::No);
    let had: Vec<&Probe> = had.collect();
    let back = had.iter().any(|p| p.now == *s);
    // The other ones whose files go into it, by what is known and not only may be.
    let others = probes
        .iter()
        .filter(|p| p.now == *s && p.was != *s && p.files == Files::Yes);
    let others: Vec<&Probe> = others.collect();
    let differs =
        |[code, what, ..]: &&[&str; 4]| *code == "subvolume_differs" && what.contains(&tree);
    let ends = |t: &str, end: &str| {
        t.contains(&format!("{end},")) || t.contains(&format!("{end}.")) || t.ends_with(end)
    };
    let mut lacks = points.iter().filter(|p| {
        let [code, what, _, risk] = **p;
        let empty = if path.is_empty() {
            what.starts_with(&format!("{on} (")) && what.ends_with("its top level stays empty")
        } else {
            what.starts_with(&format!("{on} ("))
                && ends(what, &format!("gets a new, empty subvolume {name}"))
        };
        let gone = format!("what was in {name} isn't in the backup");
        let not = format!("{name} doesn't get its files back");
        let plain = format!("{name} has its files in the backup from ");
        let moved =
            differs(p) && (risk.contains(&gone) || risk.contains(&not) || risk.contains(&plain));
        (code == "mount_empty" && empty) || moved
    });
    let lack = lacks.next();
    // The top level is only looked at where something mounts it.
    let of_use = !path.is_empty() || rows.iter().any(|r| r.on == *on && r.path.is_empty());
    let of_use = of_use || probes.iter().any(|p| p.now == *s);
    if of_use && !back && lack.is_none() {
        out.push(format!("{name} {tree} gets nothing, and that isn't said"));
    }
    if back && lack.is_some() {
        out.push(format!(
            "{name} {tree} gets its files, and this says it doesn't: {lack:?}"
        ));
    }
    if let Some([_, _, why, risk]) = lack {
        let nothing = why.contains("nothing of it")
            || risk.contains(&format!("in {name} isn't in the backup"));
        if nothing && !had.is_empty() {
            out.push(format!(
                "the backup has files of {name} {tree} from {}, and this says no: {why} / {risk}",
                had[0].at
            ));
        }
    }
    for p in &others {
        let go = |[_, what, ..]: &&[&str; 4]| {
            let line = what.contains(&format!(
                "files that the backup has from {} go into that",
                p.at
            )) && what.contains(&format!("has {}", the(path)));
            line || (what.contains(&format!("files that the backup has from {} were", p.at))
                && what.contains(&format!("go into {}", the(path))))
        };
        if !points.iter().filter(differs).any(|p| go(&p)) {
            out.push(format!(
                "the files from {} go into {name} {tree}, and that isn't said",
                p.at
            ));
        }
    }
    let into: BTreeSet<&Spot> = others
        .iter()
        .map(|p| &p.was)
        .chain(back.then_some(s))
        .collect();
    let mixed = points.iter().filter(differs).any(|[.., risk]| {
        risk.contains(&format!(
            " goes into {name} too, so that the files are mixed there"
        ))
    });
    if mixed != (into.len() > 1) {
        out.push(format!(
            "into {name} {tree} go {into:?}, and mixed: {mixed}"
        ));
    }
    // Each place that becomes plain files is told of once.
    for p in had
        .iter()
        .filter(|p| p.own && p.now != *s && !others_top(p, points))
    {
        let second = format!("/dev/{on} at {}", p.at);
        let start = "mounted in a second place too: ";
        let second = |t: &&str| t.starts_with(start) && ends(t, &second);
        let second = notes.iter().any(second) || points.iter().any(|p| second(&p[1]));
        let alone = format!("from {}, where they become plain files", p.at);
        let hidden = format!("from {} becomes plain files there", p.at);
        let alone = points
            .iter()
            .any(|[_, _, why, risk]| why.contains(&hidden) || risk.contains(&alone));
        let copy = had.iter().any(|o| o.at != p.at && (o.own || o.now == *s));
        if second == alone || (second && !copy) || (alone && back) {
            out.push(format!("{name} {tree} at {}: second {second}, alone {alone}, another copy {copy}, back {back}", p.at));
        }
    }
    out
}

/// Whether the files of P go into another subvolume, which a point says.
fn others_top(p: &Probe, points: &[[&str; 4]]) -> bool {
    let of = |[code, what, ..]: &[&str; 4]| {
        *code == "subvolume_differs"
            && what.contains(&format!("files that the backup has from {} ", p.at))
    };
    points.iter().any(of)
}

fn the(path: &str) -> String {
    if path.is_empty() {
        "the top level".into()
    } else {
        format!("the subvolume {path}")
    }
}

/// Whether what the texts say of places is so.
fn of_notes(probes: &[Probe], notes: &[&str], points: &[[&str; 4]]) -> Vec<String> {
    let mut out = Vec::new();
    let stays = |at: &str| {
        let p = probes.iter().find(|p| p.at == at);
        p.is_some_and(|p| p.was == p.now && p.files != Files::No)
    };
    for t in notes {
        let Some((_, rest)) = t
            .split_once(", has what is at ")
            .filter(|_| t.contains("restored twice"))
        else {
            continue;
        };
        let at = t.split_once(", at ").unwrap().1.split_once(',').unwrap().0;
        let list = rest.split_once(" too: ").unwrap().0;
        for other in list.split(", ") {
            let o = probes.iter().find(|p| p.at == other).unwrap();
            let again = probes
                .iter()
                .any(|p| is_below(&p.at, at) && p.at != other && p.now == o.now && stays(&p.at));
            if !stays(at) || !stays(other) || !again {
                out.push(format!("not so of {other}: {t}"));
            }
        }
    }
    for [_, what, _, risk] in points {
        for part in risk.split(".  ").flat_map(|r| r.split(", and ")) {
            if let Some((name, at)) = part.split_once(" gets its files from ") {
                let p = probes.iter().find(|p| p.at == at);
                let name = name.trim().trim_start_matches("the top level");
                if !stays(at) || p.is_none_or(|p| p.was.1 != name) {
                    out.push(format!("not so of {at}: {what} / {risk}"));
                }
            }
        }
    }
    out
}

/// The layout of the machine M, or why there is none.
fn layout(m: &Machine) -> Result<Value, String> {
    let v = make::make(&m.facts, &answers(&[]));
    v.map_err(|s| format!("{}: {}", s.why.code, s.why.text))
}

/// What the layouts say of the files is so, and nothing is left unsaid.
#[test]
fn what_is_said_of_the_files_is_what_the_kernel_would_show() {
    let (mut bad, mut all) = (Vec::new(), BTreeMap::new());
    let many = many();
    for m in by_chance(many) {
        match layout(&m) {
            Ok(v) => {
                let of: Vec<String> = faults(&m, &v);
                bad.extend(of.first().map(|f| m.shown(f)));
                for o in v.arr_at(&["mondo", "open"]) {
                    *all.entry(o.get_str("code").unwrap().to_string())
                        .or_insert(0) += 1;
                }
            }
            Err(why) => bad.push(m.shown(&why)),
        }
    }
    let first = bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n");
    assert!(bad.is_empty(), "{} of {many}:\n{first}", bad.len());
    // They are of use only if they have what is to be looked at.
    for code in ["mount_empty", "subvolume_differs"] {
        assert!(all[code] > many / 10, "{code}: {}", all[code]);
    }
}

/// What fstab has on `vdb` in the machines below.
const PLAIN: [(&str, &str, &str); 4] = [
    ("vdb1", "/srv", "ext4"),
    ("vdb2", "/srv/data", "xfs"),
    ("vdb3", "/srv/data/in", "vfat"),
    ("vdb4", "/opt", "ext4"),
];

/// A machine with plain file systems in fstab, and all kinds of things on top of them, or
/// mounted instead.  In MOUNTS each has its name in the log.
fn plain(i: usize, next: &mut impl FnMut(usize) -> usize) -> Machine {
    let mut facts = deb();
    let table = [
        "1 2048 2097152 83",
        "2 2099200 2097152 83",
        "3 4196352 2097152 b",
        "4 6293504 2097152 83",
    ];
    let vdb = disk(
        "/dev/vdb",
        12_884_901_888,
        TableKind::Dos,
        "11223344",
        &table,
    );
    here(&mut facts.fdisk)[1] = vdb;
    here(&mut facts.mounts).retain(|m| m.source != "/dev/vdb");
    let mut mounts: Vec<(String, String, &str)> = Vec::new();
    for (n, (dev, at, kind)) in PLAIN.into_iter().enumerate() {
        let id = match kind {
            "vfat" => "1234-ABCD".into(),
            _ => format!("48334649-cf12-462e-ac15-00000000000{n}"),
        };
        row(&mut facts, &format!("/dev/{dev} {at} {kind} 1048576 {id}"));
        let auto = next(5) == 0;
        let options = if auto {
            "noauto,x-systemd.automount"
        } else {
            "noauto"
        };
        line(&mut facts, &format!("/dev/{dev} {at} {kind} {options}"));
        if auto {
            mounts.push(("systemd-1".into(), at.into(), "autofs"));
        }
        if next(4) > 0 {
            mounts.push((format!("/dev/{dev}"), at.into(), kind));
        }
        below(&mut facts, &at[1..], [0, 7, 7, 7][next(4)]);
    }
    for _ in 0..next(5) {
        let at = ["/srv", "/srv/data", "/srv/data/in", "/opt", "/mnt/a"][next(5)];
        let (source, kind) = match next(6) {
            0 => ("tmpfs".into(), "tmpfs"),
            1 => ("/dev/vdc1".into(), "ext4"),
            2 => ("box:/srv".into(), "nfs4"),
            3 => ("/dev/vda3".into(), "ext4"),
            _ => {
                let (dev, _, kind) = PLAIN[next(4)];
                (format!("/dev/{dev}"), kind)
            }
        };
        mounts.push((source, at.into(), kind));
    }
    below(&mut facts, "mnt/a", [0, 7][next(2)]);
    for (source, at, kind) in &mounts {
        mount(&mut facts, &format!("{source} {at} {kind} rw"));
    }
    let kinds: BTreeMap<String, &str> = mounts.iter().map(|m| (m.0.clone(), m.2)).collect();
    let mounts = mounts.iter().map(|(source, at, _)| Mount {
        on: source.clone(),
        at: at.clone(),
        path: String::new(),
    });
    let mounts: Vec<Mount> = mounts.collect();
    // `df` has numbers of what can be seen alone.
    for m in seen(&mounts).iter().filter(|m| m.on != "systemd-1") {
        free(&mut facts, &m.on, &m.at, 1000, 10, 990);
        here(&mut facts.df).last_mut().unwrap().kind = kinds[&m.on].into();
    }
    match next(4) {
        0 => facts.mounts = Found::Absent,
        1 => facts.df = Found::Absent,
        _ => {}
    }
    Machine {
        name: format!("plain-{i}"),
        facts,
        mounts,
    }
}

/// Of each place in the fstab of M, one of `plain`, whether V's page says that the files from
/// there were in something else, held against what the kernel would have shown.  Counts what
/// there was to say.
fn plain_faults(m: &Machine, v: &Value, some: &mut usize) -> Vec<String> {
    let before = seen(&m.mounts);
    let all = v.arr_at(&["mondo", "open"]).iter();
    let texts: Vec<[&str; 2]> = all
        .map(|o| ["what", "risk"].map(|k| o.get_str(k).unwrap_or("")))
        .collect();
    let files = |at: &str| m.facts.names.below[&at[1..]] > 0;
    let in_fstab = |o: &Mount| {
        PLAIN
            .iter()
            .any(|p| o.at == p.1 && o.on == format!("/dev/{}", p.0))
    };
    let listed = m.facts.mounts.here().is_some();
    let mut out = Vec::new();
    for (dev, at, kind) in PLAIN {
        let own = |o: &&Mount| o.on == format!("/dev/{dev}");
        let over = m.mounts.iter().filter(own).any(|o| o.at == at);
        let top = spot(&before, at).map(|s| s.0);
        let top = top.filter(|t| !own(t) && t.on != "systemd-1" && files(at));
        // Nor can `df` alone tell that one of these wasn't mounted later.
        let mut lines = m.facts.fstab.here().unwrap().iter();
        let auto = lines.any(|l| l.file == at && l.options.ends_with(",x-systemd.automount"));
        let top = top.filter(|t| t.at == at || listed || !auto);
        // What is above it by fstab is no more than where it wasn't mounted.
        let top = top.filter(|t| t.at == at || (listed && over) || !in_fstab(t));
        let says = format!(" has the {kind} on {dev} at {at}: the files that the backup has from");
        let on_top = format!(
            ", on top of the {kind} on {dev} that /etc/fstab has at {at}: the files that the \
             backup has from there go into that {kind}"
        );
        let said = texts
            .iter()
            .filter(|t| t[0].contains(&says) || t[0].contains(&on_top));
        let said: Vec<_> = said.collect();
        // Where the mountlist and `mount` are at odds, that is what is told.
        let odd = format!("not known: what was mounted at {at}");
        let odd = texts.iter().any(|t| t[0] == odd);
        let Some(top) = top else {
            if !said.is_empty() {
                out.push(format!("nothing was on top at {at}: {said:?}"));
            }
            continue;
        };
        *some += 1;
        let [[what, risk]] = said[..] else {
            if !odd || !said.is_empty() {
                out.push(format!(
                    "{} at {} is on top at {at}: {said:?}",
                    top.on, top.at
                ));
            }
            continue;
        };
        let by = if top.at == at {
            format!("{at} was {}", top.on)
        } else {
            format!("{at} was a directory of {}", top.on)
        };
        let place = format!("which was mounted at {}", top.at);
        let there = top.at == at || what.contains(&place);
        if odd || !what.starts_with(&by) || !there || what.contains(" on top ") != (listed && over)
        {
            out.push(format!("{at}: {what}, but it was {top:?}"));
        }
        let also = before.iter().filter(own).filter(|o| files(&o.at));
        let also: Vec<&str> = also.map(|o| &*o.at).collect();
        let none = risk.starts_with(&format!("what was in the {kind} on {dev} itself isn't"));
        if none != also.is_empty() || !also.iter().all(|a| risk.contains(a)) {
            out.push(format!("{at}: {risk}, but it was to be seen at {also:?}"));
        }
    }
    out
}

/// The same for an ext4, an XFS and a FAT: what was on top of them during the backup.
#[test]
fn what_was_on_top_is_said_where_the_kernel_would_show_it() {
    let mut next = dice();
    let (mut bad, mut some) = (Vec::new(), 0);
    let many = many();
    for i in 0..many {
        let m = plain(i, &mut next);
        match layout(&m) {
            Ok(v) => {
                let of = plain_faults(&m, &v, &mut some);
                bad.extend(of.first().map(|f| m.shown(f)));
            }
            Err(why) => bad.push(m.shown(&why)),
        }
    }
    let first = bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n");
    assert!(bad.is_empty(), "{} of {many}:\n{first}", bad.len());
    assert!(some > many / 2, "{some}");
}

/// How many random machines there are.
fn many() -> usize {
    std::env::var("BKO_MONDO_MACHINES").map_or(1500, |n| n.parse().unwrap())
}

/// The names that the disks have in bko-holt's plans.
const DISKS: [(&str, &str); 3] = [("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")];

/// The subvolumes that the plan TEXT makes, each with its whole path there.
fn made_by(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for l in text.lines() {
        if let Some(path) = l.strip_prefix("btrfs subvolume create ") {
            all.push(path.into());
        } else if let Some((from, to)) = l.strip_prefix("mv -T ").and_then(|l| l.split_once(' ')) {
            // One whose ID is smaller than that of the subvolume around it is moved there.
            for p in &mut all {
                *p = p.replacen(from, to, 1);
            }
        }
    }
    all
}

/// What the plan TEXT mounts below the target, by the layout V.
fn mounted_by(text: &str, v: &Value) -> Vec<Mount> {
    let one = |l: &str| {
        let words: Vec<&str> = l.split(' ').collect();
        let ["mount", rest @ .., dev, to] = &words[..] else {
            return None;
        };
        let to = to.strip_prefix("/mnt/bko-target")?;
        let dev = dev.strip_prefix("/dev/")?;
        let (own, plan) = DISKS.iter().find(|(_, plan)| dev.starts_with(plan))?;
        let on = dev.replacen(plan, own, 1);
        let options = rest.iter().skip_while(|w| **w != "-o").nth(1);
        let options = options.map_or("", |o| *o);
        let content = content(v, &on)?;
        let options = Obj::new().set("options", options).build();
        let btrfs = content.get_str("type") == Some(KIND);
        let path = btrfs.then(|| btrfs::wanted(v, content, &options).unwrap());
        let path = path.unwrap_or_default();
        let at = if to.is_empty() { "/" } else { to }.into();
        Some(Mount { on, at, path })
    };
    let mut all: Vec<Mount> = text.lines().filter_map(one).collect();
    all.sort_by(|a, b| a.at.cmp(&b.at));
    all
}

/// The same by bko-holt itself: that each subvolume of the layout is made, that it mounts
/// what is taken for granted here, and that `unpack` finds what it looks for.  In
/// `BKO_MONDO_PLANS`, a directory, the first run writes the layouts and `jobs`;
/// `BS2_PLAN_JOBS=DIR/jobs cargo test --test bs2_plan bs2_plan_jobs` in holt/ plans them,
/// and the second run reads that.
#[test]
#[ignore = "needs bko-holt's plans: BKO_MONDO_PLANS=DIR"]
fn load_mounts_the_places_that_the_layout_has() {
    let dir = std::env::var_os("BKO_MONDO_PLANS").expect("BKO_MONDO_PLANS=DIR");
    let dir = std::path::Path::new(&dir);
    let hands = by_hands();
    let ways: BTreeMap<&str, _> = hands.iter().map(|h| (h.name.as_str(), h.ways)).collect();
    let chance = by_chance(many());
    let all = hands.iter().map(|h| (&h.name, &h.facts));
    let all = all.chain(chance.iter().map(|m| (&m.name, &m.facts)));
    let all = all.map(|(name, f)| {
        let mut v = made(f, &[]);
        set(&mut v, "/format", "bko-holt");
        (name.as_str(), v)
    });
    let Ok(plans) = std::fs::read_to_string(dir.join("jobs.out")) else {
        let names = DISKS.iter().map(|(own, plan)| (*own, (*plan).into()));
        let names = Value::Obj(names.map(|(k, v): (&str, Value)| (k.into(), v)).collect());
        let mut jobs = String::new();
        for (name, v) in all {
            let file = dir.join(format!("{name}.json"));
            std::fs::write(&file, v.compact()).unwrap();
            let job = Obj::new().set("id", name).set("names", names.clone());
            let job = job.set("layout", file.to_str().unwrap()).build();
            jobs.push_str(&(job.compact() + "\n"));
        }
        return std::fs::write(dir.join("jobs"), jobs).unwrap();
    };
    let plans: BTreeMap<String, Value> = plans
        .lines()
        .map(|l| parse(l).unwrap())
        .map(|p| (p.get_str("id").unwrap().to_string(), p))
        .collect();
    let (mut some, mut bad) = (0, Vec::new());
    for (name, v) in all {
        some += 1;
        let mut bad = |what: String| bad.push(format!("{name}: {what}"));
        let plan = &plans[name];
        let text = plan.get_str("out").unwrap_or_default();
        if plan.get_u64("code") != Some(0) || !plan.arr_at(&["violations"]).is_empty() {
            bad(format!(
                "{:?} {:?}",
                plan.get("err"),
                plan.get("violations")
            ));
            continue;
        }
        let made = made_by(text);
        for b in v.arr_at(&["storage", "btrfs"]) {
            for s in b.arr_at(&["subvolumes"]) {
                let end = format!("/{}", s.get_str("path").unwrap());
                if !made.iter().any(|p| p.ends_with(&end)) {
                    bad(format!("{end} isn't made"));
                }
            }
        }
        let (own, load) = (mounted(&v), mounted_by(text, &v));
        if own != load {
            bad(format!("load mounts\n    {load:?}, not\n    {own:?}"));
        }
        let shown = |m: &Mount| target::Mount {
            at: target::testing::rel(&format!(".{}", m.at)),
            dev: Vec::new(),
            root: format!("/{}", m.path).into(),
            fstype: content(&v, &m.on).unwrap().get_str("type").unwrap().into(),
            dir: std::fs::File::open("/").unwrap(),
            fat: false,
            noted: false,
        };
        let shown: Vec<_> = load.iter().map(shown).collect();
        if let Err(why) = is_mounted(&v, &shown) {
            bad(format!("unpack refuses it: {}", why.text));
        }
        for (at, way) in ways.get(name).into_iter().copied().flatten() {
            if load.iter().any(|m| m.at == *at) != (*way == MOUNTED) {
                bad(format!("{at}: {way}"));
            }
        }
    }
    let first = bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n");
    assert!(bad.is_empty(), "{} of {some}:\n{first}", bad.len());
    assert!(some > 20);
}
