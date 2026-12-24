//! A btrfs built on seed devices: `btrfstune -S 1 A` makes the btrfs on A a
//! seed, which mounts read-only, and `btrfs device add B` on its mount
//! makes a new btrfs with a UUID of its own, whose devices are both.  A
//! keeps its UUID, and the files that weren't changed since are on it alone.
//!
//! The backup has the files as the new btrfs shows them, not which device
//! each is on, so there is no seed to make again.  A restore makes one
//! ordinary btrfs with the new one's UUID, which fstab, the boot loader and
//! the initramfs name, over all the partitions the source had it on: what
//! was on them fits again.  `merged` edits the layout so, and every stage
//! works from that.
//!
//! A seed stays by itself, a btrfs of its own as its superblock says, where
//! it is needed so: something of the source names it (its own mount, an
//! fstab line, the boot configuration), or more than one btrfs that stays is
//! built on it.  So does one the layout doesn't have.  The btrfs built on it
//! then has less room here than the source had it on, and the plan counts
//! whether its files fit (`btrfs_seeds`), as for any btrfs with fewer
//! devices in the layout than it counts: a dump by a bko-holt from before
//! 2026-12-24 doesn't say what is built on what, and which it is can't be
//! told from it.

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{all_devices, find_device, for_each_device_mut};
use crate::json::{Obj, Value};
use crate::report::human;
use std::collections::BTreeMap;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn strs(v: &Value, k: &str) -> Vec<String> {
    v.arr_at(&[k])
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// The seeds a `storage.btrfs` entry FS says it is built on, under KEY
/// (`seeds`; `merged_seeds` once they are its own devices): the btrfs each
/// is of, and its device.
fn seeds(fs: &Value, key: &str) -> Vec<(String, Option<String>)> {
    fs.arr_at(&[key])
        .iter()
        .filter_map(|x| Some((s(x, "uuid")?.to_ascii_lowercase(), s(x, "device"))))
        .collect()
}

fn uuid(fs: &Value) -> String {
    s(fs, "uuid").unwrap_or_default().to_ascii_lowercase()
}

/// The UUID of the btrfs on DEV, as the layout V has it.
fn on(v: &Value, dev: &str) -> Option<String> {
    let c = find_device(v, dev)?.get("content")?;
    (s(c, "type")? == "btrfs").then(|| uuid(c))
}

/// Why the seed SEED (a btrfs's UUID) stays by itself, whatever is built on
/// it: None where nothing needs it so.
fn needed(v: &Value, seed: &str) -> Option<String> {
    let all = v.arr_at(&["storage", "btrfs"]);
    let mut entries = all.iter().filter(|f| uuid(f) == seed);
    let (entry, twin) = (entries.next(), entries.next());
    let here = all
        .iter()
        .flat_map(|f| seeds(f, "seeds"))
        .filter(|x| x.0 == seed)
        .all(|x| x.1.is_some_and(|d| on(v, &d).as_deref() == Some(seed)));
    let Some(entry) = entry.filter(|_| here) else {
        return Some("the dump hasn't got all of it".into());
    };
    if twin.is_some() {
        return Some("two filesystems of the source have its UUID".into());
    }
    if entry.get("mounted").and_then(Value::as_bool) == Some(true) {
        let at = strs_at(entry, "mounted_subvolumes", "target");
        return Some(format!(
            "the source had it mounted by itself at {}",
            at.join(", ")
        ));
    }
    // (Not a line by a name that what is built on it has too, as its label.)
    let (devs, theirs) = (strs(entry, "devices"), built_on(v, seed));
    let line = v.arr_at(&["storage", "fstab"]).iter().find(|e| {
        let same = e.get("ambiguous").map(|x| strs(x, "devices"));
        s(e, "resolves_to").is_some_and(|d| devs.contains(&d))
            && !same.is_some_and(|l| l.iter().any(|d| theirs.contains(d)))
    });
    if let Some(e) = line {
        let at = s(e, "file").unwrap_or_default();
        return Some(format!("fstab's line for {at} mounts it by itself"));
    }
    v.get("boot")
        .is_some_and(|b| b.compact().to_ascii_lowercase().contains(seed))
        .then(|| "the boot configuration names it".into())
}

fn strs_at(v: &Value, list: &str, key: &str) -> Vec<String> {
    v.arr_at(&[list]).iter().filter_map(|x| s(x, key)).collect()
}

/// The devices of every btrfs of the layout V that is built on the one with
/// the UUID SEED.
pub(crate) fn built_on(v: &Value, seed: &str) -> Vec<String> {
    v.arr_at(&["storage", "btrfs"])
        .iter()
        .filter(|f| {
            seeds(f, "seeds")
                .iter()
                .any(|x| x.0.eq_ignore_ascii_case(seed))
        })
        .flat_map(|f| strs(f, "devices"))
        .collect()
}

/// The btrfs of the layout V that stay by themselves, by UUID, each seed
/// among them with why: those no other is built on, the seeds `needed`, and
/// those that more than one of all these is built on.
fn staying(v: &Value) -> BTreeMap<String, String> {
    let fss = v.arr_at(&["storage", "btrfs"]);
    let named: Vec<String> = fss
        .iter()
        .flat_map(|f| seeds(f, "seeds"))
        .map(|x| x.0)
        .collect();
    let mut stay: BTreeMap<String, String> = fss
        .iter()
        .map(uuid)
        .filter(|u| !named.contains(u))
        .map(|u| (u, String::new()))
        .collect();
    for u in &named {
        if let Some(why) = needed(v, u) {
            stay.insert(u.clone(), why);
        }
    }
    loop {
        // What a seed goes to has to be made itself.
        let made = |f: &&Value| {
            strs(f, "devices")
                .iter()
                .all(|d| find_device(v, d).is_some())
        };
        let more = named.iter().find_map(|u| {
            if stay.contains_key(u) {
                return None;
            }
            let on_it: Vec<&Value> = fss
                .iter()
                .filter(|f| stay.contains_key(&uuid(f)))
                .filter(|f| seeds(f, "seeds").iter().any(|x| x.0 == *u))
                .collect();
            let why = match on_it.as_slice() {
                [one] if made(one) => return None,
                [_] => "what is built on it is on a device a restore doesn't make".to_string(),
                l => format!("{} filesystems are built on it", l.len()),
            };
            Some((u.clone(), why))
        });
        match more {
            Some((u, why)) => stay.insert(u, why),
            None => return stay,
        };
    }
}

/// The layout V with each seed that needn't stay by itself (`staying`) made
/// one of the devices of the btrfs built on it, as an ordinary btrfs has
/// them: the restore makes that.  `merged_seeds` keeps what they were.  A
/// layout with none, or done already, stays as it is, but for its
/// `mounted_lines`.
pub(crate) fn merged(v: &mut Value) {
    mounted_lines(v);
    let fss = v.arr_at(&["storage", "btrfs"]).to_vec();
    if fss.iter().all(|f| seeds(f, "seeds").is_empty()) {
        return;
    }
    let stay = staying(v);
    let devid = |v: &Value, d: &str| {
        find_device(v, d).and_then(|x| x.u64_at(&["content", "device", "devid"]))
    };
    let mut gone: Vec<String> = Vec::new();
    let mut out: Vec<Value> = Vec::new();
    for mut fs in fss {
        let me = uuid(&fs);
        if !stay.contains_key(&me) {
            gone.push(me);
            continue;
        }
        let (kept, taken): (Vec<Value>, Vec<Value>) =
            fs.arr_at(&["seeds"]).iter().cloned().partition(|x| {
                s(x, "uuid").is_none_or(|u| stay.contains_key(&u.to_ascii_lowercase()))
            });
        let mut devs = strs(&fs, "devices");
        let own = devs
            .first()
            .and_then(|d| find_device(v, d)?.get("content").cloned())
            .unwrap_or(Value::Null);
        let theirs: Vec<String> = taken.iter().filter_map(|x| s(x, "device")).collect();
        if !theirs.is_empty() {
            for_each_device_mut(v, |d| {
                if s(d, "name").is_some_and(|n| theirs.contains(&n)) {
                    if let Some(c) = d.get_mut("content") {
                        *c = one_of(&own, c);
                    }
                }
            });
            devs.extend(theirs);
            devs.sort_by_key(|d| devid(v, d));
            one_name(v, &devs);
            fs.put("devices", devs);
            fs.put("seeds", kept);
            fs.put("merged_seeds", taken);
        }
        out.push(fs);
    }
    // (A chain's middle one is in no entry of its own any more.)
    out.retain(|f| !gone.contains(&uuid(f)));
    if let Some(b) = v.at_mut(&["storage", "btrfs"]) {
        *b = Value::Arr(out);
    }
}

/// An fstab line of a btrfs by a name (LABEL=) that several have resolves to
/// the one the source had mounted there: a dump by a bko-holt from before
/// 2026-12-24 took the first with it, which is the seed's device where a
/// btrfs is built on one, and the files would go there.
fn mounted_lines(v: &mut Value) {
    let at: Vec<(String, String)> = v
        .arr_at(&["storage", "mounts"])
        .iter()
        .filter(|m| s(m, "fstype").as_deref() == Some("btrfs"))
        .filter_map(|m| Some((s(m, "target")?, s(m, "device")?)))
        .collect();
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
        return;
    };
    for e in a {
        let same = e
            .get("ambiguous")
            .map(|x| strs(x, "devices"))
            .unwrap_or_default();
        let on = at
            .iter()
            .find(|m| Some(&m.0) == s(e, "file").as_ref())
            .map(|m| &m.1);
        let Some(d) = on.filter(|d| same.contains(d) && s(e, "resolves_to").as_ref() != Some(d))
        else {
            continue;
        };
        e.put("resolves_to", d.as_str());
        if let Some(x) = e.get_mut("ambiguous") {
            x.put("picked_by", "mounted");
        }
    }
}

/// The content of a device that was the seed WAS, as one more of the btrfs
/// whose own device has OWN: what each device has for itself stays its own.
fn one_of(own: &Value, was: &Value) -> Value {
    let mut c = Obj::new();
    for (k, x) in own.as_object().into_iter().flatten() {
        if !matches!(k.as_str(), "device" | "grub_env_block") {
            c.put(k, x.clone());
        }
    }
    for k in ["device", "grub_env_block"] {
        c.put_some(k, was.get(k).cloned());
    }
    c.build()
}

/// DEVS are one filesystem's now: a name that only they had is no longer one
/// that two have (a seed has the label of what is built on it).
fn one_name(v: &mut Value, devs: &[String]) {
    for sec in ["fstab", "crypttab"] {
        let Some(Value::Arr(a)) = v.at_mut(&["storage", sec]) else {
            continue;
        };
        for e in a {
            let had = e
                .get("ambiguous")
                .map(|x| strs(x, "devices"))
                .unwrap_or_default();
            let first = had.iter().position(|d| devs.contains(d));
            let left: Vec<String> = had
                .iter()
                .enumerate()
                .filter(|(i, d)| !devs.contains(d) || Some(*i) == first)
                .map(|(_, d)| d.clone())
                .collect();
            if left.len() == had.len() {
                continue;
            }
            if left.len() > 1 {
                if let Some(x) = e.get_mut("ambiguous") {
                    x.put("devices", left);
                }
            } else if let Value::Obj(kv) = e {
                kv.retain(|(k, _)| k != "ambiguous");
            }
        }
    }
}

/// How many devices CONTENT, a btrfs superblock's, counts.
fn counts(c: &Value) -> u64 {
    c.get_u64_lenient("num_devices").unwrap_or(1)
}

/// Whether the btrfs FS (its `storage.btrfs` entry) of content C has fewer
/// devices in the layout than it counts: a seed under it stays by itself or
/// isn't known, or a device was missing.
pub(crate) fn short(fs: &Value, c: &Value) -> bool {
    let n = fs.arr_at(&["devices"]).len() as u64;
    n > 0 && counts(c) > n
}

/// The room for data that devices of SIZES give a btrfs whose data has
/// PROFILE: its copies are each on another device, but dup's.
fn room(profile: &str, sizes: &[u64]) -> u64 {
    let sum: u64 = sizes.iter().sum();
    let copies = |n: u64| {
        // The most U with n devices' worth of it on them, none giving more.
        let (mut lo, mut hi) = (0, sum / n);
        while lo < hi {
            let u = lo + (hi - lo).div_ceil(2);
            if sizes.iter().map(|x| (*x).min(u)).sum::<u64>() >= u.saturating_mul(n) {
                lo = u;
            } else {
                hi = u - 1;
            }
        }
        lo
    };
    // Parity: stripes over every device that has room left.
    let parity = |p: usize| {
        let mut l = sizes.to_vec();
        l.sort_unstable();
        let (mut was, mut all) = (0, 0);
        for (i, x) in l.iter().enumerate() {
            let on = l.len() - i;
            if on <= p {
                break;
            }
            all += (x - was) * (on - p) as u64;
            was = *x;
        }
        all
    };
    match profile {
        "dup" => sum / 2,
        "raid1" | "raid10" => copies(2),
        "raid1c3" => copies(3),
        "raid1c4" => copies(4),
        "raid5" => parity(1),
        "raid6" => parity(2),
        _ => sum,
    }
}

/// The fewest devices mkfs.btrfs makes PROFILE on (7.3; raid0 on one since
/// 5.15).
fn fewest(profile: &str) -> usize {
    match profile {
        "raid1" | "raid10" | "raid5" => 2,
        "raid1c3" | "raid6" => 3,
        "raid1c4" => 4,
        _ => 1,
    }
}

/// The profile of RECORDED (the source's, which may have had chunks of
/// several) for a btrfs on devices of SIZES that is to hold NEED: the first
/// that has the room, else the one with the most; none of them where they
/// take more devices.
fn choose(recorded: &[String], sizes: &[u64], need: u64) -> Option<String> {
    let can: Vec<&String> = recorded
        .iter()
        .filter(|p| fewest(p) <= sizes.len())
        .collect();
    can.iter()
        .find(|p| room(p, sizes) >= need)
        .or_else(|| can.iter().max_by_key(|p| room(p, sizes)))
        .map(|p| (*p).clone())
}

/// What a btrfs on devices of SIZE in all needs beside USED to take it all
/// again: mkfs.btrfs's first metadata and system chunks, twice each (dup),
/// or 5% of USED where that is more.
fn spare(used: u64, size: u64) -> u64 {
    const MIB: u64 = 1 << 20;
    (used / 20).max(2 * (size / 10).min(256 * MIB) + 16 * MIB)
}

/// What a btrfs of the layout is made as, where its devices here aren't
/// simply those it was on.
struct Made {
    /// Its entry, with one allocation profile of each kind, for mkfs.
    fs: Value,
    used: u64,
    need: u64,
    room: u64,
    /// The profiles the source had that take more devices, and those made,
    /// each as the end of a line.
    changed: Vec<String>,
}

/// The seeds L as a line names them.
fn seed_words(l: &[(String, Option<String>)]) -> String {
    let each: Vec<String> = l
        .iter()
        .map(|(u, d)| format!("{} (btrfs {u})", d.as_deref().unwrap_or("not in the dump")))
        .collect();
    let many = if l.len() == 1 { "" } else { "s" };
    format!("the seed device{many} {}", each.join(", "))
}

impl Builder<'_> {
    /// How the btrfs FS (content C) is made where it was built on seeds or
    /// has fewer devices here (`short`); None for any other.
    fn made_of(&self, fs: &Value, c: &Value) -> Option<Made> {
        let was = seeds(fs, "merged_seeds");
        if was.is_empty() && !short(fs, c) {
            return None;
        }
        let devs = strs(fs, "devices");
        let sizes: Option<Vec<u64>> = devs.iter().map(|d| self.bytes_here(d, 0)).collect();
        // (No size, no telling what fits: as though USED weren't known.)
        let used = c.get_u64_lenient("bytes_used").filter(|_| sizes.is_some());
        let (used, sizes) = (used.unwrap_or(0), sizes.unwrap_or(vec![0; devs.len()]));
        let need = used + spare(used, sizes.iter().sum());
        let mut made = Made {
            fs: fs.clone(),
            used,
            need,
            room: 0,
            changed: Vec::new(),
        };
        let mut has = "single".to_string();
        // Not recorded: as mkfs.btrfs makes it on one device, where on
        // several the metadata would take raid1.  (Mixed block groups'
        // aren't, and mkfs.btrfs takes one for both.)
        let mixed = strs(c, "features").iter().any(|f| f == "mixed_groups");
        let mut profiles = fs
            .get("allocation_profiles")
            .cloned()
            .unwrap_or(Value::Null);
        if !matches!(profiles, Value::Obj(_)) {
            profiles = Obj::new().build();
        }
        for (kind, alone) in [("data", "single"), ("metadata", "dup")] {
            let recorded: Vec<String> = fs
                .arr_at(&["allocation_profiles", kind])
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
            let need = if kind == "data" { need } else { 0 };
            let p = choose(&recorded, &sizes, need).unwrap_or_else(|| {
                if let [first, ..] = recorded.as_slice() {
                    made.changed.push(format!(
                        "; its {kind} was {first}, which takes {} devices, and is made {alone}",
                        fewest(first)
                    ));
                }
                alone.to_string()
            });
            if kind == "data" {
                has.clone_from(&p);
            }
            if !recorded.is_empty() || !was.is_empty() && !mixed {
                profiles.put(kind, vec![p]);
            }
        }
        made.room = room(&has, &sizes);
        made.fs.put("allocation_profiles", profiles);
        Some(made)
    }

    /// FS (a `storage.btrfs` entry, of content C) as `mkfs_btrfs` is to make
    /// it.
    pub(crate) fn btrfs_made(&self, fs: Value, c: &Value) -> Value {
        self.made_of(&fs, c).map_or(fs, |m| m.fs)
    }

    /// The plan's line for each btrfs built on seeds, and for one with fewer
    /// devices in the layout than it counts: how it is made and what doesn't
    /// come back; a problem where its files don't fit.
    pub(crate) fn btrfs_seeds(&mut self) {
        for fs in self.layout.v.arr_at(&["storage", "btrfs"]).to_vec() {
            let devs = strs(&fs, "devices");
            let Some(c) = devs.first().and_then(|d| self.layout.content(d)).cloned() else {
                continue;
            };
            let Some(m) = self.made_of(&fs, &c) else {
                continue;
            };
            let was = seeds(&fs, "merged_seeds");
            if !was.is_empty() {
                self.merged_note(&fs, &was, &m);
            }
            if short(&fs, &c) {
                self.short_note(&fs, &c, &m, was.is_empty());
            }
        }
    }

    /// The note for the btrfs FS, made as M on the seeds WAS too.
    fn merged_note(&mut self, fs: &Value, was: &[(String, Option<String>)], m: &Made) {
        let id = uuid(fs);
        let theirs: Vec<&str> = was.iter().filter_map(|x| x.1.as_deref()).collect();
        let files = if self.btrfs_mounted(&id) {
            ", with its files as they were"
        } else {
            ""
        };
        let text = format!(
            "btrfs {id} was built on {}: it's made as one ordinary btrfs on {}{files}; {} {} no seed any more, and what it had changed or deleted of the files there isn't in the backup{}",
            seed_words(was),
            strs(fs, "devices").join(", "),
            theirs.join(", "),
            if theirs.len() == 1 { "is" } else { "are" },
            m.changed.concat(),
        );
        self.coded_note(
            Note::new(NoteCode::NotRestored, text)
                .with("device", theirs.first().copied().unwrap_or_default())
                .with("what", "btrfs_seed"),
        );
    }

    /// The note for the btrfs FS (content C), made as M on fewer devices
    /// than it had; a problem where its files don't fit them.  CHANGED:
    /// what M has of the profiles is to say here.
    fn short_note(&mut self, fs: &Value, c: &Value, m: &Made, changed: bool) {
        let id = uuid(fs);
        let devs = strs(fs, "devices");
        let on = devs.join(", ");
        let under = seeds(fs, "seeds");
        let mut then = if changed {
            m.changed.concat()
        } else {
            String::new()
        };
        let (what, way) = if under.is_empty() {
            let others = self.other_btrfs(&devs);
            let may = if others.is_empty() {
                String::new()
            } else {
                format!(
                    ", or is a seed device it is built on, which an older bko-holt's dump doesn't say (another btrfs is on {})",
                    others.join(", ")
                )
            };
            (
                format!(
                    "btrfs {id} counts {} devices, and the dump has {} of them ({on}): the rest was missing{may}",
                    counts(c),
                    devs.len(),
                ),
                "dump the source again with this bko-holt and all its disks there",
            )
        } else {
            let stay = staying(&self.layout.v);
            let mut why: Vec<&str> = Vec::new();
            for w in under.iter().filter_map(|x| stay.get(&x.0)) {
                if !w.is_empty() && !why.contains(&w.as_str()) {
                    why.push(w);
                }
            }
            (
                format!(
                    "btrfs {id} was built on {}, which can't be one of its devices here: {}",
                    seed_words(&under),
                    why.join("; ")
                ),
                "change that on the source, or add a device to it there (btrfs device add), and dump it again",
            )
        };
        if m.used == 0 || m.need <= m.room {
            let fits = if m.used == 0 {
                "the dump doesn't say how big its files are".to_string()
            } else {
                format!(
                    "its files are {} and it has {}",
                    human(m.used),
                    human(m.room)
                )
            };
            for (u, d) in &under {
                let Some(d) = d.as_ref().filter(|d| self.layout.device(d).is_some()) else {
                    continue;
                };
                // One nothing had mounted: what it held is in this one's
                // backup, not in one of its own.
                let empty = if self.btrfs_mounted(u) {
                    ""
                } else {
                    "empty and "
                };
                then =
                    then + "; " + d + " is made a btrfs of its own, " + empty + "no seed any more";
            }
            self.notes.push(format!(
                "{what}; it's made as an ordinary btrfs on {on} alone ({fits}){then}"
            ));
            return;
        }
        let first = devs.first().cloned().unwrap_or_default();
        let mut disk = self.layout.disks.iter().map(|d| d.name.clone());
        let disk = disk.find(|d| self.layout.on_disks(&first, std::slice::from_ref(d), 0));
        // (A whole disk's fills the target by itself; --fit refuses one of
        // several devices.)
        let grow = match (devs.len(), &disk) {
            (1, Some(d)) if *d == first => ", or give a bigger disk".to_string(),
            (1, Some(d)) => {
                format!(", or give a bigger disk and let {first} grow (--fit {d}=fill)")
            }
            _ => String::new(),
        };
        let text = format!(
            "{what}; on {on} alone its files won't fit: they take {}, need {} with room to spare, and it has {}{then}; {way}{grow}",
            human(m.used),
            human(m.need),
            human(m.room),
        );
        self.coded(
            Problem::new(ProblemCode::DataWontFit, text)
                .with("disk", disk.as_deref())
                .with("target", disk.as_deref().map(|d| self.names.node(d)))
                .with("dev", first.as_str())
                .with("mount", super::fit::mount_of(&self.layout.v, &first))
                .with("used_bytes", m.used)
                .with("margin_bytes", m.need - m.used)
                .with("needed_bytes", m.need)
                .with("most_bytes", m.room),
        );
    }

    /// The devices of the layout, none of DEVS, that hold a btrfs which has
    /// all its devices there.
    fn other_btrfs(&self, devs: &[String]) -> Vec<String> {
        let v = &self.layout.v;
        all_devices(v)
            .filter_map(|d| s(d, "name"))
            .filter(|d| !devs.contains(d) && on(v, d).is_some_and(|u| self.counts_alone(&u)))
            .collect()
    }

    /// Whether the source had the btrfs UUID mounted itself.
    fn btrfs_mounted(&self, u: &str) -> bool {
        self.layout.v.arr_at(&["storage", "btrfs"]).iter().any(|f| {
            uuid(f).eq_ignore_ascii_case(u)
                && f.get("mounted").and_then(Value::as_bool) == Some(true)
        })
    }

    /// Whether the btrfs UUID has all its devices in the layout.
    fn counts_alone(&self, u: &str) -> bool {
        self.layout
            .v
            .arr_at(&["storage", "btrfs"])
            .iter()
            .filter(|f| uuid(f) == u)
            .any(|f| {
                let c = strs(f, "devices")
                    .first()
                    .and_then(|d| self.layout.content(d));
                c.is_some_and(|c| !short(f, c))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a profile's data gets of devices of these sizes, and which of
    /// the source's a btrfs on them is made with.
    #[test]
    fn a_profiles_room() {
        let sizes = [400, 100, 50];
        for (profile, want) in [
            ("single", 550),
            ("raid0", 550),
            ("dup", 275),
            ("raid1", 150),
            ("raid10", 150),
            ("raid1c3", 50),
            ("raid1c4", 0),
            ("raid5", 150),
            ("raid6", 50),
        ] {
            assert_eq!(room(profile, &sizes), want, "{profile}");
        }
        assert_eq!(room("raid1", &[300, 300, 300]), 450);
        assert_eq!(room("raid1", &[300]), 0);

        let of = |l: &[&str], need| {
            let l: Vec<String> = l.iter().map(ToString::to_string).collect();
            choose(&l, &sizes, need)
        };
        assert_eq!(of(&["raid1", "single"], 150).as_deref(), Some("raid1"));
        assert_eq!(of(&["raid1", "single"], 151).as_deref(), Some("single"));
        assert_eq!(of(&["dup", "raid1"], 999).as_deref(), Some("dup"));
        assert_eq!(of(&["raid1c4"], 1), None);
        assert_eq!(of(&[], 1), None);
    }
}
