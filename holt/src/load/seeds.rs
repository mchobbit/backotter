//! A btrfs that has fewer devices here than on the source: one built on a
//! seed device, and one with a device missing, mostly a mirror with a dead
//! disk.
//!
//! `btrfstune -S 1 A` makes the btrfs on A a seed, which mounts read-only,
//! and `btrfs device add B` on its mount makes a new btrfs on both, with a
//! UUID of its own.  A restore doesn't make that again (the user's decision,
//! 2026-12-24).  The dump says what is built on what (`seeds`), and the plan
//! stops at it, whatever the target: `--accept-empty A` puts all its files
//! on B alone, and A comes back an empty btrfs without its label, which B's
//! has too.  Where something of the source names A there is no yes: it would
//! find the empty one.  Where the backup hasn't the files of B either, or
//! not all of them (another mount hid it, or it is beside an own tree), the
//! same question says that instead (`sprout_lost`).  A seed device that
//! several are built on is one question, which says it of each.
//!
//! What has fewer devices is made on those that are here, with profiles that
//! they allow, and the plan warns with the numbers.

use super::Stage;
use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{btrfs_all_raw, find_device, for_each_device_mut, raw_device_names};
use super::sizes::named;
use super::unbacked::{names_of, source_devices};
use crate::covered;
use crate::json::Value;
use crate::report::human;

/// The smallest device mkfs.btrfs 7.3 makes a btrfs on with its data once
/// and its metadata twice (dup).
pub(super) const LEAST: u64 = 109 << 20;

/// The notes' `what` for a seed device.
pub(super) const WHAT: &str = "btrfs_seed";

/// Why no backup has the files of a btrfs built on a seed device, or not all
/// of them: `only_copy`'s `why` and `way`, and that why within a sentence.
#[derive(Clone)]
struct Lost {
    lack: &'static str,
    way: Option<String>,
    why: String,
}

/// A btrfs built on a seed device, as the question about that device says it.
#[derive(Clone)]
struct Sprout {
    id: String,
    /// Its own devices.
    on: String,
    numbers: String,
    lost: Option<Lost>,
}

/// What to do first for the next backup to have the files.
fn first(l: &Lost) -> &str {
    l.way
        .as_deref()
        .unwrap_or("back it up another way (or copy off what it holds)")
}

/// The question about the seed device DEV (SAID in full) of the btrfs SEED,
/// which comes back empty: one, whatever is built on it (ALL, not empty), as
/// one yes is for all of it.  Its `why` and `way` are the first's whose files
/// no backup has, or not all of them.
fn question(dev: &str, said: &str, seed: &str, all: &[Sprout]) -> Problem {
    // autorewritten
    let text = match all {
        [x] => about_one(dev, said, seed, x),
        _ => about_several(dev, said, seed, all),
    };
    let ids: Vec<&str> = all.iter().map(|x| x.id.as_str()).collect();
    let p = Problem::new(ProblemCode::OnlyCopy, text)
        .with("dev", dev)
        .with("type", "btrfs")
        .with("seed_of", ids.join(" "));
    match all.iter().find_map(|x| x.lost.as_ref()) {
        Some(l) => p.with("why", l.lack).with("way", l.way.clone()),
        None => p,
    }
}

/// The question's text where X alone is built on the seed device.
fn about_one(dev: &str, said: &str, seed: &str, x: &Sprout) -> String {
    // autorewritten
    let (id, on, numbers) = (&x.id, &x.on, &x.numbers);
    let is = format!(
        "btrfs {id} ({on}) is built on the seed device {said} (btrfs {seed}), \
         which a restore doesn't make again"
    );
    match &x.lost {
        None => format!(
            "{is}: all its files would go to {on} alone ({numbers}), \
             {dev} would come back EMPTY, without its label, \
             and what was changed or deleted since {dev} became a seed is on {dev} alone, \
             which a restore onto the source's own disk erases; \
             on the source, take the seed out (btrfs device remove, on the mounted btrfs), \
             then dump and back up again, or give --accept-empty {dev} to restore it so"
        ),
        Some(l) => format!(
            "{is}; {why}: {dev} would come back EMPTY, without its label, \
             and a restore onto the source's own disk erases what is on it; \
             on the source, {first} \
             and take the seed out (btrfs device remove, on the mounted btrfs), \
             then dump and back up again, or give --accept-empty {dev} to restore it so",
            why = l.why,
            first = first(l)
        ),
    }
}

/// The question's text where ALL are built on the seed device.
fn about_several(dev: &str, said: &str, seed: &str, all: &[Sprout]) -> String {
    // autorewritten
    let names: Vec<String> = all
        .iter()
        .map(|x| format!("btrfs {} ({})", x.id, x.on))
        .collect();
    let each: Vec<String> = all
        .iter()
        .map(|x| match &x.lost {
            None => format!(
                "{}: all its files would go to {} alone ({})",
                x.id, x.on, x.numbers
            ),
            Some(l) => format!("{}: {} (on the source, {})", x.id, l.why, first(l)),
        })
        .collect();
    format!(
        "{names} are built on the seed device {said} (btrfs {seed}), \
         which a restore doesn't make again; {each}; \
         {dev} would come back EMPTY, without its label, \
         and a restore onto the source's own disk erases what is on it, \
         also what was changed or deleted since it became a seed; \
         on the source, take the seed out (btrfs device remove, on each mounted btrfs), \
         then dump and back up again, or give --accept-empty {dev} to restore it so",
        names = names.join(" and "),
        each = each.join("; ")
    )
}

/// The text that V has under KEY.
fn s(v: &Value, key: &str) -> Option<String> {
    v.get_str(key).map(str::to_string)
}

/// The texts in the list that V has at PATH.
fn strs(v: &Value, path: &[&str]) -> Vec<String> {
    let texts = v.arr_at(path).iter().filter_map(Value::as_str);
    texts.map(str::to_string).collect()
}

/// V's `uuid` in lower case, "" where it has none.
fn uuid(v: &Value) -> String {
    v.get_str("uuid").unwrap_or_default().to_ascii_lowercase()
}

/// The device of the btrfs that the source had at FILE: None where it had
/// none there, or something else over it.
fn mounted_at<'a>(v: &'a Value, file: &str) -> Option<&'a str> {
    // autorewritten
    let bare = |path: &'a str| path.trim_end_matches('/');
    let file = file.trim_end_matches('/');
    // (The last one mounted there is the one that was seen.)
    let on_top = v
        .arr_at(&["storage", "mounts"])
        .iter()
        .rfind(|m| m.get_str("target").map(bare) == Some(file))?;
    if on_top.get_str("fstype") != Some("btrfs") {
        return None;
    }
    on_top.get_str("device")
}

/// An fstab line of a btrfs by a name (LABEL=) that several have resolves to
/// the one the source had mounted there: a dump by a bko-holt from before
/// 2026-12-24 took the first with it, which is the seed's device where a
/// btrfs is built on one, and the files would go there.  Not a line that
/// resolves to a raw volume (a snapshot's or a clone's) or to a thin pool's
/// own device: load refuses such a dump (commands.rs, `mount`).
pub(super) fn mounted_lines(v: &mut Value) {
    // autorewritten
    let raw = raw_device_names(v);
    let refused = |dev: &str| {
        raw.iter().any(|r| r == dev)
            || v.arr_at(&["storage", "dm_devices"])
                .iter()
                .any(|d| d.get_str("name") == Some(dev) && super::layout::thin_pool_own(v, d))
    };
    // The device that a line is to resolve to, where that is another one.
    let better = |line: &Value| {
        let mounted = mounted_at(v, line.get_str("file")?)?;
        let taken = line.get_str("resolves_to");
        let same_name = line.arr_at(&["ambiguous", "devices"]);
        let wrong = taken != Some(mounted)
            && same_name.iter().any(|d| d.as_str() == Some(mounted))
            && !taken.is_some_and(refused);
        wrong.then(|| mounted.to_string())
    };
    let fstab = v.arr_at(&["storage", "fstab"]);
    let picked: Vec<Option<String>> = fstab.iter().map(better).collect();

    let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) else {
        return;
    };
    for (line, dev) in fstab.iter_mut().zip(picked) {
        let Some(dev) = dev else { continue };
        line.put("resolves_to", dev);
        if let Some(ambiguous) = line.get_mut("ambiguous") {
            ambiguous.put("picked_by", "mounted");
        }
    }
}

/// The seed devices the btrfs FS (its `storage.btrfs` entry) is built on:
/// the btrfs each is of, and its name.
fn seeds(fs: &Value) -> Vec<(String, String)> {
    fs.arr_at(&["seeds"])
        .iter()
        .filter_map(|seed| Some((uuid(seed), s(seed, "device")?)))
        .collect()
}

/// The seed devices of the layout V that come back empty: not one that is a
/// raw volume, whose bytes come back from its image.
fn emptied(v: &Value) -> Vec<String> {
    let raw = raw_device_names(v);
    v.arr_at(&["storage", "btrfs"])
        .iter()
        .flat_map(seeds)
        .map(|(_, dev)| dev)
        .filter(|dev| !raw.contains(dev))
        .collect()
}

/// Those without the label that what is built on them has too.
pub(super) fn without_label(v: &mut Value) {
    let emptied = emptied(v);
    for_each_device_mut(v, |d| {
        if s(d, "name").is_some_and(|name| emptied.contains(&name)) {
            if let Some(content) = d.get_mut("content") {
                content.put("label", Value::Null);
            }
        }
    });
}

/// Whether DEV is one of those.
pub(super) fn is_seed(v: &Value, dev: &str) -> bool {
    emptied(v).iter().any(|d| d == dev)
}

/// Whether TEXT has NAME somewhere without an ASCII letter, a digit, `-` or
/// `_` right after it: /dev/vdc isn't in /dev/vdc1.  (Another character ends
/// the name, so /dev/mapper/vg-a counts as in /dev/mapper/vg-a.old.)
fn has_name(text: &str, name: &str) -> bool {
    let goes_on = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let mut after = text.split(name).skip(1);
    after.any(|rest| !rest.starts_with(goes_on))
}

/// What of the source needs the btrfs SEED on the seed device DEV with its
/// files on it, so that it can't come back empty.
fn needed(v: &Value, seed: &str, dev: &str) -> Option<String> {
    // autorewritten
    let mut btrfs = v.arr_at(&["storage", "btrfs"]).iter();
    if btrfs.any(|fs| uuid(fs) == seed && fs.get_bool("mounted") == Some(true)) {
        return Some("the source had it mounted by itself".into());
    }

    let mut names = vec![seed.to_string(), format!("/dev/{dev}")];
    if let Some(d) = find_device(v, dev) {
        let dm_name = d.str_at(&["dm", "dm_name"]);
        names.extend(dm_name.map(|name| format!("/dev/mapper/{name}")));
        names.extend(s(d, "uuid")); // (a partition's)
    }
    for name in &mut names {
        name.make_ascii_lowercase();
    }
    let names_it = |x: &Value| {
        let text = x.compact().to_ascii_lowercase();
        names.iter().any(|name| has_name(&text, name))
    };

    let mut fstab = v.arr_at(&["storage", "fstab"]).iter();
    if let Some(line) =
        fstab.find(|line| line.get_str("resolves_to") == Some(dev) || names_it(line))
    {
        let file = line.get_str("file").unwrap_or_default();
        return Some(format!("fstab's line for {file} names it"));
    }
    names_it(v.get("boot")?).then(|| "the boot configuration names it".into())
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

/// How many devices the btrfs FS of content C had, where it has fewer here.
fn had(fs: &Value, c: &Value) -> Option<u64> {
    let here = fs.arr_at(&["devices"]).len() as u64;
    c.get_u64_lenient("num_devices").filter(|n| *n > here)
}

/// The btrfs FS (content C) as mkfs.btrfs can make it on the devices it has
/// here: a profile that takes more of them becomes dup for metadata and
/// single for data.  With what was changed so, as the end of a line.
pub(super) fn lowered(mut fs: Value, c: &Value) -> (Value, String) {
    // autorewritten
    if had(&fs, c).is_none() {
        return (fs, String::new());
    }
    let here = fs.arr_at(&["devices"]).len();
    let mut changed = Vec::new();
    for (kind, alone) in [("data", "single"), ("metadata", "dup")] {
        // (A btrfs can have several, after a conversion that didn't end.)
        let profiles = strs(&fs, &["allocation_profiles", kind]);
        let Some(first) = profiles.first() else {
            continue;
        };
        let can = profiles.iter().find(|p| fewest(p) <= here);
        // DECISION(btrfs-with-missing-device): a btrfs that lacked a device is made on those it
        // has, with a profile they allow and a warning. Alternative: refuse, or keep the profile on
        // more disks. Default, not asked.
        if can.is_none() {
            let takes = fewest(first);
            changed.push(format!(
                "; its {kind} was {first}, which takes {takes} devices, and is made {alone}"
            ));
        }
        let made = can.map_or(alone, String::as_str);
        if let Some(all) = fs.get_mut("allocation_profiles") {
            all.put(kind, vec![made]);
        }
    }
    (fs, changed.concat())
}

/// A btrfs that is built on a seed device or has fewer devices here than it
/// had, as the plan's texts say it.
struct Fewer {
    id: String,
    /// Its own devices.
    on: String,
    /// What its files take, and the room they get.
    numbers: String,
    /// The same, and the profiles that are made others (`lowered`).
    made: String,
    /// Why no backup has its files, where it is built on a seed device.
    lost: Option<Lost>,
}

impl Fewer {
    /// It had HAD devices, HERE of them are in the dump, and no seed device.
    fn lacks_devices(&self, had: u64, here: usize) -> Note {
        let (id, on, made) = (&self.id, &self.on, &self.made);
        format!(
            "btrfs {id}: WARNING: it had {had} devices, and the dump has {here} of them ({on}): \
             the rest was missing, or is a seed device, \
             which an older bko-holt's dump doesn't say; \
             it's made on what is here alone: {made}"
        )
        .into()
    }

    /// Its seed device (SAID in full) is a raw volume.
    fn seed_from_image(&self, said: &str) -> Note {
        // autorewritten
        let (id, on, made) = (&self.id, &self.on, &self.made);
        let files = match &self.lost {
            None => ", with all the files".to_string(),
            Some(l) => format!("; its files: {}", l.why),
        };
        format!(
            "btrfs {id}: WARNING: it was built on the seed device {said}, \
             which comes back as it was, from its image; \
             this one is made on {on} alone{files}: {made}"
        )
        .into()
    }

    /// The btrfs SEED on its seed device (SAID in full) can't come back
    /// empty: WHY.
    fn seed_needed(&self, said: &str, seed: &str, why: &str) -> Problem {
        // autorewritten
        let (id, on) = (&self.id, &self.on);
        let files = match &self.lost {
            None => {
                "without the source, the files are in the backup, to be restored by hand".into()
            }
            Some(l) => format!("its files: {}", l.why),
        };
        let text = format!(
            "btrfs {id} ({on}) is built on the seed device {said} (btrfs {seed}), \
             which a restore doesn't make again, and which can't come back empty: {why}; \
             on the source, change that \
             and take the seed out (btrfs device remove, on the mounted btrfs), \
             then dump and back up again; {files}"
        );
        Problem::new(ProblemCode::Unsupported, text).with("what", WHAT)
    }

    /// Its seed device DEV (SAID in full) comes back empty, and that is no
    /// question: there was a yes, or this run makes no filesystem.
    fn seed_emptied(&self, dev: &str, said: &str) -> Note {
        // autorewritten
        let (id, on, made) = (&self.id, &self.on, &self.made);
        let files = match &self.lost {
            None => format!("all the files go to {on} alone"),
            Some(l) => format!("this one is made on {on} alone; its files: {}", l.why),
        };
        let text = format!(
            "btrfs {id}: WARNING: it was built on the seed device {said}, \
             which comes back EMPTY, without its label; {files}: {made}"
        );
        not_restored(dev, text)
    }

    /// One of its devices has only SIZE bytes here.
    fn too_small(&self, size: u64) -> Problem {
        // autorewritten
        let (id, on) = (&self.id, &self.on);
        let text = format!(
            "btrfs {id} ({on}): it's made on fewer devices than it had, \
             and mkfs.btrfs takes none of {}, under {}: \
             restore onto a bigger one (--fit), \
             or take the device out on the source and back up again",
            human(size),
            human(LEAST)
        );
        Problem::new(ProblemCode::Unsupported, text).with("what", "btrfs_device_too_small")
    }

    fn sprout(&self) -> Sprout {
        Sprout {
            id: self.id.clone(),
            on: self.on.clone(),
            numbers: self.numbers.clone(),
            lost: self.lost.clone(),
        }
    }
}

/// The note TEXT on what of DEV, a seed device, isn't as it was.
fn not_restored(dev: &str, text: String) -> Note {
    Note::new(NoteCode::NotRestored, text)
        .with("device", dev)
        .with("what", WHAT)
}

/// The note on the btrfs ID, a seed device itself, on the devices ON, of which
/// DEV is the first.
fn no_seed_again(dev: &str, id: &str, on: &str) -> Note {
    let text = format!(
        "btrfs {id} ({on}) was a seed device, which Linux mounts read-only: \
         it's made as an ordinary btrfs, which it mounts writable unless fstab says ro \
         (btrfstune -S 1, with it unmounted, makes it a seed again)"
    );
    not_restored(dev, text)
}

/// A seed device to ask about.
struct Asked {
    dev: String,
    /// The btrfs it is of.
    seed: String,
    /// What is built on it.
    sprouts: Vec<Sprout>,
}

impl Builder<'_> {
    /// What no backup has of the btrfs on DEVS, which is built on the seed
    /// devices UNDER.  None: a backup has its files.
    fn sprout_lost(&self, devs: &[String], under: &[(String, String)]) -> Option<Lost> {
        // autorewritten
        let v = &self.layout.v;
        if let Some(x) = devs.iter().find_map(|d| self.hidden_on(d)) {
            return Some(Lost {
                lack: x.lack.as_str(),
                way: x.way,
                why: x.why,
            });
        }
        // (A dump without it, an older one, doesn't say what the backup reads.)
        v.at(&["storage", "backup_sources"])?;
        let read = source_devices(self.layout);
        // (An older kernel names the mount by the seed.)
        let mut all = devs.iter().chain(under.iter().map(|(_, d)| d));
        if all.any(|d| read.contains(d)) || self.read_as_cover(devs) {
            return None;
        }
        let (lack, is) = match covered::tree_of(v) {
            Some((os, tree)) => (
                "own_tree",
                format!("the backup of {os} is its own tree, {tree}"),
            ),
            None => ("left_out", "it isn't among what the backup reads".into()),
        };
        Some(Lost {
            lack,
            way: None,
            why: format!("{is}, so no backup of files has what is on it"),
        })
    }

    /// Whether this run plans, or runs one of the stages from partition to
    /// format.  One of later stages alone (or of status or open) makes no
    /// filesystem, and erases no seed.
    fn makes_btrfs(&self) -> bool {
        self.opts.stages().iter().any(|x| {
            matches!(
                x,
                Stage::Plan | Stage::Partition | Stage::Assemble | Stage::Format
            )
        })
    }

    /// The plan's problem or note for each btrfs built on a seed device, and
    /// for each with fewer devices here than it had.
    pub(crate) fn btrfs_seeds(&mut self) {
        // autorewritten
        let v = &self.layout.v;
        let makes = self.makes_btrfs();
        let raw = raw_device_names(v);
        let said = |dev: &str| find_device(v, dev).map_or_else(|| dev.to_string(), named);
        let mut asked: Vec<Asked> = Vec::new();
        let (mut problems, mut notes) = (Vec::new(), Vec::new());
        for fs in v.arr_at(&["storage", "btrfs"]) {
            let devs = strs(fs, &["devices"]);
            // (Load makes none that is on raw volumes alone.)
            if btrfs_all_raw(fs, &raw) {
                continue;
            }
            let Some(first) = devs.first() else { continue };
            let Some(c) = self.layout.content(first) else {
                continue;
            };
            let id = uuid(fs);
            let on = devs.iter().map(|d| said(d)).collect::<Vec<_>>().join(", ");
            if c.get_bool("seeding") == Some(true) && !is_seed(v, first) {
                notes.push(no_seed_again(first, &id, &on));
            }

            let (had, under) = (had(fs, c), seeds(fs));
            if had.is_none() && under.is_empty() {
                continue;
            }
            let sizes: Vec<u64> = devs.iter().filter_map(|d| self.bytes_here(d, 0)).collect();
            let used = c.get_u64_lenient("bytes_used");
            let numbers = format!(
                "the source's files take {} (copies not counted), and it has {}",
                used.map_or("an unknown amount".into(), human),
                human(sizes.iter().sum())
            );
            let (_, profiles) = lowered(fs.clone(), c);
            let fewer = Fewer {
                id,
                on,
                made: format!("{numbers}{profiles}"),
                numbers,
                lost: if under.is_empty() {
                    None
                } else {
                    self.sprout_lost(&devs, &under)
                },
            };
            if let Some(had) = had.filter(|_| under.is_empty()) {
                notes.push(fewer.lacks_devices(had, devs.len()));
            }
            for (seed, dev) in under {
                let accepted = |n: &String| self.opts.accept_empty.contains(n);
                if raw.contains(&dev) {
                    notes.push(fewer.seed_from_image(&said(&dev)));
                } else if let Some(why) = needed(v, &seed, &dev) {
                    problems.push(fewer.seed_needed(&said(&dev), &seed, &why));
                } else if !makes || names_of(self.layout, &dev).iter().any(accepted) {
                    notes.push(fewer.seed_emptied(&dev, &said(&dev)));
                } else {
                    // DECISION(btrfs-on-seed-device): a btrfs built on a seed device is refused
                    // until --accept-empty; then all files go to the added device, and the seed
                    // comes back empty. Alternative: build both again. User, 2026-12-24.
                    let sprout = fewer.sprout();
                    match asked.iter_mut().find(|a| a.dev == dev) {
                        Some(a) => a.sprouts.push(sprout),
                        None => asked.push(Asked {
                            dev,
                            seed,
                            sprouts: vec![sprout],
                        }),
                    }
                }
            }
            let mixed = strs(c, &["features"]).iter().any(|f| f == "mixed_groups");
            if let Some(small) = sizes.iter().find(|b| makes && !mixed && **b < LEAST) {
                problems.push(fewer.too_small(*small));
            }
        }

        // The questions before all other problems.
        let questions = asked
            .iter()
            .map(|a| question(&a.dev, &said(&a.dev), &a.seed, &a.sprouts));
        let problems: Vec<Problem> = questions.chain(problems).collect();
        for p in problems {
            self.coded(p);
        }
        for n in notes {
            self.coded_note(n);
        }
    }
}
