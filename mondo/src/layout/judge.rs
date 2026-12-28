//! A layout against the machine it is of, as `bko-holt dump` saw that: every
//! value goes into one of five classes.  docs/design/mondo-testing.md, "Judging
//! a guess".  The tests of all three tiers use this one comparison.

use super::fs::GO_BY_BLOCKS;
use super::names::is_loader;
use super::show::type_name;
use super::testing::set;
use crate::entry::show;
use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// What a value of a layout is, held against the machine's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Class {
    /// As it was, and an open point says that it is a guess.
    Right,
    /// Another one, and an open point names it with the value used.
    Wrong,
    /// Another one that nobody can notice or needs to, and why.
    Gap(&'static str),
    /// Another one, and none of these: a fault, always.
    Silent,
}

/// One value.  Those that are the same and in no open point aren't listed.
#[derive(Debug, Clone)]
pub(super) struct Finding {
    pub class: Class,
    /// The open point's, of one that is right or wrong.
    pub code: String,
    /// Whether that point is a guess, not something left out.
    pub guess: bool,
    pub kind: String,
    pub of: String,
    pub new: String,
    pub old: String,
}

/// A kind of value where a layout isn't as the machine was and no open point
/// says so: the kind, what it is of, and why.  A kind that ends in `/` or `_`
/// is all that begin like it.
pub(super) type Gap = (&'static str, &'static str, &'static str);

/// All that came out of a comparison.
#[derive(Debug, Default)]
pub(super) struct Judged {
    pub findings: Vec<Finding>,
    /// The entries of `GAPS` and of the caller's list, of `NEVER` and of
    /// `ORDINARY` that were needed.
    pub gaps: BTreeSet<Gap>,
    pub never: BTreeSet<&'static str>,
}

impl Judged {
    pub(super) fn of(&self, class: Class) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(move |f| f.class == class)
    }

    /// What must never be there.
    pub(super) fn silent(&self) -> Vec<String> {
        let line = |f: &Finding| {
            let Finding {
                kind, of, new, old, ..
            } = f;
            format!("{kind} ({of}): {new}, not {old}")
        };
        self.of(Class::Silent).map(line).collect()
    }
}

/// OURS, a layout, against DUMP, bko-holt's of the same machine.  MORE is for
/// what is otherwise there for a reason of its own, such as another day.
pub(super) fn judge(ours: &Value, dump: &Value, more: &[Gap]) -> Judged {
    let mut dump = as_layout(dump.clone());
    in_sectors_of(ours, &mut dump);
    let said = Said::of(ours);
    let mut kinds = BTreeSet::new();
    every_kind(ours, String::new(), &mut kinds);
    let mut out = Judged::default();
    let word = |v: Option<&Value>| {
        let t = v.map_or("-".into(), Value::compact);
        t.chars().take(90).collect::<String>()
    };
    let nothing = |v: &Option<Value>| v.as_ref().is_none_or(Value::is_null);
    // The guesses, by their place.
    let guesses: Vec<(String, String)> = {
        let of = |o: &Value| -> Vec<(String, String)> {
            let code = o.get_str("code").unwrap().to_string();
            let paths = o.arr_at(&["paths"]).iter().filter_map(Value::as_str);
            paths.map(|p| (code.clone(), p.to_string())).collect()
        };
        let open = ours.arr_at(&["mondo", "open"]).iter();
        let open = open.filter(|o| o.get_str("kind") == Some("guess"));
        open.flat_map(of).collect()
    };
    // Those that aren't right, or can't be judged.
    let mut taken = BTreeSet::new();
    let used = in_use(&dump);
    let all = changes(ours, &dump);
    let blocks = Blocks::of(ours, &all);
    for c in all {
        if nothing(&c.new) && nothing(&c.old) {
            continue;
        }
        let mut found = Finding {
            class: Class::Silent,
            code: String::new(),
            guess: false,
            kind: c.kind.clone(),
            of: c.of.clone(),
            new: word(c.new.as_ref()),
            old: word(c.old.as_ref()),
        };
        // The point that names it: a guess first, as that is counted.
        // Of what a list lacks, such as a volume or a segment, only a point about
        // that very list says something.
        let lacks = c.new.is_none() && c.kind.ends_with("/*");
        let list = |o: &(String, String, Vec<String>)| o.2.contains(&c.path);
        let by = said.open.iter();
        let by = by.filter(|o| names(o, &c) && (!lacks || list(o)));
        let mut by: Vec<_> = by.collect();
        by.sort_by_key(|o| !guesses.iter().any(|g| g.0 == o.0));
        if let Some(o) = by.first() {
            found.code.clone_from(&o.0);
            let under = |p: &str| c.path == p || c.path.starts_with(&format!("{p}/"));
            let own = guesses.iter().filter(|g| g.0 == o.0 && under(&g.1));
            let own: Vec<_> = own.cloned().collect();
            found.guess = !own.is_empty();
            found.class = if c.new.is_none() {
                // The guess is right as far as it goes.
                Class::Gap("the layout has no such value; an open point has the thing it is of")
            } else {
                taken.extend(own);
                Class::Wrong
            };
        } else if let Some(code) = blocks.explain(&c) {
            found.code = code;
            found.class = if c.new.is_none() {
                Class::Gap("mke2fs works it out from the block size, and an open point says so")
            } else {
                Class::Wrong
            };
        } else if blocks.ordinary(&c) {
            found.class = Class::Gap("as mke2fs makes it with blocks of that size");
        } else if c.kind == "/boot/efi/entries/*" && c.old.is_none() {
            // A virtual machine that was started without its old variables.
            taken.extend(guesses.iter().filter(|g| g.1 == c.path).cloned());
            found.class = Class::Gap("the firmware had no entry of the system's to compare with");
        } else if noted(&said, &c) {
            found.class = Class::Gap("not recorded, and a note says so");
        } else if beside(&said, &c, &used) {
            found.class = Class::Gap("a disk that is no part of the system, and the page says so");
        } else if nearly(&c) {
            found.class = Class::Gap(
                "the dump has the superblock's count, which is old while it is mounted; the log \
                 has `df`'s",
            );
        } else if let Some(k) = never(ours, &c, &kinds) {
            out.never.insert(k);
            found.class = Class::Gap("no layout has such a value");
        } else if let Some(g) = GAPS.iter().chain(more).find(|e| fits(e, &c)) {
            out.gaps.insert(*g);
            found.class = Class::Gap(g.2);
        }
        out.findings.push(found);
    }
    let named = by_name(ours);
    for (code, path) in guesses {
        if taken.contains(&(code.clone(), path.clone())) {
            continue;
        }
        let v = word(value(&named, &path));
        let steps = path.split('/');
        let steps = steps.map(|s| if s.parse::<u64>().is_ok() { "*" } else { s });
        out.findings.push(Finding {
            class: Class::Right,
            code,
            guess: true,
            kind: steps.collect::<Vec<_>>().join("/"),
            of: String::new(),
            new: v.clone(),
            old: v,
        });
    }
    out
}

/// The block sizes of the ext file systems of a layout, and what follows from
/// them there.
pub(super) struct Blocks {
    /// The place of each `content`, and its block size.
    now: BTreeMap<String, u64>,
    /// Those that had another one, for which an open point says what goes by it:
    /// its code, and the old size.
    wrong: BTreeMap<String, (String, u64)>,
}

/// The counts that go by the block size, and are the layout's own.
const BY_BLOCKS: [&str; 3] = ["blocks", "free_blocks", "reserved_blocks"];
/// Those that only mke2fs makes.
const BY_MKE2FS: [&str; 4] = [
    "blocks_per_group",
    "first_data_block",
    "inodes_per_group",
    "reserved_gdt_blocks",
];

impl Blocks {
    pub(super) fn of(ours: &Value, all: &[Change]) -> Self {
        let named = by_name(ours);
        let (mut now, mut wrong) = (BTreeMap::new(), BTreeMap::new());
        let points = ours.arr_at(&["mondo", "open"]).iter();
        // Only where the page says what goes by it.
        let points: Vec<&Value> = points
            .filter(|o| o.get_str("risk").is_some_and(|r| r.contains(GO_BY_BLOCKS)))
            .collect();
        let mut contents = Vec::new();
        for (list, one) in [("disks", "partitions"), ("dm_devices", "")] {
            for (i, d) in named.arr_at(&["storage", list]).iter().enumerate() {
                let at = format!("/storage/{list}/{i}");
                for j in 0..d.arr_at(&[one]).len() {
                    contents.push(format!("{at}/{one}/{j}/content"));
                }
                contents.push(format!("{at}/content"));
            }
        }
        for at in contents {
            let ext = value(&named, &format!("{at}/type")).and_then(Value::as_str);
            let path = format!("{at}/block_size");
            let size = value(&named, &path).and_then(Value::as_u64);
            let Some(size) = size.filter(|_| ext.is_some_and(|t| t.starts_with("ext"))) else {
                continue;
            };
            let old = all.iter().find(|c| c.path == path);
            let old = old.and_then(|c| c.old.as_ref()?.as_u64());
            let point = points.iter().find(|o| {
                let mut paths = o.arr_at(&["paths"]).iter();
                paths.any(|p| p.as_str() == Some(&path))
            });
            if let (Some(old), Some(o)) = (old, point) {
                let code = o.get_str("code").unwrap_or_default().to_string();
                wrong.insert(at.clone(), (code, old));
            }
            now.insert(at, size);
        }
        Self { now, wrong }
    }

    /// The code of the open point by which C, a count, is another one only since
    /// the block size is.
    pub(super) fn explain(&self, c: &Change) -> Option<String> {
        let (at, key) = split(c)?;
        let (code, before) = self.wrong.get(at)?;
        let size = *self.now.get(at)?;
        if BY_MKE2FS.contains(&key) {
            return c.new.is_none().then(|| code.clone());
        }
        // The same in bytes: `df` was rounded, the superblock's count is old, and
        // the kernel keeps up to 4096 blocks for itself.
        let new = c.new.as_ref()?.as_u64()?.checked_mul(size)?;
        let old = c.old.as_ref()?.as_u64()?.checked_mul(*before)?;
        let by = match key {
            "blocks" => size.max(*before) - 1,
            "free_blocks" => new.max(old) / 10,
            _ => 4096 * size.max(*before),
        };
        (BY_BLOCKS.contains(&key) && new.abs_diff(old) <= by).then(|| code.clone())
    }

    /// Whether C is what `mke2fs` makes with the layout's block size, unless it
    /// is told otherwise: a bitmap of one block for each group.
    fn ordinary(&self, c: &Change) -> bool {
        let size = split(c).and_then(|(at, key)| {
            let size = self.now.get(at).filter(|_| key == "blocks_per_group");
            size.filter(|_| !self.wrong.contains_key(at))
        });
        let old = c.old.as_ref().and_then(Value::as_u64);
        c.new.is_none() && size.is_some_and(|s| old == Some(8 * s))
    }
}

/// Of C, a value of a `content`: that one's place, and the value's name.
fn split(c: &Change) -> Option<(&str, &str)> {
    let key = c.kind.strip_prefix(c.kind.rsplit_once("/content/")?.0)?;
    let key = key.strip_prefix("/content/")?;
    // What isn't in the layout has the place of what it was in.
    let at = c.path.strip_suffix(key).and_then(|p| p.strip_suffix('/'));
    Some((at.unwrap_or(&c.path), key))
}

/// Whether the open point O names what C is about, with the value used.
fn names(o: &(String, String, Vec<String>), c: &Change) -> bool {
    let one = Said {
        open: vec![o.clone()],
        notes: Vec::new(),
    };
    named(&one, &c.path, c.new.as_ref(), &c.kind)
}

/// Every entry of `NEVER` and `ORDINARY`.
pub(super) fn never_had() -> impl Iterator<Item = &'static str> {
    let never = NEVER.iter().flat_map(|e| e.1.split(' '));
    never.chain(ORDINARY.iter().map(|e| e.0))
}

/// The entry of `NEVER` or `ORDINARY` for C, a value that isn't among the
/// KINDS that the layout OURS has.
fn never(ours: &Value, c: &Change, kinds: &BTreeSet<String>) -> Option<&'static str> {
    let (own, of) = own_kind(ours, c);
    if c.new.is_some() || kinds.contains(&own) {
        return None;
    }
    let kind = short(&c.kind);
    // With the type of file system that alone has it so.
    let typed = kind.replace("content/", &format!("{}/", of.unwrap_or_default()));
    let is = |k: &str| k == kind || k == typed;
    let old = c.old.as_ref().map(Value::compact);
    let ordinary = |e: &&(&str, &str)| is(e.0) && old.as_deref() == Some(e.1);
    let mut never = NEVER.iter().flat_map(|e| e.1.split(' '));
    let ordinary = ORDINARY.iter().find(ordinary).map(|e| e.0);
    never.find(|k| is(k)).or(ordinary)
}

/// The type of the file system or the mount V: what an ext4 has says nothing of what
/// an XFS should.
fn type_of(v: &Value) -> Option<&str> {
    let mount = v.get_str("fstype");
    let content = v.get("uuid").and_then(|_| v.get_str("type"));
    mount.or_else(|| content.filter(|t| !t.contains('-')))
}

/// The kind of C as `every_kind` has it, and the type of what it is of.
fn own_kind<'a>(ours: &'a Value, c: &Change) -> (String, Option<&'a str>) {
    let (mut v, mut kind, mut of) = (Some(ours), String::new(), None);
    for step in c.path.split('/').skip(1) {
        of = v.and_then(type_of);
        let list = v.is_some_and(|v| v.as_array().is_some());
        kind = one_step(&kind, of, if list { "*" } else { step });
        v = v.and_then(|v| v.at(&[step]));
    }
    // One that a list lacks has the list's path.
    if c.kind.ends_with("/*") && !kind.ends_with("/*") {
        kind.push_str("/*");
    }
    (kind, of)
}

/// The kind of what is at STEP in a thing of KIND, a file system of the type OF.
fn one_step(kind: &str, of: Option<&str>, step: &str) -> String {
    let of = of.map_or_else(String::new, |t| format!("<{t}>"));
    format!("{kind}{of}/{step}")
}

/// A value that is another one than in the layout it is held against.
#[derive(Debug, Clone)]
pub(super) struct Change {
    /// Where it is in the new layout.  Of one that isn't in it, the list or
    /// the object it was in.
    pub path: String,
    /// `path` with a `*` for each place in a list: what kind of value it is.
    pub kind: String,
    /// For people: `vda2`, `/boot`.
    pub of: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

/// What an entry of a list is known by, whatever its place in it.
fn name_of(v: &Value) -> Option<String> {
    // A volume by its own name: `dm-0` is given anew.
    let dm = v.str_at(&["dm", "dm_name"]);
    // An entry of the firmware's by its number, whatever file it starts.
    if v.get("description").is_some() {
        return v.get("number").map(Value::compact);
    }
    let keys = [
        "file",
        "target",
        "name",
        "path",
        "mounted_at",
        "device",
        "version",
        "number",
        "start_extent",
        "uuid",
    ];
    dm.map(Into::into).or_else(|| {
        let of = |k: &&str| v.get(k).filter(|v| !v.is_null());
        keys.iter().find_map(of).map(Value::compact)
    })
}

fn is_list_of_objects(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.iter().any(|v| v.as_object().is_some()))
}

/// The texts in the list V.
fn words(v: &Value) -> BTreeSet<&str> {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

/// Every value in which NEW isn't OLD.
pub(super) fn walk(
    new: Option<&Value>,
    old: Option<&Value>,
    at: (&str, &str, &str),
    out: &mut Vec<Change>,
) {
    let (path, kind, of) = at;
    if let (Some(n), Some(o)) = (new, old) {
        if let (Some(ns), Some(os)) = (n.as_object(), o.as_object()) {
            let gone = os.iter().filter(|(k, _)| n.get(k).is_none());
            for (k, _) in ns.iter().chain(gone) {
                let (p, q) = (format!("{path}/{k}"), format!("{kind}/{k}"));
                walk(n.get(k), o.get(k), (&p, &q, of), out);
            }
            return;
        }
        if is_list_of_objects(n) || is_list_of_objects(o) {
            let none = Vec::new();
            let (ns, os) = (n.as_array().unwrap_or(&none), o.as_array().unwrap_or(&none));
            let mut left: Vec<(usize, &Value)> = os.iter().enumerate().collect();
            let q = format!("{kind}/*");
            for (i, v) in ns.iter().enumerate() {
                let p = format!("{path}/{i}");
                let name = name_of(v);
                let own = left.iter().position(|(_, o)| name_of(o) == name);
                let own = own.map(|j| left.remove(j).1);
                let of = format!("{of} {}", name.unwrap_or_default());
                walk(Some(v), own, (&p, &q, &of), out);
            }
            for (_, v) in left {
                let of = format!("{of} {}", name_of(v).unwrap_or_default());
                walk(None, Some(v), (path, &q, &of), out);
            }
            return;
        }
        // In which order the features are listed means nothing.
        let list = ["/content/features", "/content/compat_ro_features"];
        let same = list.iter().any(|l| kind.ends_with(l)) && words(n) == words(o);
        if same || n.compact() == o.compact() {
            return;
        }
    }
    out.push(Change {
        path: path.into(),
        kind: kind.into(),
        of: of.trim().into(),
        old: old.cloned(),
        new: new.cloned(),
    });
}

/// Every text in V that is a key of NAMES by what NAMES has for it.
fn put(v: &mut Value, names: &BTreeMap<String, String>) {
    match v {
        Value::Str(s) => {
            if let Some(n) = names.get(s.as_str()) {
                *s = n.clone();
            }
        }
        Value::Arr(all) => all.iter_mut().for_each(|v| put(v, names)),
        Value::Obj(all) => all.iter_mut().for_each(|(_, v)| put(v, names)),
        _ => {}
    }
}

/// V with each volume as the pages call it, `GROUP/NAME`, where only the
/// layout's name for it, `dm-0`, stands: which number it has means nothing.
/// And with a physical volume's device where LVM's name for it stands, `pv0`.
pub(super) fn by_name(v: &Value) -> Value {
    let all = v.arr_at(&["storage", "dm_devices"]).iter();
    let names: BTreeMap<String, String> = all
        .filter_map(|d| {
            let name = |k| d.str_at(&["dm", k]);
            let name = format!("{}/{}", name("vg")?, name("lv")?);
            Some((d.get_str("name")?.to_string(), name))
        })
        .collect();
    let mut v = v.clone();
    put(&mut v, &names);
    let groups = v.at_mut(&["storage", "lvm", "volume_groups"]);
    for g in groups.and_then(Value::as_array_mut).into_iter().flatten() {
        let pvs = g.arr_at(&["physical_volumes"]).iter();
        let pvs = pvs.map(|p| Some((p.get_str("name")?.into(), p.get_str("device")?.into())));
        let pvs: BTreeMap<String, String> = pvs.flatten().collect();
        put(g.at_mut(&["logical_volumes"]).unwrap(), &pvs);
    }
    v
}

/// V's value at PATH.
pub(super) fn value<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    v.at(&path.split('/').skip(1).collect::<Vec<_>>())
}

pub(super) fn changes(new: &Value, old: &Value) -> Vec<Change> {
    let mut out = Vec::new();
    let (new, old) = (by_name(new), by_name(old));
    walk(Some(&new), Some(&old), ("", "", ""), &mut out);
    let own = |c: &Change| !c.kind.starts_with("/mondo") && c.kind != "/format";
    out.retain(own);
    out
}

/// Whether TEXT has V, in one of the ways a page writes it.
pub(super) fn says(text: &str, v: &Value, kind: &str) -> bool {
    let whole = |n: u64| {
        let n = n.to_string();
        text.match_indices(&n).any(|(i, _)| {
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            !digit(text[..i].chars().next_back()) && !digit(text[i + n.len()..].chars().next())
        })
    };
    match v {
        Value::Null | Value::Bool(_) => true,
        Value::Str(s) => {
            let table = match s.as_str() {
                "gpt" => "GPT",
                "dos" => "MBR",
                other => &type_name(other),
            };
            let as_type = kind.ends_with("/type") && text.contains(table);
            // A path in the firmware's way, without its first `\`.
            let path = s.strip_prefix('\\').map(|p| p.replace('\\', "/"));
            as_type || text.contains(&show(path.as_deref().unwrap_or(s).as_bytes()))
        }
        Value::Arr(all) => all.iter().all(|v| says(text, v, kind)),
        Value::Obj(all) => all.iter().all(|(_, v)| says(text, v, kind)),
        // In bytes, sectors, blocks or MiB.
        n => n.as_u64().is_some_and(|n| {
            let mut units = [1, 512, 4096].iter();
            let mib = n % (1 << 20) == 0 && text.contains(&format!(" {} MiB", n >> 20));
            mib || units.any(|d| n % d == 0 && whole(n / d))
        }),
    }
}

/// What a page says that isn't a value: each open point as its code, its text
/// and its paths, each note as its code and its text.
#[derive(Debug, Default)]
pub(super) struct Said {
    pub open: Vec<(String, String, Vec<String>)>,
    pub notes: Vec<(String, String)>,
}

impl Said {
    pub(super) fn of(v: &Value) -> Self {
        let get = |o: &Value, k| o.get_str(k).unwrap().to_string();
        let open = v.arr_at(&["mondo", "open"]).iter().map(|o| {
            let paths = o.arr_at(&["paths"]).iter().filter_map(Value::as_str);
            let paths = paths.map(Into::into).collect();
            (get(o, "code"), get(o, "what"), paths)
        });
        let notes = v.arr_at(&["mondo", "notes"]).iter();
        Self {
            open: open.collect(),
            notes: notes.map(|n| (get(n, "code"), get(n, "text"))).collect(),
        }
    }

    /// Without what BEFORE says too: that tells nobody of a change.
    pub(super) fn new_to(mut self, before: &Self) -> Self {
        let known = |c: &str, t: &str| before.open.iter().any(|(d, u, _)| c == d && t == u);
        self.open.retain(|(c, t, _)| !known(c, t));
        self.notes.retain(|n| !before.notes.contains(n));
        self
    }
}

/// Guesses at more than one value at once: the code, the end of its path, how
/// much of that to take off, and which values below that the text must have.
/// The others follow from these.
type Below = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);
const BELOW: [Below; 6] = [
    // The lines that differ, and those are changes.
    ("fstab_differs", "", "", &[]),
    ("efi_entry", "/entries/*", "", &["/description", "/file"]),
    // Which disk it is.
    ("boot_disk", "", "/boot_code/kind", &["/name"]),
    (
        "lvm_unchecked",
        "",
        "",
        &[
            "/logical_volumes/*/name",
            "/logical_volumes/*/segments/*/extent_count",
            "/logical_volumes/*/segments/*/stripes",
        ],
    ),
    (
        "lvm_layout",
        "/logical_volumes",
        "",
        &[
            "/*/name",
            "/*/segments/*/extent_count",
            "/*/segments/*/stripes",
        ],
    ),
    (
        "lvm_layout",
        "/physical_volumes",
        "",
        &["/*/device", "/*/pe_count", "/*/pe_start_bytes"],
    ),
];

/// The values of V at PATH, where `*` is every entry of a list.
fn every<'a>(v: &'a Value, path: &str) -> Vec<&'a Value> {
    path.split('/').skip(1).fold(vec![v], |all, step| {
        let below = |v: &'a Value| match step {
            "*" => v.as_array().into_iter().flatten().collect(),
            _ => v.at(&[step]).into_iter().collect::<Vec<_>>(),
        };
        all.into_iter().flat_map(below).collect()
    })
}

/// The guesses of the layout V whose text doesn't have the value they are at,
/// though that may be the right one here.
pub(super) fn mute(v: &Value) -> Vec<String> {
    let v = by_name(v);
    let mut out = Vec::new();
    for o in v.arr_at(&["mondo", "open"]) {
        let text = |k| o.get_str(k).unwrap_or_default();
        if text("kind") != "guess" {
            continue;
        }
        for p in o.arr_at(&["paths"]).iter().filter_map(Value::as_str) {
            let kind: Vec<&str> = p
                .split('/')
                .map(|s| if s.parse::<u64>().is_ok() { "*" } else { s })
                .collect();
            let kind = kind.join("/");
            let below = BELOW.iter();
            let mut below = below.filter(|b| b.0 == text("code") && kind.ends_with(b.1));
            let (off, keys) = below.next().map_or(("", &[""][..]), |b| (b.2, b.3));
            let at = p.strip_suffix(off).unwrap();
            for key in keys {
                let all = every(&v, &format!("{at}{key}"));
                if !all.iter().all(|v| says(text("what"), v, &kind)) {
                    let code = text("code");
                    out.push(format!("{code} doesn't say its value at {kind}{key}"));
                }
            }
        }
    }
    out
}

/// Whether one of the open points NOW names the value V at PATH.
pub(super) fn named(now: &Said, path: &str, v: Option<&Value>, kind: &str) -> bool {
    now.open.iter().any(|(_, text, paths)| {
        let mut paths = paths.iter();
        let under = paths.any(|p| path == p || path.starts_with(&format!("{p}/")));
        under && v.is_none_or(|v| says(text, v, kind))
    })
}

/// Where a layout isn't as the machine was, whatever the day.
pub(super) const GAPS: [Gap; 7] = [
    (
        "/boot/kernels/installed/*",
        "0-rescue-",
        "Red Hat's rescue entry: `load` wants the kernels with modules",
    ),
    (
        "/storage/fstab/*/resolves_to",
        "/media/cdrom0",
        "a drive for CDs, which is on no disk that is made",
    ),
    (
        FIRST_USABLE,
        "",
        "at 1 MiB now, sector 2048, and 34 then, or with sectors of 4096 bytes 256 and 6: fdisk \
         doesn't print it, and no partition is before 1 MiB",
    ),
    (
        "/storage/lvm/volume_groups/*/creation_",
        "",
        "who wrote LVM's file and when, not the group; which only `vgs` shows",
    ),
    // Not where the dump has another one, or null: `fits`.
    (
        PACKAGE_DB,
        "",
        "whose list of packages it has a dump says only since 2026-12-19",
    ),
    // Not of a loader: `fits`.
    (
        ON_ESP,
        "",
        "size and twin are only there of the loaders: nothing reads them of others",
    ),
    // Only one device's name for another: `fits`.
    (
        LVM_HINT,
        "",
        "what the disk was called when LVM wrote its file: LVM finds it by its id",
    ),
];
const ON_ESP: &str = "/boot/esps/*/contents/files/*/";
/// LVM's own word for it is "Hint only".
pub(super) const LVM_HINT: &str = "/storage/lvm/volume_groups/*/physical_volumes/*/device_hint";

pub(super) const PACKAGE_DB: &str = "/boot/package_db";
const FIRST_USABLE: &str = "/storage/disks/*/partition_table/first_usable_lba";

/// Whether the entry E of a list of gaps is about C.
fn fits(e: &Gap, c: &Change) -> bool {
    let list = e.0.ends_with(['_', '/']) && c.kind.starts_with(e.0);
    let loader = || c.of.split('"').any(is_loader);
    let device = |v: &Option<Value>| {
        let name = v.as_ref().and_then(Value::as_str);
        let name = name.and_then(|n| n.strip_prefix("/dev/"));
        name.is_some_and(|n| !n.is_empty() && !n.contains(char::is_whitespace))
    };
    let number = |v: &Option<Value>| v.as_ref().and_then(Value::as_u64);
    let own = match e.0 {
        PACKAGE_DB => c.old.is_none(),
        ON_ESP => !loader(),
        FIRST_USABLE => {
            // 48: those 6 counted in 512, where the log is gone (`in_sectors_of`).
            let both = (number(&c.new), number(&c.old));
            matches!(both, (Some(2048), Some(34 | 48)) | (Some(256), Some(6)))
        }
        LVM_HINT => device(&c.new) && device(&c.old),
        _ => true,
    };
    (e.0 == c.kind || list) && c.of.contains(e.1) && own
}

/// The kinds of value that aren't recorded and don't stop anything, so that only
/// a note tells of them: its code, and the kinds.  It must name the partition or
/// the disk.  Short as in `NEVER`.
const NOTED: [(&str, &str); 2] = [
    ("no_label", "content/label content/boot_sector_label"),
    (
        "not_recorded",
        "part/partlabel part/attributes part/attribute_flags",
    ),
];

/// Whether a note SAID tells of C.
fn noted(said: &Said, c: &Change) -> bool {
    let kind = short(&c.kind);
    let of = |text: &str| {
        let mut words = text.split(|x: char| !x.is_alphanumeric() && !"/_-".contains(x));
        words.any(|w| c.of.split(' ').any(|o| o.trim_matches('"') == w))
    };
    let mut kinds = NOTED.iter().filter(|e| e.1.split(' ').any(|k| k == kind));
    c.new.as_ref().is_none_or(Value::is_null)
        && kinds.any(|(code, _)| said.notes.iter().any(|(d, text)| code == d && of(text)))
}

/// The devices of DUMP that its fstab names, or that something else is on.
fn in_use(dump: &Value) -> BTreeSet<&str> {
    let mut all = BTreeSet::new();
    let lines = dump.arr_at(&["storage", "fstab"]).iter();
    all.extend(lines.filter_map(|l| l.get_str("resolves_to")));
    for list in ["disks", "dm_devices", "md_arrays"] {
        for d in dump.arr_at(&["storage", list]) {
            let slaves = d.arr_at(&["slaves"]).iter();
            all.extend(slaves.filter_map(Value::as_str));
        }
    }
    for g in dump.arr_at(&["storage", "lvm", "volume_groups"]) {
        let pvs = g.arr_at(&["physical_volumes"]).iter();
        all.extend(pvs.filter_map(|p| p.get_str("device")));
    }
    all
}

/// Whether C is a disk that isn't in the layout and has nothing USED on it, or
/// what was mounted by hand from one, and the page tells of it: with the log by
/// its name, without it that nobody knows.
fn beside(said: &Said, c: &Change, used: &BTreeSet<&str>) -> bool {
    let Some(old) = c.old.as_ref().filter(|_| c.new.is_none()) else {
        return false;
    };
    let (names, unknown) = match c.kind.as_str() {
        "/storage/disks/*" => {
            let parts = old.arr_at(&["partitions"]).iter().chain([old]);
            let names = parts.filter_map(|p| p.get_str("name")).collect();
            (names, "whether the machine had more disks")
        }
        "/storage/mounts/*" | "/storage/backup_sources/*" => {
            let names: Vec<&str> = old.get_str("device").into_iter().collect();
            (names, "whether something was mounted")
        }
        _ => return false,
    };
    let told = |disk: &str| {
        let mut notes = said.notes.iter().filter(|n| n.0 == "disk_left_out");
        let of = |text: &str| text.starts_with(|c: char| ": (".contains(c));
        notes.any(|n| n.1.strip_prefix(disk).is_some_and(of))
    };
    let disk = |n: &str| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let mut open = said.open.iter().filter(|o| o.0 == "not_mounted");
    !names.is_empty()
        && !names.iter().any(|n| used.contains(n))
        && (names.iter().any(|n| told(n) || told(&disk(n))) || open.any(|o| o.1.contains(unknown)))
}

/// Whether C is the free space of a file system, and nearly as it was.
fn nearly(c: &Change) -> bool {
    let number = |v: &Option<Value>| v.as_ref().and_then(Value::as_u64);
    match (number(&c.new), number(&c.old)) {
        (Some(a), Some(b)) if c.kind.ends_with("/content/free_blocks") => {
            a.abs_diff(b) <= a.max(b) / 10
        }
        _ => false,
    }
}

/// The kinds of value that a dump has and a layout never has, and why that is
/// no difference in what is restored.  A short name for the longer paths:
/// `short`.
pub(super) const NEVER: [(&str, &str); 9] = [
    (
        "the same in other words, or a sum of what the layout has",
        "device/kind device/path device/size device/partitions device/logical_sector_size \
         device/dm/lv_uuid device/dm/vg_uuid device/dm/dm_uuid part/path part/type_name \
         part/size_bytes part/start_bytes part/end_lba part/extended part/logical \
         table/sector_size content/size_bytes content/usage \
         content/version content/revision content/format_version content/version_flags \
         content/vg_name content/vg_uuid content/device_size /storage/swaps/*/device \
         /storage/btrfs/*/label /storage/btrfs/*/features /storage/btrfs/*/mounted_subvolumes \
         /storage/btrfs/*/default_subvolume/path /storage/btrfs/*/default_subvolume/top_level \
         /storage/swaps/*/size_bytes /storage/mounts/*/size_bytes /storage/topology \
         /os/pretty_name /boot/loader/evidence \
         /storage/lvm/volume_groups/*/logical_volumes/*/active_device",
    ),
    (
        "how things were on the day of the dump",
        "/generated /tool /warnings device/devno device/holders device/links \
         device/mounted_at device/slaves device/read_only part/devno part/holders part/links \
         part/mounted_at part/matches_kernel table/backup_header table/primary_header_ok \
         table/problems table/backup_at_end content/free_inodes content/state \
         content/has_errors content/bad_pages content/mkfs_time content/last_mounted_on \
         content/creator_os content/bytes_used content/generation /storage/btrfs/*/mounted \
         /storage/btrfs/*/default_subvolume/gen /storage/btrfs/*/space \
         /boot/cmdline/storage/rootflags \
         /storage/mounts/*/available_bytes /storage/mounts/*/used_bytes \
         /storage/mounts/*/devno /storage/mounts/*/root /storage/mounts/*/super_options \
         /storage/swaps/*/used_bytes /boot/efi/boot_current /boot/efi/loader_interface \
         /boot/efi/shim_variables /os/kernel_version /boot/cmdline/raw /boot/cmdline/words \
         /boot/cmdline/storage/BOOT_IMAGE /boot/cmdline/storage/ro /boot/cmdline/storage/root \
         /boot/cmdline/storage/resume /boot/cmdline/storage/rd.lvm.lv content/inodes \
         /storage/swaps/*/priority /storage/sys_tz_minuteswest",
    ),
    (
        "that the dump has looked for file systems that another mount hid.  Mondo's records \
         can't tell whether one was hidden, so a layout must not say that none was",
        "/storage/covered_by_recorded",
    ),
    (
        "which directories a backup of bko-holt's own would have",
        "/storage/physical_root /storage/backup_sources",
    ),
    (
        "the old machine's; the new one has its own",
        "/host/dmi /host/virtualization /firmware/efi_arch /firmware/efivars_readable /firmware/platform_size \
         /firmware/secure_boot /firmware/setup_mode device/discard \
         device/physical_sector_size device/removable device/rotational device/transport \
         device/vendor /storage/other_devices /boot/efi/timeout_seconds",
    ),
    (
        "in a file that comes back as it was",
        "/host/machine_id /keyboard /time /os/debian_version /boot/kernel_cmdline_file /boot/systemd_boot \
         /boot/packages /boot/loader/package /boot/loader/shim_package \
         /boot/esps/*/contents/debian_grub_stub /boot/grub/debconf /boot/grub/grubenv \
         /boot/grub/installed_platforms /boot/grub/grub_cfg/default_initrd \
         /boot/grub/grub_cfg/default_linux /boot/grub/grub_cfg/entries \
         /boot/grub/grub_cfg/modules /boot/grub/grub_cfg/search_uuids \
         /boot/grub/default_grub/GRUB_CMDLINE_LINUX \
         /boot/grub/default_grub/GRUB_CMDLINE_LINUX_DEFAULT \
         /boot/grub/default_grub/GRUB_DEFAULT /boot/grub/default_grub/GRUB_DISABLE_MEMTEST \
         /boot/grub/default_grub/GRUB_DISABLE_OS_PROBER \
         /boot/grub/default_grub/GRUB_DISABLE_RECOVERY \
         /boot/grub/default_grub/GRUB_DISABLE_SUBMENU \
         /boot/grub/default_grub/GRUB_ENABLE_BLSCFG /boot/grub/default_grub/GRUB_GFXMODE \
         /boot/grub/default_grub/GRUB_RECORDFAIL_TIMEOUT \
         /boot/grub/default_grub/GRUB_SERIAL_COMMAND /boot/grub/default_grub/GRUB_TERMINAL \
         /boot/grub/default_grub/GRUB_THEME /boot/grub/default_grub/GRUB_TIMEOUT \
         /boot/grub/default_grub/GRUB_TIMEOUT_STYLE \
         /boot/initramfs/compress /boot/initramfs/modules \
         /boot/initramfs/crypttab_in_initramfs /boot/kernels/symlinks \
         /boot/kernels/installed/*/config /boot/kernels/installed/*/initrd_bytes \
         /boot/kernels/installed/*/modules_installed /boot/kernels/installed/*/vmlinuz_bytes \
         /storage/mdadm_conf",
    ),
    (
        "made by the tool that makes the thing, from its size and place",
        "boot_code/first_bytes boot_code/grub_boot_drive boot_code/grub_core_in \
         boot_code/grub_core_lba boot_code/grub_core_present boot_code/post_mbr_gap \
         table/backup_lba table/entries_lba table/header_size table/last_usable_lba \
         table/revision table/protective_mbr content/ag_blocks content/ag_count content/backup_boot_sector \
         content/cluster_size content/clusters content/data_area_offset \
         content/descriptor_size content/fat_sectors content/first_data_block \
         content/fsinfo_sector content/heads content/hidden_sectors \
         content/inodes_per_group content/sectors_per_track \
         content/journal_inode content/label_sector content/last_page content/log_blocks \
         content/metadata_areas content/oem_name content/orphan_file_blocks \
         content/reserved_gdt_blocks \
         content/root_cluster content/total_sectors content/log_incompat_features \
         content/segments content/segment_count",
    ),
    (
        "new, and a note says so or nothing goes by it",
        "part/uuid content/hash_seed content/device",
    ),
    (
        "none here; where there is one the backup is refused, or a note names it",
        "/storage/btrfs /storage/crypttab /storage/loop_devices /storage/md_arrays \
         /storage/xfs_external_logs /storage/zfs",
    ),
];

/// What a layout never has either, but `load` or the tool it runs makes: with
/// this value, unless told another one.  Mondo doesn't record any of these, so
/// a machine with another value gets this one.
pub(super) const ORDINARY: [(&str, &str); 27] = [
    ("table/entry_count", "128"),
    ("table/entry_size", "128"),
    ("content/errors_behavior", r#""continue""#),
    ("content/default_hash", r#""half_md4""#),
    ("content/flex_bg_size", "16"),
    ("content/min_extra_isize", "32"),
    ("content/want_extra_isize", "32"),
    ("content/imax_pct", "25"),
    ("content/dir_block_size", "4096"),
    ("content/inode_size", "512"),
    ("content/sector_size", "512"),
    ("content/stripe_unit", "0"),
    ("content/stripe_width", "0"),
    ("content/log_internal", "true"),
    ("content/log_sector_size", "0"),
    ("content/log_stripe_unit", "1"),
    ("content/realtime_blocks", "0"),
    ("content/realtime_extent_size", "1"),
    ("content/fats", "2"),
    ("content/media", r#""0xf8""#),
    ("content/reserved_sectors", "32"),
    ("content/num_devices", "1"),
    ("content/stripe_size", "4096"),
    ("nilfs2/inode_size", "128"),
    ("f2fs/blocks_per_segment", "512"),
    ("content/segments_per_section", "1"),
    ("content/sections_per_zone", "1"),
];

/// KIND as `NEVER` and `ORDINARY` have it.
pub(super) fn short(kind: &str) -> String {
    const PLACES: [(&str, &str); 7] = [
        ("/storage/disks/*/partitions/*/content/", "content/"),
        ("/storage/dm_devices/*/content/", "content/"),
        ("/storage/disks/*/partition_table/", "table/"),
        ("/storage/disks/*/boot_code/", "boot_code/"),
        ("/storage/disks/*/partitions/*/", "part/"),
        ("/storage/disks/*/", "device/"),
        ("/storage/dm_devices/*/", "device/"),
    ];
    let mut all = PLACES.iter();
    let found = all.find_map(|(p, s)| Some(format!("{s}{}", kind.strip_prefix(p)?)));
    found.unwrap_or_else(|| kind.into())
}

/// A dump of bko-holt's as a layout would say the same.
pub(super) fn as_layout(mut dump: Value) -> Value {
    let words = |v: &Value, k: &str| -> Vec<String> {
        let all = v.get_str(k).unwrap_or_default().split(',');
        all.map(Into::into).collect()
    };
    let machine = dump.at(&["os", "architecture"]).cloned();
    set(&mut dump, "/os/architecture", Value::Null);
    if let Some(os) = dump.at_mut(&["os"]) {
        os.put("machine", machine.unwrap());
    }
    // The firmware's other entries aren't the system's, and `efi_entry` tells
    // that the number is new.
    if let Some(efi) = dump.at_mut(&["boot", "efi"]) {
        if let Some(all) = efi.at_mut(&["entries"]).and_then(Value::as_array_mut) {
            all.retain(|e| e.get_str("file").is_some());
            for e in all {
                set(e, "/number", "0000");
            }
            efi.put("boot_order", vec!["0000"]);
        }
    }
    // mkfs.fat takes the disk's sectors by itself.
    let disks = dump.at_mut(&["storage", "disks"]);
    for d in disks.and_then(Value::as_array_mut).into_iter().flatten() {
        // An MBR without a program is none, and a GPT has no such flag.
        let code = |k| d.at(&["boot_code", k]);
        let none = code("kind").and_then(Value::as_str) == Some("none");
        if none && code("code_b64").is_none_or(Value::is_null) {
            set(d, "/boot_code", Value::Null);
        }
        if d.str_at(&["partition_table", "type"]) == Some("gpt") {
            let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
            for p in parts.into_iter().flatten() {
                if p.get("bootable").is_none_or(Value::is_null) {
                    p.put("bootable", false);
                }
            }
        }
        let sector = d.get("logical_sector_size").cloned();
        let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
        for p in parts.into_iter().flatten() {
            if sector.is_some() && p.at(&["content", "bytes_per_sector"]) == sector.as_ref() {
                set(p, "/content/bytes_per_sector", Value::Null);
            }
        }
    }
    for list in ["disks", "dm_devices"] {
        let all = dump.at_mut(&["storage", list]);
        for d in all.and_then(Value::as_array_mut).into_iter().flatten() {
            unmounted(d);
            let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
            parts.into_iter().flatten().for_each(unmounted);
        }
    }
    trees(&mut dump);
    if dump.str_at(&["os", "version_codename"]) == Some("") {
        set(&mut dump, "/os/version_codename", Value::Null);
    }
    // GRUB's `en@quot.mo` looks like a mail address, so the dumps of the corpus
    // have seven files of one name.
    let esps = dump.at_mut(&["boot", "esps"]);
    for e in esps.and_then(Value::as_array_mut).into_iter().flatten() {
        let files = e.at_mut(&["contents", "files"]);
        if let Some(files) = files.and_then(Value::as_array_mut) {
            let mut seen = BTreeSet::new();
            files.retain(|f| {
                let path = f.get_str("path").unwrap_or_default();
                !path.contains("-at-redacted") || seen.insert(path.to_string())
            });
        }
    }
    // `mount` has the file system's own options after the mount's.
    let mounts = dump.at_mut(&["storage", "mounts"]);
    for m in mounts.and_then(Value::as_array_mut).into_iter().flatten() {
        let mut all = words(m, "options");
        for w in words(m, "super_options") {
            if !all.contains(&w) {
                all.push(w);
            }
        }
        set(m, "/options", all.join(","));
    }
    dump
}

/// Each btrfs of DUMP as a layout has it: its subvolumes by their path from the top
/// level, and without what says how it was used, or that nobody can turn off.
fn trees(dump: &mut Value) {
    const TOP: &str = "<FS_TREE>/";
    const NOT: [&str; 5] = [
        "mixed_backref",
        "big_metadata",
        "compress_zstd",
        "default_subvol",
        "free_space_tree_valid",
    ];
    let all = dump.at_mut(&["storage", "btrfs"]);
    for b in all.and_then(Value::as_array_mut).into_iter().flatten() {
        let list = b.at_mut(&["subvolumes"]).and_then(Value::as_array_mut);
        for s in list.into_iter().flatten() {
            let path = s.get_str("path").unwrap_or_default();
            let path = path.strip_prefix(TOP).unwrap_or(path).to_string();
            set(s, "/path", path);
        }
    }
    let mut of = |list: &str| {
        let all = dump.at_mut(&["storage", list]);
        for d in all.and_then(Value::as_array_mut).into_iter().flatten() {
            unlisted(d, &NOT);
            let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
            parts.into_iter().flatten().for_each(|p| unlisted(p, &NOT));
        }
    };
    of("disks");
    of("dm_devices");
}

/// The btrfs on D, a dump's device, without the features in NOT.
fn unlisted(d: &mut Value, not: &[&str]) {
    if d.str_at(&["content", "type"]) != Some("btrfs") {
        return;
    }
    for key in ["features", "compat_ro_features"] {
        let list = d.at_mut(&["content", key]).and_then(Value::as_array_mut);
        if let Some(all) = list {
            all.retain(|f| !f.as_str().is_some_and(|f| not.contains(&f)));
        }
    }
}

/// Where OURS has a disk of OLD with sectors of another size, which is a
/// difference by itself, the places on it in OLD in sectors of that size: whether
/// they are the same goes by the bytes.
pub(super) fn in_sectors_of(ours: &Value, old: &mut Value) {
    let size = |d: &Value| d.get_u64("logical_sector_size");
    let sizes = ours.arr_at(&["storage", "disks"]).iter();
    let sizes: BTreeMap<_, _> = sizes.map(|d| (d.get_str("name"), size(d))).collect();
    let put = |v: &mut Value, keys: &[&str], from: u64, to: u64| {
        for k in keys {
            let bytes = v.get_u64(k).map(|n| n * from);
            if let Some(n) = bytes.filter(|n| from != to && n % to == 0) {
                v.put(k, n / to);
            }
        }
    };
    let mut first = None;
    let disks = old.at_mut(&["storage", "disks"]);
    for d in disks.and_then(Value::as_array_mut).into_iter().flatten() {
        let new = sizes.get(&d.get_str("name")).copied().flatten();
        let (Some(to), Some(from)) = (new, size(d)) else {
            continue;
        };
        first.get_or_insert((from, to));
        if let Some(t) = d.at_mut(&["partition_table"]) {
            put(t, &["first_usable_lba"], from, to);
        }
        let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut);
        for p in parts.into_iter().flatten() {
            put(p, &["start_lba", "sectors"], from, to);
        }
    }
    // The firmware's entries don't say which disk; none of the machines has
    // disks of both kinds.
    let entries = old.at_mut(&["boot", "efi", "entries"]);
    for e in entries.and_then(Value::as_array_mut).into_iter().flatten() {
        if let (Some(p), Some((from, to))) = (e.at_mut(&["partition"]), first) {
            put(p, &["start_lba", "sectors"], from, to);
        }
    }
}

/// The content of D, a dump's device, as after `umount`: while it is mounted, the
/// superblock says so among the features.
fn unmounted(d: &mut Value) {
    let features = d.at_mut(&["content", "features"]);
    if let Some(all) = features.and_then(Value::as_array_mut) {
        all.retain(|f| !matches!(f.as_str(), Some("needs_recovery" | "orphan_present")));
    }
}

/// The kind of every value in V, with the types of file systems.
fn every_kind(v: &Value, at: String, out: &mut BTreeSet<String>) {
    let of = type_of(v);
    for (k, v) in v.as_object().into_iter().flatten() {
        every_kind(v, one_step(&at, of, k), out);
    }
    for v in v.as_array().into_iter().flatten() {
        every_kind(v, one_step(&at, None, "*"), out);
    }
    out.insert(at);
}
