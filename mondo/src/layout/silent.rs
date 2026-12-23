//! Never silent: whatever is removed from a backup or damaged in it, the
//! result is a refusal, the same layout, or an open point that names each
//! value that changed.  docs/design/mondo-testing.md, "Never silent".

use super::gather::{Backup, fixture};
use super::logfile::{self, Log};
use super::show::type_name;
use super::testing::set;
use super::{Answers, Bad, Found, Names, Note, Small, Stop, facts, homes, make, names};
use crate::entry::show;
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A value that is another one than in the layout it is held against.
#[derive(Debug, Clone)]
struct Change {
    /// Where it is in the new layout.  Of one that isn't in it, the list or
    /// the object it was in.
    path: String,
    /// `path` with a `*` for each place in a list: what kind of value it is.
    kind: String,
    /// For people: `vda2`, `/boot`.
    of: String,
    old: Option<Value>,
    new: Option<Value>,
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

/// Every value in which NEW isn't OLD.
fn walk(new: Option<&Value>, old: Option<&Value>, at: (&str, &str, &str), out: &mut Vec<Change>) {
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
        if n.compact() == o.compact() {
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
fn by_name(v: &Value) -> Value {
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
fn value<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    v.at(&path.split('/').skip(1).collect::<Vec<_>>())
}

fn changes(new: &Value, old: &Value) -> Vec<Change> {
    let mut out = Vec::new();
    let (new, old) = (by_name(new), by_name(old));
    walk(Some(&new), Some(&old), ("", "", ""), &mut out);
    let own = |c: &Change| !c.kind.starts_with("/mondo") && c.kind != "/format";
    out.retain(own);
    out
}

/// Whether TEXT has V, in one of the ways a page writes it.
fn says(text: &str, v: &Value, kind: &str) -> bool {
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
struct Said {
    open: Vec<(String, String, Vec<String>)>,
    notes: Vec<(String, String)>,
}

impl Said {
    fn of(v: &Value) -> Self {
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
    fn new_to(mut self, before: &Self) -> Self {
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
fn mute(v: &Value) -> Vec<String> {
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

/// A kind of value whose change a note may tell of: the note must have the new
/// value, and not be there without the damage.
const NOTED: [(&str, &str); 1] = [
    // The note says that nothing has it.  A wrong one costs the first start
    // half a minute; the file comes back as it is in any case.
    ("/boot/initramfs/resume", "not_found"),
];

/// Where nobody could notice: how the source was changed, the source, the kind
/// of value, and why.
///
/// `missing`: a file that many systems don't have, and that isn't in the
/// restored system either, so the layout is right about it.  `damaged`: the
/// source is the only one that has the value, and what it says after the damage
/// is as good as what it said before.  No entry is for a source that can't be
/// read: that is always told.
const QUIET: [(&str, &str, &str); 26] = [
    (
        "missing file etc/initramfs-tools/conf.d/resume",
        "/boot/initramfs/resume",
        "a system without the file is no odd one, and the restored one has none either",
    ),
    (
        "missing file boot/efi/EFI/ubuntu/shimx64.efi",
        "/boot/esps/*/contents/files/*",
        "`efi_shim` says that it is missing",
    ),
    (ESP_EXTRA[0], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[1], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[2], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[3], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[4], ESP_FILES, NOT_NEEDED),
    (
        "missing file boot/efi/EFI/",
        "/boot/esps/*/contents/files/*/same_as",
        "the other file, that it was a copy of, is the missing one",
    ),
    (
        "damaged file etc/hostname",
        "/host/hostname",
        "another name; the restored file has it too",
    ),
    (
        "damaged file etc/default/grub",
        "/boot/grub/default_grub/GRUB_DISTRIBUTOR",
        "another text; the restored file has it too",
    ),
    (
        "damaged file etc/default/grub",
        MAY_BE_LOST,
        "a system without the line is no odd one, the restored file has none either, `load` \
         doesn't use it, and other sources say that no disk was encrypted",
    ),
    (
        "damaged record tmp/mountlist.txt",
        "/storage/dm_devices/*/content/uuid",
        "another UUID of a volume that fstab and the command line have by its name: nothing \
         looks for it",
    ),
    (
        "damaged file usr/lib/os-release",
        "/os/version_codename",
        "another word; the restored file has it too",
    ),
    (
        "damaged file usr/lib/os-release",
        "/os/version_id",
        "another number after the dot; the restored file has it too",
    ),
    (
        "damaged log",
        "/storage/disks/*/partitions/*/content/free_blocks",
        "`df`'s numbers still agree with each other, to one part in a hundred",
    ),
    (
        "damaged log",
        "/storage/disks/*/partitions/*/content/reserved_blocks",
        "`df`'s numbers still agree with each other, to one part in a hundred",
    ),
    (
        "damaged log",
        "/storage/mounts/*/options",
        "the options in force; every word may be one",
    ),
    (
        "damaged log",
        "/storage/disks/*/partition_table/disk_guid",
        "another GUID: the backup has it nowhere else",
    ),
    (LVM_FILE, "/storage/lvm/volume_groups/*/id", LVM_ID),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/id",
        LVM_ID,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/creation_host",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/creation_time",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/creation_host",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/creation_time",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/max_pv",
        "another limit that the group keeps to",
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/physical_volumes/*/device_hint",
        "a hint that LVM itself doesn't go by: `device` is by the id",
    ),
];
/// The one value that is as good as before when it is lost from a damaged file.
const MAY_BE_LOST: &str = "/boot/grub/default_grub/GRUB_ENABLE_CRYPTODISK";
const ESP_FILES: &str = "/boot/esps/*/contents/files/*";
/// Neither shim nor GRUB: all others on the ESP are told of.
const ESP_EXTRA: [&str; 5] = [
    // Only for the keys of a machine's owner, and to make lost entries again.
    "missing file boot/efi/EFI/BOOT/mmx64.efi",
    "missing file boot/efi/EFI/ubuntu/mmx64.efi",
    "missing file boot/efi/EFI/BOOT/fbx64.efi",
    // shim again, for firmware without an entry; and the entry's name.
    "missing file boot/efi/EFI/BOOT/BOOTX64.EFI",
    "missing file boot/efi/EFI/ubuntu/BOOTX64.CSV",
];
const NOT_NEEDED: &str = "it doesn't come back, and the entry that is made starts without it";
const LVM_FILE: &str = "damaged file etc/lvm/backup/";
const LVM_ID: &str = "another id in LVM's own form; no other record has it";
const LVM_MADE: &str = "who made it and when, which only `lvs` shows";

/// The entries of `NOTED` and `QUIET` that some run needed.
type Used = BTreeSet<(&'static str, &'static str)>;

/// Whether one of the open points NOW names the value V at PATH.
fn named(now: &Said, path: &str, v: Option<&Value>, kind: &str) -> bool {
    now.open.iter().any(|(_, text, paths)| {
        let mut paths = paths.iter();
        let under = paths.any(|p| path == p || path.starts_with(&format!("{p}/")));
        under && v.is_none_or(|v| says(text, v, kind))
    })
}

/// Why the change C may stay unnamed, if there is an entry for it.
fn excused(c: &Change, new: &Said, sources: &[&str]) -> Option<(&'static str, &'static str)> {
    let some = |v: &Option<Value>| v.as_ref().is_some_and(|v| !v.is_null());
    let noted = NOTED.iter().find(|(kind, code)| {
        let mut notes = new.notes.iter().filter(|n| n.0 == *code);
        let says = |v: &Value| notes.any(|n| says(&n.1, v, kind));
        c.kind == *kind && some(&c.new) && c.new.as_ref().is_some_and(says)
    });
    let quiet = QUIET.iter().find(|(source, kind, _)| {
        let from = sources.iter().any(|s| s.starts_with(source));
        // What is lost isn't another value: only what was altered can be as
        // good as before.
        let altered = some(&c.old) && some(&c.new);
        let fine = altered || source.starts_with("missing ") || *kind == MAY_BE_LOST;
        from && c.kind == *kind && fine
    });
    let quiet = quiet.map(|(source, kind, _)| (*source, *kind));
    noted.map(|(kind, code)| (*code, *kind)).or(quiet)
}

/// Everything V's page says of what isn't sure, a sentence for each point and
/// each note.
fn sentences(v: &Value) -> BTreeSet<String> {
    let text = |o: &Value, k| o.get_str(k).unwrap().to_string();
    let open = v.arr_at(&["mondo", "open"]).iter();
    let open = open.map(|o| format!("{}: {}", text(o, "what"), text(o, "why")));
    let notes = v.arr_at(&["mondo", "notes"]).iter();
    open.chain(notes.map(|n| text(n, "text"))).collect()
}

/// What a page calls SOURCE, one of `sources` without its first word: a file
/// by its last name.
fn name_on_page(source: &str) -> &str {
    match source {
        "log mounts" => "list of mounts",
        "log cmdline" => "kernel command line",
        "log swaps" => "list of swaps",
        "log mdstat" => "list of md arrays",
        "log partitions" => "/proc/partitions",
        "log df_inodes" => "df -i",
        "log fdisk" => "list of partition tables",
        _ => source.rsplit(['/', ' ']).next().unwrap(),
    }
}

/// Why a plain machine is refused when something of it is missing or can't be
/// read.  No other reason is true of it: nothing of it is encrypted or on RAID,
/// and it is none of another system's.
const REASONS: [&str; 7] = [
    "arch",
    "loader",
    "needs_answer",
    "not_understood",
    "os_unknown",
    "partial_backup",
    "unreadable",
];

/// The one encrypted device of a plain machine, there `dm-0`.  Without the list
/// of mounts it may be the system's.
const STICK: &str = "/dev/mapper/luks-7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31";

/// What is wrong with the refusal S of a plain machine with SOURCES gone or
/// unreadable.  After damage in one, anything can be true.
fn wrong_reason(s: &Stop, sources: &[&str]) -> Option<String> {
    let why = &s.why;
    let mounts = |s: &&str| s.ends_with(" log mounts");
    let named = [STICK, "/dev/dm-0 "]
        .iter()
        .any(|d| why.text.starts_with(d));
    let stick = why.code == "luks" && named && sources.iter().any(mounts);
    // Nothing is left there that would say that nothing was encrypted.
    let lists = |s: &&str| mounts(s) || s.ends_with(" log");
    let crypttab = |s: &&str| s.ends_with(" etc/crypttab");
    let unsure = why.code == "luks" && why.text.contains("GRUB_ENABLE_CRYPTODISK=y in ");
    let unsure = unsure && sources.iter().any(lists) && sources.iter().any(crypttab);
    if stick || unsure || sources.iter().any(|s| s.starts_with("damaged ")) {
        return None;
    }
    if !REASONS.contains(&why.code) {
        return Some(format!("refused as {}: {}", why.code, why.text));
    }
    let [one] = sources else { return None };
    let one = one.strip_prefix("unreadable ")?;
    let named = why.text.contains(name_on_page(one));
    (!named).then(|| format!("the refusal doesn't name it: {}", why.text))
}

/// How a run with SOURCES changed went against GOOD, the undamaged one: what
/// is wrong with it.
fn faults(
    run: &Result<Value, Stop>,
    good: &Value,
    sources: &[&str],
    used: &mut Used,
) -> Vec<String> {
    let v = match run {
        Err(s) if [make::USAGE, "self_check"].contains(&s.why.code) => {
            return vec![format!("{}: {}", s.why.code, s.why.text)];
        }
        Err(s) => return wrong_reason(s, sources).into_iter().collect(),
        Ok(v) => v,
    };
    let before = Said::of(good);
    let now = Said::of(v);
    let mut out = mute(v);
    // What the undamaged run warns of is still so, as long as the value it is
    // about is there; and one without a path is about none that could go.
    for (code, text, paths) in &before.open {
        // What isn't in the backup isn't written into the wrong file system.
        let mut dirs = sources
            .iter()
            .filter_map(|s| s.strip_prefix("missing files "));
        if *code == "not_mounted" && dirs.any(|d| text.contains(&format!("/{d}"))) {
            continue;
        }
        let here = |p: &String| {
            let same = value(v, p).is_some() && value(v, p) == value(good, p);
            same && !named(&now, p, None, "")
        };
        let still = now.open.iter().any(|p| p.0 == *code);
        if !still && (paths.is_empty() || paths.iter().any(here)) {
            out.push(format!("the open point {code} is gone"));
        }
    }
    let new = now.new_to(&before);
    // One that can't be read is named, whatever it would have changed.
    let unreadable = sources.iter().filter_map(|s| s.strip_prefix("unreadable "));
    let old = sentences(good);
    let all = sentences(v);
    let texts: Vec<&String> = all.difference(&old).collect();
    for s in unreadable {
        if !texts.iter().any(|t| t.contains(name_on_page(s))) {
            out.push(format!("nothing names the unreadable {s}"));
        }
    }
    for c in changes(v, good) {
        if named(&new, &c.path, c.new.as_ref(), &c.kind) {
            continue;
        }
        if let Some(e) = excused(&c, &new, sources) {
            used.insert(e);
            continue;
        }
        let word = |v: &Option<Value>| {
            let t = v.as_ref().map_or("-".into(), Value::compact);
            t.chars().take(70).collect::<String>()
        };
        let how = match (&c.old, &c.new) {
            (_, None) => "gone",
            (None, _) => "new",
            _ => "changed",
        };
        let (old, new) = (word(&c.old), word(&c.new));
        out.push(format!("{} ({}) {how}|{old} -> {new}", c.kind, c.of));
    }
    out
}

fn unreadable() -> Bad {
    Bad::Unreadable {
        what: "it".into(),
        why: "damaged by a test".into(),
    }
}

const SECTIONS: [&str; 9] = [
    "mounts",
    "cmdline",
    "swaps",
    "mdstat",
    "partitions",
    "df",
    "df_inodes",
    "fdisk",
    "remarks",
];

/// Whether the layout looks for NAME itself.  All others only count as files
/// below a directory, or not at all: for them their directory will do.
fn looked_for(name: &str) -> bool {
    let of_kernel = ["vmlinuz-", "config-", "System.map-"];
    let kernel = name.strip_prefix("boot/");
    names::small(name).is_some()
        || names::esp(name).is_some()
        || names::THERE.contains(&name)
        || kernel.is_some_and(|k| of_kernel.iter().any(|o| k.starts_with(o)))
        || name.contains("lib/modules/")
        || homes::mark(name).is_some()
        || homes::fscrypt(name).is_some()
}

/// Every source that `gather` reads for B, `missing` and, where it is read,
/// `unreadable`.  A field that is new in `Backup`, `Log` or `Names` must get
/// its place here before this compiles.  EACH: every file by itself.
fn sources(b: &Backup, each: bool) -> Vec<String> {
    let Backup {
        serial: _,
        made: _,
        records,
        log,
        names: Names { kept, below, bigs },
        files,
        loaders,
        dirs,
        notes,
    } = b;
    let Log {
        mounts: _,
        cmdline: _,
        swaps: _,
        mdstat: _,
        partitions: _,
        df: _,
        df_inodes: _,
        fdisk: _,
        include: _,
        exclude: _,
        excluded: _,
    } = log;
    assert!(notes.is_empty());
    // They go with their directory.
    assert!(bigs.keys().all(|d| below.contains_key(d)));
    let mut read = files.keys().chain(loaders.keys());
    assert!(read.all(|n| kept.contains_key(n) && looked_for(n)));

    let mut all = BTreeSet::new();
    let mut add = |what: &str, both: bool| {
        all.insert(format!("missing {what}"));
        if both {
            all.insert(format!("unreadable {what}"));
        }
    };
    for what in ["serial", "made"] {
        add(what, false);
    }
    add("log", true);
    for s in SECTIONS {
        add(&format!("log {s}"), s != "remarks");
    }
    for n in records.keys() {
        add(&format!("record {n}"), true);
    }
    for n in kept.keys() {
        if each || looked_for(n) {
            let read = files.contains_key(n) || loaders.contains_key(n);
            add(&format!("file {n}"), read);
        }
        if let Some((dir, _)) = n.rsplit_once('/').filter(|_| !looked_for(n)) {
            add(&format!("files {dir}"), false);
        }
    }
    for n in below.keys().chain(dirs) {
        add(&format!("files {n}"), false);
    }
    // There, but not to be read, where the machine itself had none.
    let mut all: Vec<String> = all.into_iter().collect();
    let more = names::SMALL.iter().filter(|n| !kept.contains_key(**n));
    all.extend(more.map(|n| format!("unreadable file {n}")));
    all
}

/// B without SOURCE, one of `sources`.
fn without(b: &mut Backup, source: &str) {
    let (how, what) = source.split_once(' ').unwrap();
    let (of, name) = what.split_once(' ').unwrap_or((what, ""));
    let missing = how == "missing";
    let small = || {
        if missing {
            Small::Absent
        } else {
            Small::Unreadable("damaged by a test".into())
        }
    };
    let section = || {
        if missing {
            Found::Absent
        } else {
            Found::Bad(unreadable())
        }
    };
    match (of, name) {
        ("serial", _) => b.serial = None,
        ("made", _) => b.made = None,
        ("record", n) => drop(b.records.insert(n.into(), small())),
        ("log", "") => {
            b.log = Log::default();
            // As `gather` does it.
            b.notes.push(Note {
                code: "no_log",
                text: "Mondo's log can't be read".into(),
            });
        }
        ("log", "mounts") => b.log.mounts = section(),
        ("log", "cmdline") => b.log.cmdline = section(),
        ("log", "swaps") => b.log.swaps = section(),
        ("log", "mdstat") => b.log.mdstat = section(),
        ("log", "partitions") => b.log.partitions = section(),
        ("log", "df") => b.log.df = section(),
        ("log", "df_inodes") => b.log.df_inodes = section(),
        ("log", "fdisk") => b.log.fdisk = section(),
        ("log", "remarks") => {
            (b.log.include, b.log.exclude) = (None, None);
            b.log.excluded.clear();
        }
        ("file", n) if !missing => {
            b.names.kept.entry(n.into()).or_insert(Some(1));
            if names::small(n).is_some() {
                b.files.insert(n.into(), small());
            }
            b.loaders.remove(n);
        }
        ("file", n) => forget(b, n),
        ("files", dir) => {
            let under = format!("{dir}/");
            let own = |n: &str| dir.is_empty() || n == dir || n.starts_with(&under);
            let all: Vec<_> = b.names.kept.keys().filter(|n| own(n)).cloned().collect();
            for n in all {
                forget(b, &n);
            }
            let counts = b.names.below.iter_mut();
            counts.filter(|(d, _)| own(d)).for_each(|(_, n)| *n = 0);
            b.names.bigs.retain(|d, _| !own(d));
        }
        _ => panic!("{source}"),
    }
}

/// The file NAME isn't in B's lists.
fn forget(b: &mut Backup, name: &str) {
    if b.names.kept.remove(name).is_none() {
        return;
    }
    b.files.remove(name);
    b.loaders.remove(name);
    b.dirs.remove(name);
    let mut dir = name;
    loop {
        dir = dir.rsplit_once('/').map_or("", |(up, _)| up);
        if let Some(n) = b.names.below.get_mut(dir) {
            *n = n.saturating_sub(1);
            return;
        }
        if dir.is_empty() {
            return;
        }
    }
}

fn made_of(b: &Backup) -> Result<Value, Stop> {
    make::make(&facts::read(b), &Answers::default())
}

/// What went wrong, and how often; which entries of `QUIET` were needed; how
/// many runs there were.
#[derive(Default)]
struct Tally {
    wrong: BTreeMap<String, (usize, String)>,
    used: Used,
    runs: usize,
}

impl Tally {
    /// One run of B, with SOURCES changed.  HOW says more of it, if there is
    /// more.
    fn run(&mut self, b: &Backup, good: &Value, sources: &[&str], how: impl Fn() -> String) {
        self.runs += 1;
        for f in faults(&made_of(b), good, sources, &mut self.used) {
            let (what, example) = f.split_once('|').unwrap_or((&f, ""));
            let text = format!("{}: {what}", sources.join(" + "));
            let example = || format!("{example}{}", how());
            let e = self.wrong.entry(text).or_insert_with(|| (0, example()));
            e.0 += 1;
        }
    }

    /// T, of the machine NAME, too.
    fn add(&mut self, name: &str, t: Self) {
        let wrong = t.wrong.into_iter();
        self.wrong
            .extend(wrong.map(|(k, n)| (format!("{name}: {k}"), n)));
        self.used.extend(t.used);
        self.runs += t.runs;
    }

    /// There must have been runs, and nothing wrong.
    fn end(&self, name: &str) {
        assert!(self.runs > 50, "{name}: {} runs", self.runs);
        assert!(self.wrong.is_empty(), "{name}: {:#?}", self.wrong);
    }
}

/// Every source gone and unreadable, by itself.
fn one_gone(b: &Backup, each: bool) -> Tally {
    let good = made_of(b).unwrap();
    let mut t = Tally::default();
    for s in sources(b, each) {
        let mut c = b.clone();
        without(&mut c, &s);
        t.run(&c, &good, &[&s], String::new);
    }
    t
}

/// Whether A, a source gone, takes with it what B is about.
fn undoes(a: &str, b: &str) -> bool {
    let what = |s: &str| s.split_once(' ').map(|(_, what)| what.to_string());
    let below = a.strip_prefix("missing files ");
    let file = b.strip_prefix("unreadable file ");
    let in_it = |d: &str| file.is_some_and(|f| f.starts_with(&format!("{d}/")));
    let of_log = what(a).as_deref() == Some("log") && b.contains(" log ");
    what(a) == what(b) || below.is_some_and(in_it) || of_log
}

/// Every STEP-th pair of sources gone or unreadable.
fn two_gone(b: &Backup, step: usize) -> Tally {
    let good = made_of(b).unwrap();
    let all = sources(b, false);
    let mut t = Tally::default();
    let mut n = 0;
    for (i, one) in all.iter().enumerate() {
        let mut first = b.clone();
        without(&mut first, one);
        for other in all[..i]
            .iter()
            .filter(|o| !undoes(o, one) && !undoes(one, o))
        {
            n += 1;
            if n % step == 0 {
                let mut c = first.clone();
                without(&mut c, other);
                t.run(&c, &good, &[one, other], String::new);
            }
        }
    }
    t
}

/// The first line in which TEXT and BAD aren't the same.
fn first_change(text: &[u8], bad: &[u8]) -> String {
    let line = |t: &[u8], n| {
        let l = t.split(|&b| b == b'\n').nth(n);
        l.map_or("the end".into(), show)
    };
    let mut n = 0;
    let (mut a, mut b) = (text.split(|&b| b == b'\n'), bad.split(|&b| b == b'\n'));
    while let (Some(a), Some(b)) = (a.next(), b.next()) {
        if a != b {
            break;
        }
        n += 1;
    }
    format!(" (line {}: {} -> {})", n + 1, line(text, n), line(bad, n))
}

/// Every STEP-th way to damage each source of B; LOG is its log, whole.
fn damaged(b: &Backup, log: Option<Vec<u8>>, step: usize) -> Tally {
    let good = made_of(b).unwrap();
    let small = |m: &BTreeMap<String, Small>, of: &str| -> Vec<(String, Vec<u8>)> {
        let bytes = m.iter().filter_map(|(n, s)| match s {
            Small::Bytes(b) => Some((format!("damaged {of} {n}"), b.clone())),
            _ => None,
        });
        bytes.collect()
    };
    let mut all = small(&b.records, "record");
    all.extend(small(&b.files, "file"));
    all.extend(log.map(|l| ("damaged log".into(), l)));
    let (mut t, mut n) = (Tally::default(), 0);
    for (source, text) in all {
        fixture::damaged(&text, |bad| {
            n += 1;
            if n % step != 0 {
                return;
            }
            let how = first_change(&text, &bad);
            let mut c = b.clone();
            let mut words = source.splitn(3, ' ').skip(1);
            let (of, name) = (words.next().unwrap(), words.next().unwrap_or(""));
            match of {
                "record" => drop(c.records.insert(name.into(), Small::Bytes(bad))),
                "file" => drop(c.files.insert(name.into(), Small::Bytes(bad))),
                _ => c.log = logfile::read(&mut bad.as_slice()).unwrap_or_default(),
            }
            t.run(&c, &good, &[&source], || how.clone());
        });
    }
    t
}

/// Adds TEXT to the file or record NAME of each of ALL that has it.
fn add_to(all: [&mut BTreeMap<String, Small>; 2], name: &str, text: &str) {
    for m in all {
        if let Some(Small::Bytes(b)) = m.get_mut(name) {
            b.extend(text.as_bytes());
        }
    }
}

fn add_lines(section: &mut Found<Vec<u8>>, text: &str) {
    if let Found::Here(t) = section {
        t.extend(text.as_bytes());
    }
}

fn swap_text(m: &mut BTreeMap<String, Small>, name: &str, from: &str, to: &str) {
    let Some(Small::Bytes(b)) = m.get_mut(name) else {
        panic!("{name}");
    };
    let text = String::from_utf8(b.clone()).unwrap();
    assert!(text.contains(from), "{name}: {from}");
    *b = text.replace(from, to).into();
}

/// Machines with what the three don't have, and their open points: those
/// without a path, and lines of fstab for what isn't made.
fn others() -> Vec<(&'static str, Backup, &'static [&'static str])> {
    let mut all = Vec::new();

    let mut b = fixture::load("deb");
    let mount = "/home/.ecryptfs/ann/.Private on /home/ann type ecryptfs (rw,nosuid)\n\
                 /home/bob/.vault on /home/bob/Vault type fuse.gocryptfs (rw,nosuid)\n";
    add_lines(&mut b.log.mounts, mount);
    for n in ["home/.ecryptfs/ann", "home/bob/.vault/gocryptfs.conf"] {
        b.names.kept.insert(n.into(), Some(1));
    }
    all.push((
        "encrypted homes",
        b,
        &["ext_features", "encrypted_home"][..],
    ));

    // Opened by hand, for the ISOs: the backup has nothing of it.
    let mut b = fixture::load("ubuefi");
    let name = STICK;
    let mount = format!("{name} on /mnt/work type ext4 (rw,relatime)\n");
    everywhere(
        &mut b,
        "/dev/vdb on /mnt/work type ext4 (rw,relatime)\n",
        &mount,
    );
    add_device(&mut b, name, "dm-0", 12_566_528);
    all.push(("an encrypted stick", b, &["ext_features", "efi_entry"]));

    let mut b = fixture::load("deb");
    swap_text(&mut b.files, "usr/lib/os-release", "\"12\"", "\"13\"");
    all.push(("unproven", b, &["ext_features", "system_unproven"]));

    let mut b = fixture::load("rlvm");
    let cfg = "tmp/mondorestore.cfg";
    swap_text(&mut b.records, cfg, "xattr TRUE", "xattr FALSE");
    all.push(("no labels", b, &["xfs_features", "no_labels"]));

    let mut b = fixture::load("deb");
    let id = "5dac49a0-9320-405a-8aea-000000000001";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to(
        [files, records],
        "etc/fstab",
        &format!(
            "UUID={id} /srv ext4 defaults 0 2\nLABEL=usb /mnt/usb ext4 noauto,nofail 0 0\n\
             nas:/x /mnt/nas nfs defaults 0 0\n"
        ),
    );
    let row = format!("/dev/vdc1 /srv ext4 4193280 {id}\n");
    add_to(
        [&mut b.records, &mut BTreeMap::new()],
        "tmp/mountlist.txt",
        &row,
    );
    add_lines(
        &mut b.log.mounts,
        "/dev/vdc1 on /srv type ext4 (rw,relatime)\n",
    );
    add_lines(
        &mut b.log.partitions,
        " 254       32    4194304 vdc\n 254       33    4193280 vdc1\n",
    );
    add_lines(
        &mut b.log.fdisk,
        "Disk /dev/vdc: 4 GiB, 4294967296 bytes, 8388608 sectors\n\
         Units: sectors of 1 * 512 = 512 bytes\n\
         Sector size (logical/physical): 512 bytes / 512 bytes\n\
         I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
         Disklabel type: dos\nDisk identifier: 0x6fbfc5dc\n\n\
         Device     Boot Start     End Sectors Size Id Type\n\
         /dev/vdc1        2048 8388607 8386560   4G 83 Linux\n\n",
    );
    all.push(("a disk not made", b, &["disk_left_out", "ext_features"]));

    // As elementary OS and Mageia write it on every machine.
    let mut b = fixture::load("ubuefi");
    let grub = "\nGRUB_ENABLE_CRYPTODISK=y\n";
    let own = [&mut b.files, &mut BTreeMap::new()];
    add_to(own, "etc/default/grub", grub);
    let open = &["ext_features", "efi_entry"];
    all.push(("a GRUB that may open disks", b, open));

    // A share, and `mount --bind` by fstab, each with files.
    let mut b = fixture::load("deb");
    let lines = "nas:/x /mnt/nas nfs defaults 0 0\n/srv/marks /export none bind 0 0\n";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to([files, records], "etc/fstab", lines);
    let mounts = "nas:/x on /mnt/nas type nfs4 (rw)\n/dev/vda3 on /export type ext4 (rw)\n";
    add_lines(&mut b.log.mounts, mounts);
    let row = "nas:/x nfs4 4046560 24 3820440 1% /mnt/nas\n";
    add_lines(&mut b.log.df, row);
    for (dir, files) in [("mnt/nas", 12), ("export", 5000)] {
        b.names.below.insert(dir.into(), files);
    }
    let open = &["ext_features", "not_mounted", "not_mounted"];
    all.push(("a share and a second place", b, open));

    let mut b = fixture::load("rlvm");
    let id = "UUID=ed2eba30-f65c-4d0c-a038-a32055e08142 ";
    let link = "/dev/disk/by-id/dm-name-rl_rocky10--lvm-root ";
    for m in [&mut b.files, &mut b.records] {
        swap_text(m, "etc/fstab", id, link);
    }
    all.push(("a volume by its link", b, &["xfs_features"]));
    all
}

/// FROM becomes TO in everything B says of the machine.
fn everywhere(b: &mut Backup, from: &str, to: &str) {
    let new = |t: &mut Vec<u8>| {
        if let Ok(old) = std::str::from_utf8(t) {
            *t = old.replace(from, to).into();
        }
    };
    for s in b.records.values_mut().chain(b.files.values_mut()) {
        if let Small::Bytes(t) = s {
            new(t);
        }
    }
    let log = &mut b.log;
    for s in [
        &mut log.mounts,
        &mut log.cmdline,
        &mut log.swaps,
        &mut log.mdstat,
        &mut log.partitions,
        &mut log.df,
        &mut log.df_inodes,
        &mut log.fdisk,
    ] {
        if let Found::Here(t) = s {
            new(t);
        }
    }
}

/// The file NAME of the last set, with TEXT.
fn add_file(b: &mut Backup, name: &str, text: &str) {
    b.names.kept.insert(name.into(), Some(1));
    if names::small(name).is_some() {
        b.files.insert(name.into(), Small::Bytes(text.into()));
    }
}

/// What fdisk and the kernel have of the device NAME without partitions, the
/// `dm-0` or `md0` NODE, and those after it.
fn add_device(b: &mut Backup, name: &str, node: &str, kib: u64) {
    let bytes = kib << 10;
    let text = format!(
        "Disk {name}: 1 GiB, {bytes} bytes, {} sectors\nUnits: sectors of 1 * 512 = 512 bytes\n\
         Sector size (logical/physical): 512 bytes / 512 bytes\n\
         I/O size (minimum/optimal): 512 bytes / 512 bytes\n\n",
        bytes / 512
    );
    add_lines(&mut b.log.fdisk, &text);
    let row = format!(" 254        9 {kib:10} {node}\n");
    add_lines(&mut b.log.partitions, &row);
}

/// Machines that no layout can be made of, and the code of the refusal.  All
/// sizes and places are as if nothing were special about them: no other check
/// is to stand in for the one that is missing.
#[allow(clippy::too_many_lines)]
fn refused() -> Vec<(&'static str, Backup, &'static str)> {
    let mut all = Vec::new();
    let crypttab = |b: &mut Backup, name: &str| {
        let line = format!("{name} UUID=7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31 none luks\n");
        add_file(b, "etc/crypttab", &line);
    };

    // LVM on LUKS: as Red Hat's installer names it, as Debian's, and by a
    // name that says nothing.
    for (what, name, words) in [
        (
            "LVM on luks-...",
            "luks-7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31",
            true,
        ),
        ("LVM on vda3_crypt", "vda3_crypt", false),
        ("LVM on disk-a", "disk-a", false),
        ("LVM on the mountlist's vda3", "luks-x", false),
    ] {
        let mut b = fixture::load("rlvm");
        let mapped = format!("/dev/mapper/{name}");
        let table = b.log.fdisk.clone();
        let mountlist = b.records["tmp/mountlist.txt"].clone();
        everywhere(&mut b, "/dev/vda3", &mapped);
        b.log.fdisk = table;
        if what.contains("mountlist") {
            // As a review had it, though Mindi doesn't write it so.
            b.records.insert("tmp/mountlist.txt".into(), mountlist);
        }
        let devices = "etc/lvm/devices/system.devices";
        swap_text(&mut b.files, devices, "IDTYPE=devname", "IDTYPE=crypt_uuid");
        everywhere(&mut b, "dm-1", "dm-2");
        everywhere(&mut b, "dm-0", "dm-1");
        crypttab(&mut b, name);
        add_device(&mut b, &mapped, "dm-0", 15_725_568);
        if words {
            let word = format!("rd.luks.uuid={name} rd.lvm.lv=");
            everywhere(&mut b, "rd.lvm.lv=", &word);
        }
        all.push((what, b, "luks"));
    }

    for (what, name) in [
        ("/ on vda3_crypt", "/dev/mapper/vda3_crypt"),
        ("/ on secret", "/dev/mapper/secret"),
    ] {
        let mut b = fixture::load("deb");
        let table = b.log.fdisk.clone();
        everywhere(&mut b, "/dev/vda3", name);
        everywhere(&mut b, "UUID=5dac49a0-9320-405a-8aea-f90d880a43b0", name);
        b.log.fdisk = table;
        crypttab(&mut b, name.strip_prefix("/dev/mapper/").unwrap());
        add_device(&mut b, name, "dm-0", 13_775_872);
        all.push((what, b, "luks"));
    }

    // Everything but the ESP is encrypted, and GRUB opens it.
    let mut b = fixture::load("ubuefi");
    let (name, id) = ("/dev/mapper/cr_a", "29c1c826-d4e3-460d-bc21-c0c1df419ae1");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", name);
    everywhere(&mut b, "/dev/disk/by-uuid/29c1", "UUID=29c1");
    b.log.fdisk = table;
    crypttab(&mut b, "cr_a");
    add_device(&mut b, name, "dm-0", 15_993_856);
    let search = format!("search --no-floppy --fs-uuid --set=root {id}");
    let open = format!("cryptomount -u 7e3f36a41c174e299d53a1ee94a4ba31\n{search}");
    everywhere(&mut b, &search, &open);
    add_to(
        [&mut b.files, &mut BTreeMap::new()],
        "etc/default/grub",
        "\nGRUB_ENABLE_CRYPTODISK=y\n",
    );
    add_file(&mut b, "etc/cryptsetup-keys.d/cr_a.key", "");
    all.push(("/boot on LUKS", b, "luks"));

    let mut b = fixture::load("deb");
    let (name, id) = (
        "/dev/mapper/cryptswap",
        "UUID=652d9ab8-3955-4d1b-9641-56440532510d",
    );
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", "/dev/dm-0");
    swap_text(
        &mut b.records,
        "tmp/mountlist.txt",
        "/dev/dm-0 swap swap 1999868 652d9ab8-3955-4d1b-9641-56440532510d",
        "/dev/mapper/cryptswap swap swap 1999868 ",
    );
    everywhere(&mut b, id, name);
    b.log.fdisk = table;
    crypttab(&mut b, "cryptswap");
    add_device(&mut b, name, "dm-0", 1_999_872);
    all.push(("swap on LUKS", b, "luks"));

    // Opened at login, so fstab hasn't got it.
    let mut b = fixture::load("deb");
    let mount = "/dev/mapper/ann on /home/ann type ext4 (rw,relatime)\n";
    add_lines(&mut b.log.mounts, mount);
    let row = "/dev/mapper/ann ext4 4046560 24 3820440 1% /home/ann\n";
    add_lines(&mut b.log.df, row);
    b.names.below.insert("home/ann".into(), 400);
    crypttab(&mut b, "ann");
    add_device(&mut b, "/dev/mapper/ann", "dm-0", 4_194_304);
    all.push(("/home/ann on LUKS", b, "luks"));

    // Open, but nothing on it was mounted; and one that wasn't even open.
    let mut b = fixture::load("deb");
    crypttab(&mut b, "secret");
    add_device(&mut b, "/dev/mapper/secret", "dm-0", 4_194_304);
    all.push(("an idle one", b, "luks"));

    let mut b = fixture::load("deb");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda3", "/dev/md0");
    b.log.fdisk = table;
    everywhere(&mut b, "28G 83 Linux", "28G fd Linux raid autodetect");
    everywhere(&mut b, "insmod part_msdos", "insmod mdraid1x");
    let conf = "ARRAY /dev/md0 metadata=1.2 UUID=7e3f36a4:1c174e29:9d53a1ee:94a4ba31\n";
    add_file(&mut b, "etc/mdadm/mdadm.conf", conf);
    b.log.mdstat = Found::Here(
        "Personalities : [raid1] \nmd0 : active raid1 vda3[0] vdc3[1]\n      13775872 blocks \
         super 1.2 [2/2] [UU]\n\nunused devices: <none>\n"
            .into(),
    );
    add_device(&mut b, "/dev/md0", "md0", 13_775_872);
    all.push(("/ on md0", b, "md"));

    let mut b = fixture::load("deb");
    everywhere(&mut b, "/dev/vda3 / ext4", "/dev/vda3 / btrfs");
    everywhere(
        &mut b,
        "/dev/vda3 on / type ext4",
        "/dev/vda3 on / type btrfs",
    );
    everywhere(&mut b, "/               ext4", "/               btrfs");
    everywhere(&mut b, "/dev/vda3      ext4", "/dev/vda3      btrfs");
    all.push(("/ on btrfs", b, "btrfs"));

    let mut b = fixture::load("ubuefi");
    let id = "/dev/disk/by-uuid/29c1c826-d4e3-460d-bc21-c0c1df419ae1 / ext4 defaults 0 1\n";
    everywhere(&mut b, id, "");
    let row = "/dev/vda2 / ext4 15993856 29c1c826-d4e3-460d-bc21-c0c1df419ae1\n";
    everywhere(&mut b, row, "");
    let root = "root=UUID=29c1c826-d4e3-460d-bc21-c0c1df419ae1";
    everywhere(&mut b, root, "root=ZFS=rpool/ROOT/one");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", "rpool/ROOT/one");
    b.log.fdisk = table;
    everywhere(&mut b, "type ext4", "type zfs");
    add_file(&mut b, "etc/zfs/zpool.cache", "");
    all.push(("/ on ZFS", b, "zfs"));

    // The files below /tank count as files of /.
    let mut b = fixture::load("ubuefi");
    let mount = "tank on /tank type zfs (rw,relatime,xattr,noacl)\n";
    add_lines(&mut b.log.mounts, mount);
    add_lines(&mut b.log.df, "tank zfs 4046560 24 4046536 1% /tank\n");
    add_file(&mut b, "etc/zfs/zpool.cache", "");
    all.push(("/tank on ZFS", b, "zfs"));
    all
}

/// What to change in a machine's backup.
#[derive(Debug, Clone, Copy)]
enum How {
    /// Each source alone; EACH: every file by itself.
    One { each: bool },
    /// Two sources at once, one pair of so many.
    Two(usize),
    /// Damage in a source, one of so many.
    Damage(usize),
    /// Of a machine that is refused, with this code: each source alone, and
    /// two at once, one pair of so many.
    Refused(&'static str, usize),
}

impl How {
    /// NAME is `fixture::ALL`'s, or one of `others`, which have no whole log.
    fn run(self, name: &str, b: &Backup) -> Tally {
        let log = fixture::ALL.contains(&name).then(|| fixture::log(name));
        match self {
            Self::One { each } => one_gone(b, each),
            Self::Two(step) => two_gone(b, step),
            Self::Damage(step) => damaged(b, log, step),
            Self::Refused(code, step) => still_refused(b, code, step),
        }
    }
}

/// One of so many in the normal test; all of them with `--ignored`.
const SHARE: usize = 11;

fn some(name: &str) {
    let b = fixture::load(name);
    for how in [
        How::One { each: false },
        How::Two(SHARE),
        How::Damage(SHARE),
    ] {
        how.run(name, &b).end(name);
    }
}

#[test]
fn nothing_of_deb_goes_in_silence() {
    some("deb");
}

#[test]
fn nothing_of_ubuefi_goes_in_silence() {
    some("ubuefi");
}

#[test]
fn nothing_of_rlvm_goes_in_silence() {
    some("rlvm");
}

#[test]
fn nothing_of_odder_machines_goes_in_silence() {
    for (name, b, _) in others() {
        How::One { each: false }.run(name, &b).end(name);
    }
}

/// B, a machine of `refused`, without each of its sources, and without every
/// STEP-th pair of them.  Where it isn't refused any more, the page must have
/// the reason.
fn still_refused(b: &Backup, code: &str, step: usize) -> Tally {
    let reason = match code {
        "luks" => "encrypted",
        "zfs" => "ZFS",
        "btrfs" => "btrfs",
        _ => "RAID",
    };
    let mut t = Tally::default();
    let mut look = |b: &Backup, sources: &[&str]| {
        t.runs += 1;
        let Ok(v) = made_of(b) else { return };
        let said = Said::of(&v);
        let texts = said.open.iter().map(|o| &o.1);
        let mut texts = texts.chain(said.notes.iter().map(|n| &n.1));
        if !texts.any(|t| t.contains(reason)) {
            t.wrong.insert(sources.join(" + "), (1, String::new()));
        }
    };
    let all = sources(b, false);
    let mut n = 0;
    for (i, one) in all.iter().enumerate() {
        let mut first = b.clone();
        without(&mut first, one);
        look(&first, &[one]);
        for other in &all[..i] {
            n += 1;
            if n % step == 0 {
                let mut c = first.clone();
                without(&mut c, other);
                look(&c, &[one, other]);
            }
        }
    }
    t
}

/// The reason for a refusal can't go with the records that have it.
#[test]
fn what_is_refused_stays_so_whatever_is_missing() {
    for (name, b, code) in refused() {
        let why = made_of(&b).map(drop).unwrap_err().why;
        assert_eq!(why.code, code, "{name}: {}", why.text);
        still_refused(&b, code, 2 * SHARE + 1).end(name);
    }
}

/// The whole rule.  Six at a time, since others work on the machine too.
#[test]
#[ignore = "takes minutes: every pair and all damage, not one of eleven"]
fn nothing_at_all_goes_in_silence() {
    let started = std::time::Instant::now();
    let real = fixture::ALL.map(|n| (n, fixture::load(n)));
    let odd = others().into_iter().map(|(n, b, _)| (n, b));
    let mut machines: Vec<(&str, Backup)> = real.into_iter().chain(odd).collect();
    // The longest first.
    let all = [How::Damage(1), How::Two(1), How::One { each: true }];
    let mut jobs: Vec<(How, usize)> = all
        .into_iter()
        .flat_map(|h| (0..machines.len()).map(move |m| (h, m)))
        .collect();
    for (name, b, code) in refused() {
        jobs.push((How::Refused(code, 1), machines.len()));
        machines.push((name, b));
    }
    let next = std::sync::Mutex::new(jobs.into_iter());
    let whole = std::sync::Mutex::new(Tally::default());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let Some((how, m)) = next.lock().unwrap().next() else {
                        return;
                    };
                    let (name, b) = &machines[m];
                    let t = how.run(name, b);
                    let (n, wrong) = (t.runs, t.wrong.len());
                    let after = started.elapsed().as_secs();
                    eprintln!("{name}: {how:?}: {n} runs, {wrong} silent; after {after} s");
                    whole.lock().unwrap().add(name, t);
                }
            });
        }
    });
    let t = whole.into_inner().unwrap();
    eprintln!("{} runs in {} s", t.runs, started.elapsed().as_secs());
    t.end("");
    // What nobody needs only hides the next fault.
    let noted = NOTED.iter().map(|(kind, code)| (*code, *kind));
    let quiet = QUIET.iter().map(|(source, kind, _)| (*source, *kind));
    let unused: Vec<_> = noted.chain(quiet).filter(|e| !t.used.contains(e)).collect();
    assert_eq!(unused, []);
}

/// A machine's backup says all it can: more to accept, and nobody reads it.
#[test]
fn an_undamaged_backup_has_its_own_open_points_and_no_more() {
    let codes = |b: &Backup| -> Vec<String> {
        let all = Said::of(&made_of(b).unwrap()).open;
        all.into_iter().map(|o| o.0).collect()
    };
    for (name, want) in [
        ("deb", &["ext_features"][..]),
        ("ubuefi", &["ext_features", "efi_entry"]),
        ("rlvm", &["xfs_features"]),
    ] {
        assert_eq!(codes(&fixture::load(name)), want, "{name}");
    }
    for (name, b, want) in others() {
        assert_eq!(codes(&b), want, "{name}");
    }
}

/// A fixture, the dump of its machine, and the ids there and here.
type Guest = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The ids of the dumps in bko-holt's tests, which are made up there, and the
/// machines' own: from `blkid`, `sfdisk -d` and `lvs` before the backup.  Of
/// deb nothing was written down then, and of a volume group's own id nothing
/// but LVM's file tells: these are as the records have them.
const REAL: [Guest; 3] = [
    (
        "deb",
        "debian12",
        &[
            ("host1", "deb12"),
            ("bc000001", "6fbfc5db"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "792b8695-24e4-43bf-8003-0151b424a789",
            ),
            (
                "bc000000-0000-4000-8000-000000000003",
                "652d9ab8-3955-4d1b-9641-56440532510d",
            ),
            (
                "bc000000-0000-4000-8000-000000000004",
                "5dac49a0-9320-405a-8aea-f90d880a43b0",
            ),
        ],
    ),
    (
        "ubuefi",
        "ubuntu24-uefi",
        &[
            ("host-1", "ubuntu24-uefi"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "48334649-cf12-462e-ac15-9e95ec9245a6",
            ),
            ("BC00-0001", "DF75-11F7"),
            (
                "bc000000-0000-4000-8000-000000000004",
                "29c1c826-d4e3-460d-bc21-c0c1df419ae1",
            ),
        ],
    ),
    (
        "rlvm",
        "rocky10-lvm",
        &[
            ("rl_host--1", "rl_rocky10--lvm"),
            ("host-1", "rocky10-lvm"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "38593463-1ce1-4f69-b7fd-dc78158014ff",
            ),
            (
                "bc000000-0000-4000-8000-000000000004",
                "b9bbcd69-0048-4f7c-88f7-078ffceaf78e",
            ),
            (
                "bc000000-0000-4000-8000-000000000006",
                "ed2eba30-f65c-4d0c-a038-a32055e08142",
            ),
            (
                "bc000000-0000-4000-8000-000000000007",
                "b045d99f-7cde-44c8-a429-cfdb710efa38",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000001",
                "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000002",
                "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000003",
                "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000004",
                "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
            ),
        ],
    ),
];

const LATER: &str = "the dump is of another day, with other updates and files";
const SAME: &str = "the two programs say the same in two ways";
/// Where a layout isn't as the machine was, and no open point says so: the
/// kind of value, what it is of, and why.
const OTHERWISE: [(&str, &str, &str); 13] = [
    ("/os/version_id", "", LATER),
    ("/os/kernel_release", "", LATER),
    (
        "/storage/disks/*/partitions/*/content/free_blocks",
        "",
        LATER,
    ),
    ("/storage/dm_devices/*/content/free_blocks", "", LATER),
    (
        "/boot/kernels/installed/*",
        "0-rescue-",
        "Red Hat's rescue entry: `load` wants the kernels with modules",
    ),
    ("/boot/kernels/installed/*", "", LATER),
    ("/boot/kernels/installed/*/running", "", LATER),
    ("/storage/disks/*/boot_code", "", SAME),
    ("/storage/disks/*/partitions/*/bootable", "", SAME),
    (
        "/storage/fstab/*/resolves_to",
        "/media/cdrom0",
        "a drive for CDs, which is on no disk that is made",
    ),
    (
        "/storage/disks/*/partition_table/first_usable_lba",
        "",
        "2048 now and 34 then: fdisk doesn't print it, and no partition is before 2048",
    ),
    (
        "/storage/lvm/volume_groups/*/creation_",
        "",
        "who wrote LVM's file and when, not the group; which only `vgs` shows",
    ),
    (
        "/boot/esps/*/contents/files/*/",
        "",
        "size and twin are only there of the loaders: nothing reads them of others",
    ),
];

/// The kinds of value that a dump has and a layout never has, and why that is
/// no difference in what is restored.  A short name for the longer paths:
/// `short`.
const NEVER: [(&str, &str); 7] = [
    (
        "the same in other words, or a sum of what the layout has",
        "device/kind device/path device/size device/partitions device/logical_sector_size \
         device/dm/lv_uuid device/dm/vg_uuid device/dm/dm_uuid part/path part/type_name \
         part/size_bytes part/start_bytes part/end_lba part/extended part/logical \
         table/sector_size content/size_bytes content/usage \
         content/version content/revision content/format_version content/version_flags \
         content/vg_name content/vg_uuid content/device_size /storage/swaps/*/device \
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
         content/creator_os /storage/mounts/*/available_bytes /storage/mounts/*/used_bytes \
         /storage/mounts/*/devno /storage/mounts/*/root /storage/mounts/*/super_options \
         /storage/swaps/*/used_bytes /boot/efi/boot_current /boot/efi/loader_interface \
         /boot/efi/shim_variables /os/kernel_version /boot/cmdline/raw /boot/cmdline/words \
         /boot/cmdline/storage/BOOT_IMAGE /boot/cmdline/storage/ro /boot/cmdline/storage/root \
         /boot/cmdline/storage/resume /boot/cmdline/storage/rd.lvm.lv content/inodes",
    ),
    (
        "the old machine's; the new one has its own",
        "/host/dmi /host/virtualization /firmware/efivars_readable /firmware/platform_size \
         /firmware/secure_boot /firmware/setup_mode device/discard \
         device/physical_sector_size device/removable device/rotational device/transport \
         device/vendor /storage/other_devices /boot/efi/timeout_seconds",
    ),
    (
        "in a file that comes back as it was",
        "/host/machine_id /os/debian_version /boot/kernel_cmdline_file /boot/systemd_boot \
         /boot/packages /boot/loader/package /boot/grub/debconf /boot/grub/grubenv \
         /boot/grub/installed_platforms /boot/grub/grub_cfg/default_initrd \
         /boot/grub/grub_cfg/default_linux /boot/grub/grub_cfg/entries \
         /boot/grub/grub_cfg/modules /boot/grub/grub_cfg/search_uuids \
         /boot/grub/default_grub/GRUB_CMDLINE_LINUX \
         /boot/grub/default_grub/GRUB_CMDLINE_LINUX_DEFAULT \
         /boot/grub/default_grub/GRUB_DEFAULT /boot/grub/default_grub/GRUB_DISABLE_RECOVERY \
         /boot/grub/default_grub/GRUB_DISABLE_SUBMENU \
         /boot/grub/default_grub/GRUB_ENABLE_BLSCFG \
         /boot/grub/default_grub/GRUB_SERIAL_COMMAND /boot/grub/default_grub/GRUB_TERMINAL \
         /boot/grub/default_grub/GRUB_TIMEOUT /boot/grub/default_grub/GRUB_TIMEOUT_STYLE \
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
         content/fsinfo_sector content/hidden_sectors content/inodes_per_group \
         content/journal_inode content/label_sector content/last_page content/log_blocks \
         content/metadata_areas content/oem_name content/reserved_gdt_blocks \
         content/root_cluster content/total_sectors content/log_incompat_features",
    ),
    (
        "new, and a note says so or nothing goes by it",
        "part/uuid content/hash_seed",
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
const ORDINARY: [(&str, &str); 27] = [
    ("part/attributes", r#""0x0000000000000000""#),
    ("part/attribute_flags", "[]"),
    ("part/partlabel", r#""""#),
    ("table/entry_count", "128"),
    ("table/entry_size", "128"),
    ("content/errors_behavior", r#""continue""#),
    ("content/default_hash", r#""half_md4""#),
    ("content/blocks_per_group", "32768"),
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
    ("content/bytes_per_sector", "512"),
    ("content/fats", "2"),
    ("content/media", r#""0xf8""#),
    ("content/reserved_sectors", "32"),
    ("/storage/swaps/*/priority", "-2"),
];

/// KIND as `NEVER` and `ORDINARY` have it.
fn short(kind: &str) -> String {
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
fn as_layout(mut dump: Value) -> Value {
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

/// The undamaged layouts against the machines themselves, as bko-holt saw
/// them: what is otherwise there has an open point, or is in `OTHERWISE`.
#[test]
fn the_undamaged_layouts_are_the_machines_or_say_so() {
    let mut used = BTreeSet::new();
    let mut never_had = BTreeSet::new();
    let mut wrong = Vec::new();
    for (name, guest, ids) in REAL {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../holt/tests/corpus");
        let text = std::fs::read_to_string(format!("{corpus}/{guest}/src.json"));
        let text = ids.iter().fold(text.unwrap(), |t, (from, to)| {
            assert!(t.contains(from), "{name}: {from}");
            t.replace(from, to)
        });
        let dump = as_layout(json::parse(&text).unwrap());
        let ours = made_of(&fixture::load(name)).unwrap();
        let mut kinds = BTreeSet::new();
        every_kind(&ours, "", &mut kinds);
        let said = Said::of(&ours);
        for c in changes(&ours, &dump) {
            let nothing = |v: &Option<Value>| v.as_ref().is_none_or(Value::is_null);
            let same = nothing(&c.new) && nothing(&c.old);
            if same || named(&said, &c.path, c.new.as_ref(), &c.kind) {
                continue;
            }
            if c.new.is_none() && !kinds.contains(&c.kind) {
                let kind = short(&c.kind);
                let old = c.old.as_ref().map(Value::compact);
                let ordinary = |e: &&(&str, &str)| e.0 == kind && old.as_deref() == Some(e.1);
                let never = NEVER
                    .iter()
                    .flat_map(|e| e.1.split(' '))
                    .find(|k| *k == kind);
                let ordinary = ORDINARY.iter().find(ordinary).map(|e| e.0);
                if let Some(k) = never.or(ordinary) {
                    never_had.insert(k);
                    continue;
                }
            }
            let fits = |e: &(&str, &str, &str)| {
                let list = e.0.ends_with(['_', '/']) && c.kind.starts_with(e.0);
                (e.0 == c.kind || list) && c.of.contains(e.1)
            };
            if let Some(i) = OTHERWISE.iter().position(fits) {
                used.insert(i);
                continue;
            }
            let word = |v: &Option<Value>| {
                let t = v.as_ref().map_or("-".into(), Value::compact);
                t.chars().take(90).collect::<String>()
            };
            let (new, old) = (word(&c.new), word(&c.old));
            wrong.push(format!("{name}: {} ({}): {new}, not {old}", c.kind, c.of));
        }
    }
    assert_eq!(wrong, [""; 0]);
    assert_eq!(used.len(), OTHERWISE.len(), "{used:?}");
    // Every entry is needed, and there is one for each.
    let never = NEVER.iter().flat_map(|e| e.1.split(' '));
    let listed: Vec<&str> = never.chain(ORDINARY.iter().map(|e| e.0)).collect();
    let once: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(once.len(), listed.len());
    assert_eq!(once, never_had);
}

/// The kind of every value in V.
fn every_kind(v: &Value, at: &str, out: &mut BTreeSet<String>) {
    out.insert(at.into());
    for (k, v) in v.as_object().into_iter().flatten() {
        every_kind(v, &format!("{at}/{k}"), out);
    }
    for v in v.as_array().into_iter().flatten() {
        every_kind(v, &format!("{at}/*"), out);
    }
}
