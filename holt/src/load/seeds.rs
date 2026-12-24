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
//! fstab may still name the seed, from before the device was added.  Where
//! the source had the new btrfs mounted, that one's files are in the
//! backup: the line is its line, and the boot stage gives it the new one's
//! UUID (`renamed`).
//!
//! A seed stays by itself, a btrfs of its own as its superblock says, where
//! it is needed so: something of the source names it (its own mount, any
//! other fstab line, the boot configuration), or more than one btrfs that
//! stays is built on it.  So does one the layout doesn't have.  The btrfs
//! built on it then has less room here than the source had it on, and the
//! plan counts whether its files fit the devices they go to, the seed's where
//! fstab's lines mount that (`btrfs_seeds`), as for any btrfs with fewer
//! devices in the layout than it counts: a dump by a bko-holt from before
//! 2026-12-24 doesn't say what is built on what, and which it is can't be
//! told from it.
//!
//! --reformat makes another filesystem on one device of it: the btrfs is
//! taken `apart` again, its files go to its own device where they fit, and
//! the seeds' are left empty.

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{all_devices, find_device, for_each_device_mut};
use super::reformat::Change;
use super::rewrite::by_uuid;
use super::sizes::named;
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

/// The device of the btrfs that the source had at FILE: None where it had
/// none there, or something else over it.
fn mounted_at(v: &Value, file: &str) -> Option<String> {
    let at = file.trim_end_matches('/');
    v.arr_at(&["storage", "mounts"])
        .iter()
        .rfind(|m| s(m, "target").is_some_and(|t| t.trim_end_matches('/') == at))
        .filter(|m| s(m, "fstype").as_deref() == Some("btrfs"))
        .and_then(|m| s(m, "device"))
}

/// Whether the boot configuration of layout V names the seed SEED, not one
/// of `ON_IT`, those built on it.  The command line the source ran with tells
/// for a boot loader whose files the dump hasn't got; where they name one of
/// `ON_IT`, it is from before.
fn boot_names(v: &Value, seed: &str, on_it: &[String]) -> bool {
    boot_file_names(v, seed)
        || v.at(&["boot", "cmdline"])
            .is_some_and(|c| c.compact().to_ascii_lowercase().contains(seed))
            && !on_it.iter().any(|u| boot_file_names(v, u))
}

/// Whether what the dump has of the boot loader's files names the btrfs UUID.
fn boot_file_names(v: &Value, uuid: &str) -> bool {
    let mut files = v.get("boot").cloned().unwrap_or(Value::Null);
    if let Value::Obj(kv) = &mut files {
        kv.retain(|(k, _)| k != "cmdline");
    }
    files.compact().to_ascii_lowercase().contains(uuid)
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
    let lines = v.arr_at(&["storage", "fstab"]).iter().filter(|e| {
        let same = e.get("ambiguous").map(|x| strs(x, "devices"));
        s(e, "resolves_to").is_some_and(|d| devs.contains(&d))
            && !same.is_some_and(|l| l.iter().any(|d| theirs.contains(d)))
    });
    for e in lines {
        let at = s(e, "file").unwrap_or_default();
        if !mounted_at(v, &at).is_some_and(|d| theirs.contains(&d)) {
            return Some(format!("fstab's line for {at} mounts it by itself"));
        }
        if let Some(os) = super::reformat::own_tools(v).filter(|_| names(e, seed)) {
            return Some(format!(
                "fstab's line for {at} names it, and {os} writes fstab itself"
            ));
        }
    }
    let on_it: Vec<String> = all
        .iter()
        .filter(|f| seeds(f, "seeds").iter().any(|x| x.0 == seed))
        .map(uuid)
        .collect();
    boot_names(v, seed, &on_it).then(|| "the boot configuration names it".into())
}

/// Whether fstab's line E names the filesystem UUID by it.
fn names(e: &Value, uuid: &str) -> bool {
    s(e, "spec").is_some_and(|x| by_uuid(&x).is_some_and(|u| u.eq_ignore_ascii_case(uuid)))
}

/// Fstab's lines of the layout V that name the btrfs OLD name NEW, which is
/// made of it; `spec_was` keeps what they said.
fn rename(v: &mut Value, old: &str, new: &str) {
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
        return;
    };
    for e in a.iter_mut().filter(|e| names(e, old)) {
        let was = s(e, "spec").unwrap_or_default();
        e.put("spec", super::rewrite::fstab_uuid(&was, old, new));
        e.put("spec_was", was);
    }
}

/// Fstab's lines of the layout V for one of the seeds' devices THEIRS mount
/// it by its own OWN: on the source's own disks a seed's mounts the seed.
/// `resolves_was` keeps the seed's.
fn by_own(v: &mut Value, theirs: &[String], own: &str) {
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
        return;
    };
    for e in a {
        if let Some(d) = s(e, "resolves_to").filter(|d| theirs.contains(d)) {
            e.put("resolves_to", own);
            e.put("resolves_was", d);
        }
    }
}

/// What `rename` and `apart` did in V: what the lines named, by UUID the
/// UUID alone, the UUID they name now, and their mount points.  The boot
/// stage does it in the restored fstab.
pub(crate) fn renamed(v: &Value) -> Vec<(String, String, Vec<String>)> {
    let mut out: Vec<(String, String, Vec<String>)> = Vec::new();
    for e in v.arr_at(&["storage", "fstab"]) {
        let id = |x: &str| by_uuid(x).map(str::to_ascii_lowercase);
        let new = s(e, "spec").and_then(|x| id(&x));
        let (Some(old), Some(new)) = (s(e, "spec_was"), new) else {
            continue;
        };
        let old = id(&old).unwrap_or(old);
        let at = s(e, "file").unwrap_or_default();
        match out.iter_mut().find(|x| x.0 == old && x.1 == new) {
            Some(x) => x.2.push(at),
            None => out.push((old, new, vec![at])),
        }
    }
    out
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

/// A seed device as the dump found it, whatever `merged` or `apart` made of
/// it since: the restore erases it, and it alone has what a btrfs built on
/// it changed or deleted.
pub(super) struct Seed {
    pub(super) dev: String,
    pub(super) content: Value,
    /// The btrfs built on it: the first one's UUID, and every one's devices.
    pub(super) on_it: String,
    pub(super) devs: Vec<String>,
}

/// The UUIDs of the layout V's seeds that `merged` or `apart` made something
/// else of: the source's own disks have them.
pub(super) fn were(v: &Value) -> Vec<String> {
    v.arr_at(&["storage", "btrfs"])
        .iter()
        .flat_map(|f| [seeds(f, "merged_seeds"), seeds(f, "emptied_seeds")].concat())
        .map(|x| x.0)
        .collect()
}

/// The devices of the `storage.btrfs` entry FS, those that weren't a seed's
/// first: they mount it on the source's own disks too, where a seed's mounts
/// the seed.
pub(super) fn by_its_own(fs: &Value) -> Vec<String> {
    let theirs: Vec<Option<String>> = seeds(fs, "merged_seeds").into_iter().map(|x| x.1).collect();
    let mut devs = strs(fs, "devices");
    devs.sort_by_key(|d| theirs.contains(&Some(d.clone())));
    devs
}

/// The seed devices of the layout V that weren't mounted by themselves.
pub(super) fn as_found(v: &Value) -> Vec<Seed> {
    let mut out: Vec<Seed> = Vec::new();
    for fs in v.arr_at(&["storage", "btrfs"]) {
        for x in ["seeds", "merged_seeds", "emptied_seeds"]
            .iter()
            .flat_map(|k| fs.arr_at(&[k]))
        {
            let (Some(id), Some(dev)) = (s(x, "uuid"), s(x, "device")) else {
                continue;
            };
            let was = x.get("content");
            let was = was.or_else(|| find_device(v, &dev)?.get("content"));
            let Some(content) = was.filter(|c| uuid(c).eq_ignore_ascii_case(&id)) else {
                continue;
            };
            if mounted(v, &id) {
                continue;
            }
            match out.iter_mut().find(|y| y.dev == dev) {
                Some(y) => y.devs.extend(strs(fs, "devices")),
                None => out.push(Seed {
                    dev,
                    content: content.clone(),
                    on_it: uuid(fs),
                    devs: strs(fs, "devices"),
                }),
            }
        }
    }
    out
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
/// them: the restore makes that.  `merged_seeds` keeps what they were, their
/// content too (`as_found`).  A layout with none, or done already, stays as
/// it is, but for its `mounted_lines`.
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
        let (kept, mut taken): (Vec<Value>, Vec<Value>) =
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
            for x in &mut taken {
                let was = s(x, "device").and_then(|d| find_device(v, &d)?.get("content").cloned());
                x.put("content", was.unwrap_or(Value::Null));
            }
            for_each_device_mut(v, |d| {
                if s(d, "name").is_some_and(|n| theirs.contains(&n)) {
                    if let Some(c) = d.get_mut("content") {
                        *c = one_of(&own, c);
                    }
                }
            });
            let first = devs.first().cloned();
            devs.extend(theirs.clone());
            devs.sort_by_key(|d| devid(v, d));
            one_name(v, &devs);
            for u in taken.iter().filter_map(|x| s(x, "uuid")) {
                rename(v, &u, &me);
            }
            if let Some(first) = first {
                by_own(v, &theirs, &first);
            }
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

/// The layout V, `merged`, with each btrfs that --reformat makes another
/// filesystem of, for its mount at one of MOUNTS, on its own devices alone:
/// the new one takes no second device, and the seeds were its own, so theirs
/// hold nothing (`emptied_seeds`).  A line of fstab that named one of those
/// names the new one, by its UUID.  None where there is no such btrfs.
pub(super) fn apart(v: &Value, mounts: &[&str]) -> Option<Value> {
    let mut out: Option<Value> = None;
    for (i, fs) in v.arr_at(&["storage", "btrfs"]).iter().enumerate() {
        let theirs: Vec<String> = seeds(fs, "merged_seeds")
            .into_iter()
            .filter_map(|x| x.1)
            .collect();
        let all = strs(fs, "devices");
        let its = |e: &&Value| {
            s(e, "file").is_some_and(|f| mounts.contains(&f.as_str()))
                && s(e, "resolves_to").is_some_and(|d| all.contains(&d))
        };
        let own: Vec<String> = all
            .iter()
            .filter(|d| !theirs.contains(d))
            .cloned()
            .collect();
        if own.is_empty()
            || own.len() == all.len()
            || !v.arr_at(&["storage", "fstab"]).iter().any(|e| its(&e))
        {
            continue;
        }
        let v = out.get_or_insert_with(|| v.clone());
        for_each_device_mut(v, |d| {
            if s(d, "name").is_some_and(|n| theirs.contains(&n)) {
                d.put("content", Value::Null);
            }
        });
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) {
            for e in a {
                if !s(e, "resolves_was").is_some_and(|d| theirs.contains(&d)) {
                    continue;
                }
                // (The label was both's.)
                let was = s(e, "spec").unwrap_or_default();
                if by_uuid(&was).is_none() && !was.starts_with("LABEL=") {
                    e.put("spec", format!("UUID={}", uuid(fs)));
                    e.put("spec_was", was);
                }
            }
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "btrfs"]) {
            let was = fs.get("merged_seeds").cloned().unwrap_or(Value::Null);
            a[i].put("devices", own);
            a[i].put("merged_seeds", Vec::<Value>::new());
            a[i].put("emptied_seeds", was);
        }
    }
    out
}

/// The btrfs that the source had mounted at FILE, where it is built on the
/// btrfs SEED: its UUID.
pub(super) fn mounted_on(v: &Value, file: &str, seed: &str) -> Option<String> {
    let d = mounted_at(v, file)?;
    let all = v.arr_at(&["storage", "btrfs"]);
    let its = all.iter().filter(|f| strs(f, "devices").contains(&d));
    let seed = seed.to_ascii_lowercase();
    its.filter(|f| seeds(f, "seeds").iter().any(|x| x.0 == seed))
        .map(uuid)
        .next()
}

/// What the plan has to count (`Builder::reformat_rooms`) for the btrfs
/// that change C makes another filesystem of, where it had more devices
/// than the one it is on in V, the layout before the change; None for any
/// other.
pub(super) fn reformatted(v: &Value, c: &Change) -> Option<Value> {
    let all = v.arr_at(&["storage", "btrfs"]);
    let fs = all
        .iter()
        .find(|f| s(f, "uuid").as_ref() == Some(&c.uuid))?;
    let content = find_device(v, &c.src)?.get("content")?;
    if c.from != "btrfs" || !short(fs, content) {
        return None;
    }
    let was = seeds(fs, "emptied_seeds");
    let (what, then) = if was.is_empty() {
        let under = seeds(fs, "seeds");
        (short_words(v, fs, content).0, seeds_then(v, &under, None))
    } else {
        let theirs: Vec<&str> = was.iter().filter_map(|x| x.1.as_deref()).collect();
        (
            format!("btrfs {} was built on {}", c.uuid, seed_words(v, &was)),
            format!(
                "; {} {} left empty, and what it had changed or deleted of the files there isn't in the backup",
                said(v, &theirs),
                if theirs.len() == 1 { "is" } else { "are" }
            ),
        )
    };
    // (A subvolume whose line of fstab the source hadn't mounted, too.)
    let not_there = std::iter::once(&c.mount)
        .chain(&c.folded)
        .filter(|f| mounted_at(v, f).is_none())
        .count();
    let out = c.unmounted.len() + c.snapshots.len() + not_there;
    Some(
        Obj::new()
            .set("device", c.src.as_str())
            .set("what", format!("--reformat {}={}: {what}", c.mount, c.to))
            .set("then", then)
            .set("all_devices", !was.is_empty())
            .set("mounted", mounted(v, &uuid(fs)))
            .set("used_bytes", content.get_u64_lenient("bytes_used"))
            .set("left_out", leaves_out(fs, out))
            .build(),
    )
}

/// An fstab line of a btrfs by a name (LABEL=) that several have resolves to
/// the one the source had mounted there: a dump by a bko-holt from before
/// 2026-12-24 took the first with it, which is the seed's device where a
/// btrfs is built on one, and the files would go there.
fn mounted_lines(v: &mut Value) {
    let at: Vec<Option<String>> = v
        .arr_at(&["storage", "fstab"])
        .iter()
        .map(|e| mounted_at(v, &s(e, "file")?))
        .collect();
    let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
        return;
    };
    for (e, on) in a.iter_mut().zip(at) {
        let same = e
            .get("ambiguous")
            .map(|x| strs(x, "devices"))
            .unwrap_or_default();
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

/// What of the btrfs FS's used bytes was metadata, 0 where the dump doesn't
/// say.
fn metadata_used(fs: &Value) -> u64 {
    fs.u64_at(&["metadata", "bytes_used"]).unwrap_or(0)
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

/// Whether the source had the btrfs UUID of V mounted itself.
fn mounted(v: &Value, u: &str) -> bool {
    v.arr_at(&["storage", "btrfs"]).iter().any(|f| {
        uuid(f).eq_ignore_ascii_case(u) && f.get("mounted").and_then(Value::as_bool) == Some(true)
    })
}

/// Whether the btrfs UUID has all its devices in the layout V.
fn counts_alone(v: &Value, u: &str) -> bool {
    v.arr_at(&["storage", "btrfs"])
        .iter()
        .filter(|f| uuid(f) == u)
        .any(|f| {
            let devs = strs(f, "devices");
            let c = devs.first().and_then(|d| find_device(v, d)?.get("content"));
            c.is_some_and(|c| !short(f, c))
        })
}

/// The devices of the layout V, none of DEVS, that hold a btrfs which has
/// all its devices there.
fn other_btrfs(v: &Value, devs: &[String]) -> Vec<String> {
    all_devices(v)
        .filter_map(|d| s(d, "name"))
        .filter(|d| !devs.contains(d) && on(v, d).is_some_and(|u| counts_alone(v, &u)))
        .collect()
}

/// Why the btrfs FS (content C) of V has fewer devices there than it counts
/// (`short`), and what to do on the source about too little room for it.
fn short_words(v: &Value, fs: &Value, c: &Value) -> (String, String) {
    let (id, devs, under) = (uuid(fs), strs(fs, "devices"), seeds(fs, "seeds"));
    if under.is_empty() {
        // (A dump that says `seeds`, none, has looked.)
        let mut others = other_btrfs(v, &devs);
        others.retain(|_| fs.get("seeds").is_none());
        let mut way = MORE_ROOM.to_string();
        let mut may = String::new();
        if !others.is_empty() {
            way = format!(
                "dump the source again with this bko-holt, which says whether it is, or {way}"
            );
            may = format!(
                ", or is a seed device it is built on, which an older bko-holt's dump doesn't say (another btrfs is on {})",
                said(v, &others)
            );
        }
        let what = format!(
            "btrfs {id} counts {} devices, and the dump has {} of them ({}): the rest was missing{may}",
            counts(c),
            devs.len(),
            said(v, &devs)
        );
        return (what, way);
    }
    let stay = staying(v);
    let mut why: Vec<&str> = Vec::new();
    for w in under.iter().filter_map(|x| stay.get(&x.0)) {
        if !w.is_empty() && !why.contains(&w.as_str()) {
            why.push(w);
        }
    }
    (
        format!(
            "btrfs {id} was built on {}, which can't be one of its devices here: {}",
            seed_words(v, &under),
            why.join("; ")
        ),
        "change that on the source, or add a device to it there (btrfs device add), and dump it again".to_string(),
    )
}

/// What becomes of the seeds UNDER a btrfs of V that stay by themselves, but
/// for the one the btrfs's files go to (GOES).
fn seeds_then(v: &Value, under: &[(String, Option<String>)], goes: Option<&str>) -> String {
    let mut then = String::new();
    for (u, d) in under {
        let Some(d) = d.as_ref().filter(|d| find_device(v, d).is_some()) else {
            continue;
        };
        then = then + "; " + &said(v, &[d]);
        // One nothing had mounted: what it held is in this one's backup, not
        // in one of its own.
        then += if goes == Some(u) {
            " is no seed any more"
        } else if mounted(v, u) {
            " is made a btrfs of its own, no seed any more"
        } else {
            " is made a btrfs of its own, empty and no seed any more"
        };
    }
    then
}

/// Why the used bytes of the btrfs FS aren't what the backup has of it,
/// which leaves N of its subvolumes out: None where it has it all.
fn leaves_out(fs: &Value, n: usize) -> Option<String> {
    if !matches!(fs.get("subvolumes"), Some(Value::Arr(_))) {
        return Some("the dump doesn't list its subvolumes, so whether the backup leaves some out, and the rest fits, isn't known".into());
    }
    (n > 0).then(|| {
        let many = if n == 1 { "" } else { "s" };
        format!(
            "the backup leaves out {n} of its subvolume{many}, so whether the rest fits isn't known"
        )
    })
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

/// How often PROFILE stores each byte (raid5 and raid6 as once: `room` has
/// their parity).
fn copies(profile: &str) -> u64 {
    match profile {
        "dup" | "raid1" | "raid10" => 2,
        "raid1c3" => 3,
        "raid1c4" => 4,
        _ => 1,
    }
}

/// The profile of RECORDED (the source's, which may have had chunks of
/// several) for a btrfs on devices of SIZES that is to hold NEED, by the
/// profile: the first that has the room, else the one with the most; none of
/// them where they take more devices.
fn choose(recorded: &[String], sizes: &[u64], need: impl Fn(&str) -> u64) -> Option<String> {
    let can: Vec<&String> = recorded
        .iter()
        .filter(|p| fewest(p) <= sizes.len())
        .collect();
    can.iter()
        .find(|p| room(p, sizes) >= need(p))
        .or_else(|| can.iter().max_by_key(|p| room(p, sizes)))
        .map(|p| (*p).clone())
}

const MIB: u64 = 1 << 20;

/// What a btrfs on devices of SIZES takes of them for METADATA in PROFILE and
/// for itself: a chunk is as big as mkfs.btrfs 7.3 makes the first, and what
/// it holds is stored as often as PROFILE says, with a tenth to spare, as the
/// system chunk is; each device's first MiB isn't used.
fn overhead(profile: &str, sizes: &[u64], metadata: u64) -> u64 {
    let (n, all) = (copies(profile), sizes.iter().sum::<u64>());
    let (first, system) = match all / MIB {
        _ if fewest(profile) == 1 && n == 1 => (8 * MIB, 4 * MIB),
        0..2560 => ((all / 10).max(n * 32 * MIB), n * 8 * MIB),
        2560..=51200 => (n * 256 * MIB, n * 8 * MIB),
        _ => (n * 1024 * MIB, n * 8 * MIB),
    };
    first.max(n * (metadata + metadata / 10)) + system + sizes.len() as u64 * MIB
}

/// The smallest device mkfs.btrfs (7.3, its `btrfs_min_dev_size`) makes a
/// btrfs of these profiles on, NODE its node size where data and metadata
/// share their chunks (mixed block groups).
fn smallest(data: &str, metadata: &str, mixed: Option<u64>) -> u64 {
    if let Some(node) = mixed {
        return 2 * (4 * MIB + 1024 * node);
    }
    let of = |p: &str, one: u64, more: u64| match p {
        "single" => one,
        "dup" => 2 * more,
        _ => more,
    };
    (21 + of(metadata, 16, 40) + of(data, 8, 64)) * MIB
}

/// What a btrfs of the layout is made as, where its devices here aren't
/// simply those it was on.
struct Made {
    /// Its entry, with one allocation profile of each kind, for mkfs.
    fs: Value,
    used: u64,
    need: u64,
    room: u64,
    /// Its devices that are too small for mkfs.btrfs, and what it takes.
    small: Vec<String>,
    least: u64,
    /// The profiles the source had that take more devices, and those made,
    /// each as the end of a line.
    changed: Vec<String>,
}

impl Made {
    /// Whether the files fit, or aren't known not to.
    fn fits(&self) -> bool {
        self.used == 0 || self.need <= self.room
    }

    /// What they take and what there is, after `they take`.
    fn numbers(&self) -> String {
        format!(
            "{}, need {} with room to spare, and it has {}",
            human(self.used),
            human(self.need),
            human(self.room)
        )
    }
}

/// What to do on the source about a btrfs whose files don't fit.
const MORE_ROOM: &str = "make room on the source, or add a device to it there (btrfs device add), and dump and back it up again";

/// Where the restore puts the files of a btrfs whose seeds stay by
/// themselves: fstab's lines that the source had it mounted at may mount a
/// seed's device.
struct Goes {
    /// The seed (a btrfs's UUID), its device, and those mount points.
    seed: String,
    dev: String,
    at: Vec<String>,
    /// Whether some go to its own devices all the same.
    own: bool,
}

/// `fstab's line for /a VERBs`, or `fstab's lines for /a, /b VERB`.
fn lines(at: &[String], verb: &str) -> String {
    let (many, end) = if at.len() == 1 { ("", "s") } else { ("s", "") };
    format!("fstab's line{many} for {} {verb}{end}", at.join(", "))
}

/// DEVS of the layout V as a line names them, a LUKS mapping's or an LV's
/// with its name (dm-0 is another one after a reboot).
fn said<T: AsRef<str>>(v: &Value, devs: &[T]) -> String {
    let each: Vec<String> = devs
        .iter()
        .map(|d| find_device(v, d.as_ref()).map_or_else(|| d.as_ref().to_string(), named))
        .collect();
    each.join(", ")
}

/// What the note of the btrfs FS of the layout V, made on the seeds' devices
/// THEIRS too, says of the source's swap files on it: Linux takes one that is
/// on one device only, as each was, and the restore writes it wherever there
/// is room.
fn swap_words(v: &Value, fs: &Value, theirs: &[&str]) -> String {
    let devs = strs(fs, "devices");
    let mounts = v.arr_at(&["storage", "mounts"]);
    let here = |f: &String| {
        mounts
            .iter()
            .filter_map(|m| Some((s(m, "target")?, m)))
            .filter(|(at, _)| super::reformat::under(f, at))
            .max_by_key(|(at, _)| at.len())
            .is_some_and(|(_, m)| s(m, "device").is_some_and(|d| devs.contains(&d)))
    };
    let mut files = super::reformat::all_swap_files(v);
    files.retain(here);
    if files.is_empty() {
        return String::new();
    }
    // (More of its own, and it may be on two still.)
    let out = if devs.len() == theirs.len() + 1 {
        format!(
            "take {} out of the btrfs (btrfs device remove), if the rest has room for its files, or ",
            said(v, theirs)
        )
    } else {
        String::new()
    };
    let many = if files.len() == 1 { "" } else { "s" };
    format!(
        "; the swap file{many} {} may come back on more than one of these devices, and Linux takes one that is on one device only: where swapon refuses it on the restored system, {out}put the swap on another filesystem",
        files.join(", ")
    )
}

/// The seeds L of the layout V as a line names them.
fn seed_words(v: &Value, l: &[(String, Option<String>)]) -> String {
    let each: Vec<String> = l
        .iter()
        .map(|(u, d)| {
            let d = d.as_ref().map(|d| said(v, &[d]));
            format!("{} (btrfs {u})", d.as_deref().unwrap_or("not in the dump"))
        })
        .collect();
    let many = if l.len() == 1 { "" } else { "s" };
    format!("the seed device{many} {}", each.join(", "))
}

/// The problem of the btrfs FS that the source starts from, or has its
/// boot files on, by the UUID of the seed it is built on.
pub(super) fn seed_boots(v: &Value, fs: &Value) -> Option<Problem> {
    let (id, under) = (uuid(fs), seeds(fs, "seeds"));
    let devs = strs(fs, "devices");
    let at = ["/", "/boot"]
        .into_iter()
        .find(|f| mounted_at(v, f).is_some_and(|d| devs.contains(&d)))?;
    let ours = std::slice::from_ref(&id);
    let named = |x: &&(String, Option<String>)| boot_names(v, &x.0, ours);
    let seed = under.iter().find(named)?;
    if boot_file_names(v, &id) {
        return None;
    }
    let text = format!(
        "btrfs {id}, mounted at {at}, was built on {}, and the boot configuration names the seed for it: a restore makes no seed, and the restored system wouldn't start; on the source, put UUID={id} in place of the seed's in the boot configuration and fstab, start it once that way, then dump and back up again",
        seed_words(v, std::slice::from_ref(seed))
    );
    Some(Problem::new(ProblemCode::Unsupported, text).with("what", "btrfs_seed_boot"))
}

impl Builder<'_> {
    /// How the btrfs FS (content C) is made where it was built on seeds or
    /// has fewer devices here (`short`); None for any other.
    fn made_of(&self, fs: &Value, c: &Value) -> Option<Made> {
        if seeds(fs, "merged_seeds").is_empty() && !short(fs, c) {
            return None;
        }
        let metadata = metadata_used(fs);
        Some(self.counted(fs, c, c.get_u64_lenient("bytes_used"), metadata))
    }

    /// How the btrfs FS (content C) is made to hold USED, METADATA of it
    /// metadata (0: not known, and then 5% of USED is allowed for its copy).
    fn counted(&self, fs: &Value, c: &Value, used: Option<u64>, metadata: u64) -> Made {
        let was = seeds(fs, "merged_seeds");
        let devs = strs(fs, "devices");
        let sizes: Option<Vec<u64>> = devs.iter().map(|d| self.bytes_here(d, 0)).collect();
        // (No size, no telling what fits: as though USED weren't known.)
        let used = used.filter(|_| sizes.is_some());
        let (used, sizes) = (used.unwrap_or(0), sizes.unwrap_or(vec![0; devs.len()]));
        let mut made = Made {
            fs: fs.clone(),
            used,
            need: 0,
            room: 0,
            small: Vec::new(),
            least: 0,
            changed: Vec::new(),
        };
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
        let mut has = ["dup", "single"].map(str::to_string);
        let need = |data: &str, metadata_in: &str| {
            let over = overhead(metadata_in, &sizes, metadata) / copies(data);
            used + (used / 20).max(over.saturating_sub(metadata))
        };
        for (i, (kind, alone)) in [("metadata", "dup"), ("data", "single")]
            .into_iter()
            .enumerate()
        {
            let recorded: Vec<String> = fs
                .arr_at(&["allocation_profiles", kind])
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
            let to_hold = |p: &str| if i == 0 { 0 } else { need(p, &has[0]) };
            let p = choose(&recorded, &sizes, to_hold).unwrap_or_else(|| {
                if let [first, ..] = recorded.as_slice() {
                    made.changed.push(format!(
                        "; its {kind} was {first}, which takes {} devices, and is made {alone}",
                        fewest(first)
                    ));
                }
                alone.to_string()
            });
            has[i].clone_from(&p);
            if !recorded.is_empty() || !was.is_empty() && !mixed {
                profiles.put(kind, vec![p]);
            }
        }
        made.changed.reverse(); // (data first)
        let [meta, data] = &has;
        (made.need, made.room) = (need(data, meta), room(data, &sizes));
        let node = c.get_u64_lenient("node_size").filter(|_| mixed);
        made.least = smallest(data, meta, node);
        let small = devs.iter().zip(&sizes);
        let small = small.filter(|(_, size)| (1..made.least).contains(*size));
        made.small = small.map(|(d, _)| d.clone()).collect();
        made.fs.put("allocation_profiles", profiles);
        made
    }

    /// Where the files of the btrfs FS go that aren't put on its own
    /// devices: None where they all are.
    fn goes(&self, fs: &Value, under: &[(String, Option<String>)]) -> Option<Goes> {
        let v = &self.layout.v;
        let devs = strs(fs, "devices");
        let mut to: Option<Goes> = None;
        for e in v.arr_at(&["storage", "fstab"]) {
            let (Some(at), Some(d)) = (s(e, "file"), s(e, "resolves_to")) else {
                continue;
            };
            let its = mounted_at(v, &at).is_some_and(|m| devs.contains(&m));
            let seed = on(v, &d).filter(|u| under.iter().any(|x| x.0 == *u));
            match (seed.filter(|_| its), &mut to) {
                (None, _) => {}
                (Some(seed), None) => {
                    let (at, own) = (vec![at], false);
                    to = Some(Goes {
                        seed,
                        dev: d,
                        at,
                        own,
                    });
                }
                (Some(seed), Some(g)) => {
                    g.own |= seed != g.seed;
                    g.at.push(at);
                }
            }
        }
        let mut to = to?;
        to.own |= v
            .arr_at(&["storage", "backup_sources"])
            .iter()
            .filter(|b| s(b, "device").is_some_and(|d| devs.contains(&d)))
            .any(|b| s(b, "path").is_some_and(|p| !to.at.contains(&p)));
        Some(to)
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
            // (What is built on a seed says what becomes of it.)
            let seeding = c.get("seeding").and_then(Value::as_bool) == Some(true);
            if seeding && built_on(&self.layout.v, &uuid(&fs)).is_empty() {
                self.seed_note(&fs, &devs);
            }
            let Some(m) = self.made_of(&fs, &c) else {
                continue;
            };
            let was = seeds(&fs, "merged_seeds");
            if !was.is_empty() {
                self.merged_note(&fs, &was, &m);
            }
            let id = uuid(&fs);
            for (old, _, at) in renamed(&self.layout.v) {
                if !was.iter().any(|x| x.0 == old) {
                    continue;
                }
                self.notes.push(format!(
                    "{} the seed {old}, where the source had btrfs {id} mounted: the boot stage gives the line{} that UUID",
                    lines(&at, "name"),
                    if at.len() == 1 { "" } else { "s" }
                ));
            }
            if let Some(p) = seed_boots(&self.layout.v, &fs) {
                self.coded(p);
            } else if !m.small.is_empty() {
                self.too_small(&id, &m);
            } else if short(&fs, &c) {
                self.short_note(&fs, &c, &m, was.is_empty());
            }
        }
        self.reformat_rooms();
    }

    /// The same for each that --reformat makes another filesystem of
    /// (`reformatted`), whose files go to its one device: what the source
    /// had used and 5% more, for what the new one has of its own.
    fn reformat_rooms(&mut self) {
        for r in self
            .layout
            .v
            .arr_at(&["load_reformat", "btrfs_short"])
            .to_vec()
        {
            let (Some(dev), Some(what)) = (s(&r, "device"), s(&r, "what")) else {
                continue;
            };
            let is = |k: &str| r.get(k).and_then(Value::as_bool) == Some(true);
            let room = self.bytes_here(&dev, 0);
            let used = room.and(r.u64_at(&["used_bytes"])).unwrap_or(0);
            let m = Made {
                fs: Value::Null,
                used,
                need: used + used / 20 + 16 * MIB,
                room: room.unwrap_or(0),
                small: Vec::new(),
                least: 0,
                changed: Vec::new(),
            };
            let then = s(&r, "then").unwrap_or_default();
            let to = said(&self.layout.v, &[&dev]);
            if m.fits() || !is("mounted") {
                let fits = if !is("mounted") {
                    "the backup has none of them".to_string()
                } else if used == 0 {
                    "the dump doesn't say how big they are".to_string()
                } else {
                    format!("they are {} and it has {}", human(used), human(m.room))
                };
                self.notes
                    .push(format!("{what}: its files go to {to} alone ({fits}){then}"));
            } else if let Some(but) = s(&r, "left_out") {
                self.notes.push(format!(
                    "{what}: its files go to {to} alone{then}; WARNING: the source's files take {}; {but}",
                    m.numbers()
                ));
            } else {
                let mut way = "make room on the source".to_string();
                if is("all_devices") {
                    way = format!(
                        "leave out --reformat, which makes it on all its devices, or {way}"
                    );
                }
                let text = format!("{what}; on {to} alone its files won't fit");
                self.wont_fit(&text, "", &way, &[dev], &m);
            }
        }
    }

    /// The note for the btrfs FS on DEVS, a seed that nothing is built on.
    fn seed_note(&mut self, fs: &Value, devs: &[String]) {
        let text = format!(
            "btrfs {} ({}) was a seed device, which Linux mounts read-only: it's made as an ordinary btrfs, which it mounts writable unless fstab says ro (btrfstune -S 1, with it unmounted, makes it a seed again)",
            uuid(fs),
            said(&self.layout.v, devs)
        );
        self.coded_note(
            Note::new(NoteCode::NotRestored, text)
                .with("device", devs[0].as_str())
                .with("what", "btrfs_seed"),
        );
    }

    /// The note for the btrfs FS, made as M on the seeds WAS too.
    fn merged_note(&mut self, fs: &Value, was: &[(String, Option<String>)], m: &Made) {
        let id = uuid(fs);
        let theirs: Vec<&str> = was.iter().filter_map(|x| x.1.as_deref()).collect();
        let files = if mounted(&self.layout.v, &id) {
            ", with its files as they were"
        } else {
            ""
        };
        let text = format!(
            "btrfs {id} was built on {}: it's made as one ordinary btrfs on {}{files}; {} {} no seed any more, and what it had changed or deleted of the files there isn't in the backup{}{}",
            seed_words(&self.layout.v, was),
            said(&self.layout.v, &strs(fs, "devices")),
            said(&self.layout.v, &theirs),
            if theirs.len() == 1 { "is" } else { "are" },
            m.changed.concat(),
            swap_words(&self.layout.v, fs, &theirs),
        );
        self.coded_note(
            Note::new(NoteCode::NotRestored, text)
                .with("device", theirs.first().copied().unwrap_or_default())
                .with("what", "btrfs_seed"),
        );
    }

    /// The note for the btrfs FS (content C), made as M on fewer devices
    /// than it had; a problem where its files don't fit what they go to.
    /// CHANGED: what M has of the profiles is to say here.
    fn short_note(&mut self, fs: &Value, c: &Value, m: &Made, changed: bool) {
        let id = uuid(fs);
        let devs = strs(fs, "devices");
        let on = said(&self.layout.v, &devs);
        let under = seeds(fs, "seeds");
        let profiles = if changed {
            m.changed.concat()
        } else {
            String::new()
        };
        let (what, way) = short_words(&self.layout.v, fs, c);
        let goes = self.goes(fs, &under);
        let to = goes.as_ref().map(|g| g.seed.as_str());
        let end = profiles.clone() + &seeds_then(&self.layout.v, &under, to);
        if let Some(g) = goes {
            self.at_seed_note(&g, (fs, &on), &what, &end, m);
        } else if m.fits() || !mounted(&self.layout.v, &id) {
            let fits = if !mounted(&self.layout.v, &id) {
                "the backup has none of its files".to_string()
            } else if m.used == 0 {
                "the dump doesn't say how big its files are".to_string()
            } else {
                format!(
                    "its files are {} and it has {}",
                    human(m.used),
                    human(m.room)
                )
            };
            self.notes.push(format!(
                "{what}; it's made as an ordinary btrfs on {on} alone ({fits}){end}"
            ));
        } else if let Some(but) = self.left_out(&id) {
            self.notes.push(format!(
                "{what}; it's made as an ordinary btrfs on {on} alone{end}; WARNING: the source's files take {}; {but}",
                m.numbers()
            ));
        } else {
            let text = format!("{what}; on {on} alone its files won't fit");
            self.wont_fit(&text, &profiles, &way, &devs, m);
        }
    }

    /// Why the used bytes of the btrfs UUID aren't what the backup has of
    /// it: None where the backup has it all.
    fn left_out(&self, u: &str) -> Option<String> {
        let all = self.layout.v.arr_at(&["storage", "btrfs"]);
        let fs = all.iter().find(|f| uuid(f) == u)?;
        let n = self.btrfs_left_out.get(&s(fs, "uuid")?);
        leaves_out(fs, n.copied().unwrap_or(0))
    }

    /// `short_note` of the btrfs ME on its own devices ON, where fstab's
    /// lines put its files on G, a seed's device.  M: as made on its own.
    fn at_seed_note(
        &mut self,
        g: &Goes,
        (me, on): (&Value, &str),
        what: &str,
        then: &str,
        m: &Made,
    ) {
        let id = &uuid(me);
        let all = self.layout.v.arr_at(&["storage", "btrfs"]);
        let Some(fs) = all.iter().find(|f| uuid(f) == g.seed).cloned() else {
            return;
        };
        let c = self.layout.content(&g.dev).cloned().unwrap_or(Value::Null);
        let used = Some(m.used).filter(|u| *u > 0);
        let its = self.counted(&fs, &c, used, metadata_used(me));
        let dev = said(&self.layout.v, &[&g.dev]);
        let to = format!("{what}; {} {dev}", lines(&g.at, "mount"));
        let fits = its.fits();
        if g.own {
            // Which files are where isn't in the dump.
            let warning = if fits && m.fits() {
                ""
            } else {
                ", so whether they fit isn't known: WARNING: the restore may run out of space"
            };
            self.notes.push(format!(
                "{to}, so its files there go to that and the rest to {on}: they are {} in all, {dev} has {} and {on} {}{warning}{then}",
                human(m.used),
                human(its.room),
                human(m.room)
            ));
        } else if fits {
            let size = if its.used == 0 {
                "the dump doesn't say how big they are".to_string()
            } else {
                format!(
                    "they are {} and it has {}",
                    human(its.used),
                    human(its.room)
                )
            };
            self.notes.push(format!(
                "{to}, so its files go there ({size}); {on} is made a btrfs of its own, empty{then}"
            ));
        } else if let Some(but) = self.left_out(id) {
            self.notes.push(format!(
                "{to}, so its files go there; {on} is made a btrfs of its own, empty{then}; WARNING: the source's files take {}; {but}",
                its.numbers()
            ));
        } else {
            let way = format!("give that line UUID={id} on the source and dump it again");
            let text = format!("{to}, so its files go there, and won't fit");
            self.wont_fit(&text, "", &way, &strs(&fs, "devices"), &its);
        }
    }

    /// The problem of the btrfs ID, made as M, with a device that
    /// mkfs.btrfs makes none on (`btrfs device add` takes smaller ones).
    fn too_small(&mut self, id: &str, m: &Made) {
        let sizes: Vec<String> = m
            .small
            .iter()
            .map(|d| {
                let size = human(self.bytes_here(d, 0).unwrap_or(0));
                format!("{} ({size})", said(&self.layout.v, &[d]))
            })
            .collect();
        let whole = m.small.iter().all(|d| self.whole_disk(d));
        let bigger = if whole { "give a bigger disk, or " } else { "" };
        let text = format!(
            "btrfs {id} can't be made on {}: mkfs.btrfs takes no device under {}; {bigger}on the source, add a bigger one to it (btrfs device add), take the small one out (btrfs device remove), and dump and back it up again",
            sizes.join(", "),
            human(m.least)
        );
        self.coded(
            Problem::new(ProblemCode::Unsupported, text)
                .with("what", "btrfs_device_too_small")
                .with("dev", m.small[0].as_str()),
        );
    }

    fn whole_disk(&self, dev: &str) -> bool {
        self.layout.disks.iter().any(|d| d.name == dev)
    }

    /// The problem of files that don't fit DEVS, as M counts them: TEXT says
    /// whose, WAY what to do on the source.
    fn wont_fit(&mut self, text: &str, then: &str, way: &str, devs: &[String], m: &Made) {
        let first = devs.first().cloned().unwrap_or_default();
        let mut disk = self.layout.disks.iter().map(|d| d.name.clone());
        let disk = disk.find(|d| self.layout.on_disks(&first, std::slice::from_ref(d), 0));
        // (A whole disk's fills the target by itself; --fit refuses one of
        // several devices.)
        let grow = match (devs.len(), &disk) {
            (1, Some(d)) if *d == first => ", or give a bigger disk".to_string(),
            (1, Some(d)) => {
                let first = said(&self.layout.v, &[&first]);
                format!(", or give a bigger disk and let {first} grow (--fit {d}=fill)")
            }
            _ if devs.iter().all(|d| self.whole_disk(d)) => ", or give bigger disks".to_string(),
            _ => String::new(),
        };
        let text = format!("{text}: they take {}{then}; {way}{grow}", m.numbers());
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes that mkfs.btrfs 7.3 refused on plain files, and the first
    /// chunks it made (2026-12-24).
    #[test]
    fn what_mkfs_btrfs_takes() {
        for (data, metadata, mib) in [
            ("single", "single", 45),
            ("single", "dup", 109),
            ("dup", "single", 165),
            ("dup", "dup", 229),
            ("raid1", "raid1", 125),
        ] {
            assert_eq!(
                smallest(data, metadata, None),
                mib * MIB,
                "{data} {metadata}"
            );
        }
        assert_eq!(smallest("single", "single", Some(4096)), 16 * MIB);

        // (Metadata chunks, system chunks and a MiB a device.)
        for (profile, sizes, want) in [
            ("single", &[400][..], 8 + 4 + 1),
            ("dup", &[130], 64 + 16 + 1),
            ("dup", &[400], 64 + 16 + 1),
            ("dup", &[1000], 100 + 16 + 1),
            ("dup", &[3000], 512 + 16 + 1),
            ("dup", &[51201], 2048 + 16 + 1),
            ("raid1", &[400, 400], 80 + 16 + 2),
            ("raid1", &[2048, 2048], 512 + 16 + 2),
            ("raid1c3", &[500, 500, 500], 150 + 24 + 3),
        ] {
            let sizes: Vec<u64> = sizes.iter().map(|x| x * MIB).collect();
            assert_eq!(
                overhead(profile, &sizes, 0),
                want * MIB,
                "{profile} {sizes:?}"
            );
        }
        assert_eq!(overhead("dup", &[200 * MIB], 100 * MIB), (220 + 17) * MIB);
    }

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
            choose(&l, &sizes, |_| need)
        };
        assert_eq!(of(&["raid1", "single"], 150).as_deref(), Some("raid1"));
        assert_eq!(of(&["raid1", "single"], 151).as_deref(), Some("single"));
        assert_eq!(of(&["dup", "raid1"], 999).as_deref(), Some("dup"));
        assert_eq!(of(&["raid1c4"], 1), None);
        assert_eq!(of(&[], 1), None);
    }
}
