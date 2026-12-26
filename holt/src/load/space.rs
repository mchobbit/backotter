//! Whether what the backup has fits what the restore makes, said before
//! anything is written (docs/design/backup-all-snapshots.md, "The space
//! check"; ZFS: backup-all-zfs-snapshots.md).
//!
//! The dump records how much the live system and each snapshot hold
//! (`crate::btrfs_sizes`, `crate::report::add_zfs_sizes`).  `Builder::space`
//! holds that to the file systems the plan makes.  Most of what it finds is a
//! note.  It refuses only what can't fit, and a refusal must never stop a
//! restore that would have fitted, so both of these must say so (`confirm`):
//!   - the dump: the least that the live system's files take
//!     (`live_sure_bytes`), with nothing on the target compressing them;
//!   - the backup itself, which may hold less than the source had when it was
//!     dumped (files left out, or deleted before they were read): the sizes in
//!     the archiver's listing, asked for only where the first says so.
//!
//! Where the backup can't be asked, there is a warning and no refusal.
//! --no-space-check makes the refusal a warning too.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode};
use super::commands::{Builder, Built, Cmd};
use super::covered::mounted;
use super::fit::{self, By};
use super::landing::Goes;
use super::layout::Layout;
use super::shared::{Sub, slot_child, snapper_slot};
use super::{Options, Stage};
use crate::json::Value;
use crate::report::{human, some_of};
use crate::sys::Sys;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Kept free for the live system: a tenth, but at most this.
const RESERVE_MOST: u64 = 50 << 30;
/// A file of at most this many bytes isn't counted in the backup's listing:
/// it could go into the file system's metadata, whatever its sector size.
const COUNTED_FROM: u64 = 64 * 1024;

/// What `confirm` was told of some doubts: how much of the backup goes onto
/// each, or why that isn't known.
pub(crate) type Asked = (Vec<Doubt>, Result<Vec<u64>, String>);

/// What a restore can't fit, by the dump's figures: `confirm` asks the backup.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Doubt {
    /// What it is, for the message: `btrfs UUID`, `ZFS pool NAME`.
    pub what: String,
    /// `btrfs`, or `zfs`.
    pub fstype: &'static str,
    /// The btrfs's UUID, the pool's name.
    pub id: String,
    /// Where it is mounted.
    pub mounts: Vec<String>,
    /// The least that the live system takes on it, by the dump.
    pub need: u64,
    /// The most that it can hold.
    pub most: u64,
    /// The places of the backup whose files go onto it, and those whose files
    /// don't: a file is of the nearest one above it.
    pub places: Vec<(String, bool)>,
    /// The restore's own exclusions, for the listing.
    pub globs: Vec<String>,
    /// On a bigger disk whose partition keeps its old size: the flag that
    /// grows it, and what it can hold then.
    pub grown: Option<(String, u64)>,
}

/// A subvolume as a dump lists it; None for one without a path.
pub(crate) fn sub_of(v: &Value) -> Option<Sub> {
    let path = v.get_str("path")?;
    let text = |k: &str| v.get_str(k).map(str::to_string);
    let number = |k: &str| v.get(k).and_then(Value::as_u64);
    Some(Sub {
        path: path
            .trim_start_matches("<FS_TREE>/")
            .trim_start_matches('/')
            .to_string(),
        id: number("id"),
        generation: number("gen"),
        uuid: text("uuid"),
        parent_uuid: text("parent_uuid"),
        readonly: v.get("readonly").and_then(Value::as_bool) == Some(true),
    })
}

/// The places in SUBS, the newest first.  Within one tool by its own order
/// (Snapper's number, Timeshift's date), else by ID; between tools the newest
/// one left of each is compared, and the highest ID comes first.  IDs alone
/// would be wrong after a Timeshift restore, which moves the current root in
/// among its snapshots.  A subvolume in a Snapper slot comes right after it.
pub(crate) fn newest_first(subs: &[Sub]) -> Vec<usize> {
    let slot = |s: &Sub| slot_child(&s.path).map(|(slot, _)| slot.to_string());
    // By tool: (its own order, the place), the newest last.
    let mut tools: BTreeMap<String, Vec<(String, u64, usize)>> = BTreeMap::new();
    for (i, s) in subs.iter().enumerate() {
        if slot(s).is_some_and(|of| subs.iter().any(|x| x.path == of)) {
            continue;
        }
        let id = s.id.unwrap_or(0);
        let (tool, order) = if let Some((dir, n)) = snapper_slot(&s.path) {
            (dir.to_string(), format!("{n:020}"))
        } else if let Some((dir, rest)) = s.path.split_once("timeshift-btrfs/snapshots/") {
            (format!("{dir}timeshift-btrfs"), rest.to_string())
        } else {
            (String::new(), format!("{id:020}"))
        };
        tools.entry(tool).or_default().push((order, id, i));
    }
    for l in tools.values_mut() {
        l.sort();
    }
    let mut out = Vec::with_capacity(subs.len());
    while let Some(l) = tools
        .values_mut()
        .filter(|l| !l.is_empty())
        .max_by_key(|l| l.last().map(|x| x.1))
    {
        let Some((_, _, i)) = l.pop() else { break };
        out.push(i);
        let inner = |j: &usize| slot(&subs[*j]).is_some_and(|of| of == subs[i].path);
        out.extend((0..subs.len()).filter(inner));
    }
    out
}

/// How many copies a btrfs profile keeps, as a fraction (how many times a
/// byte is written, of how many): of one it doesn't know, one, so that the
/// file system holds the most.
fn copies(profile: Option<&str>, devices: u64) -> (u64, u64) {
    let n = devices.max(1);
    match profile.unwrap_or_default().to_ascii_lowercase().as_str() {
        "dup" | "raid1" | "raid10" => (2, 1),
        "raid1c3" => (3, 1),
        "raid1c4" => (4, 1),
        "raid5" if n > 1 => (n, n - 1),
        "raid6" if n > 2 => (n, n - 2),
        _ => (1, 1),
    }
}

/// The sum of L; None where one isn't known, or for more than a u64 holds.
fn sum(l: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    l.into_iter().try_fold(0u64, |a, b| a.checked_add(b?))
}

/// N times A over B.
fn scaled(n: u64, (a, b): (u64, u64)) -> u64 {
    let x = u128::from(n) * u128::from(a) / u128::from(b.max(1));
    u64::try_from(x).unwrap_or(u64::MAX)
}

/// What the live system keeps free on a file system of SIZE bytes: a tenth,
/// at most 50 GiB; and, where the source's was no bigger (WAS: its size, and
/// what was free on it), at most half of that, or a disk of the same size
/// would hold less than the source's did.
fn reserve(size: u64, was: Option<(u64, u64)>) -> u64 {
    let tenth = (size / 10).min(RESERVE_MOST);
    match was {
        Some((old, free)) if size >= old => tenth.min(free / 2),
        _ => tenth,
    }
}

/// A snapshot that comes after the live system, and what it adds: by the
/// blocks nothing newer has, and by whole files.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    path: String,
    least: u64,
    most: u64,
}

/// Those of SNAPSHOTS, newest first, that ROOM hasn't enough for, each with
/// whether it can't fit even by its lower figure.  One tried takes that; one
/// that can't fit takes nothing, as an older, smaller one still may.
fn left_over(snapshots: &[Snapshot], room: u64) -> Vec<(&Snapshot, bool)> {
    let mut left = room;
    let mut out = Vec::new();
    for s in snapshots {
        if s.least > left {
            out.push((s, true));
        } else if s.most > left {
            out.push((s, false));
            left -= s.least;
        } else {
            left -= s.most;
        }
    }
    out
}

/// Whether the mount options OPTS compress what is written.
fn compresses(opts: &str) -> bool {
    opts.split(',').any(|o| {
        let v = o
            .strip_prefix("compress-force")
            .or_else(|| o.strip_prefix("compress"));
        v.is_some_and(|v| v.is_empty() || v.starts_with('=') && !matches!(v, "=no" | "=none"))
    })
}

/// The glob options of the restore's own archiver command among STAGE, the
/// restore stage: `--glob G` each, those of a file it writes too.
fn restore_globs(stage: &[Cmd]) -> Vec<String> {
    let main = stage.iter().find(|c| {
        c.archiver && c.write.is_none() && c.argv.iter().any(|a| a == "--target-metadata")
    });
    let mut out = Vec::new();
    let mut words = main.map_or(&[][..], |c| &c.argv[..]).iter();
    while let Some(w) = words.next() {
        let of = |f: &String| {
            let c = stage.iter().find(|c| c.write.as_ref() == Some(f));
            c.and_then(|c| c.stdin.clone()).unwrap_or_default()
        };
        match (w.as_str(), words.len()) {
            ("--glob", 1..) => out.extend(words.next().cloned()),
            ("--glob-file", 1..) => {
                let text = words.next().map(of).unwrap_or_default();
                out.extend(text.lines().map(str::to_string));
            }
            _ => {}
        }
    }
    out
}

/// What a btrfs's `space` in the dump says of it all.
struct Space<'v> {
    fs: &'v Value,
}

impl Space<'_> {
    fn of(&self, k: &str) -> Option<u64> {
        self.fs.at(&["space", k]).and_then(Value::as_u64)
    }
}

impl Builder<'_> {
    /// Holds the dump's figures to what the plan makes: the notes, and the
    /// file systems that the live system can't fit by them.  FORMAT, RESTORE:
    /// those stages' commands.
    pub(crate) fn space(&mut self, format: &[Cmd], restore: &[Cmd]) -> Vec<Doubt> {
        let mut out = Vec::new();
        if self.fam.is_some() {
            return out;
        }
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            if let Some(mut d) = self.btrfs_space(&fs, format) {
                d.grown = self.grown(&fs, &d);
                out.push(d);
            }
        }
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"])
            .to_vec();
        for p in pools {
            out.extend(self.zfs_space(&p));
        }
        if !out.is_empty() {
            let globs = restore_globs(restore);
            for d in &mut out {
                d.globs.clone_from(&globs);
            }
        }
        out
    }

    /// `made_bytes` of the plan's own layout.
    fn made_bytes(&self, name: &str) -> Option<u64> {
        made_bytes(self.layout, name)
    }

    /// `Doubt::grown` of the btrfs FS, in doubt D: by fit's own outcome.
    fn grown(&self, fs: &Value, d: &Doubt) -> Option<(String, u64)> {
        let raw = |l: &Layout| {
            let devices = fs.arr_at(&["devices"]).iter();
            sum(devices.map(|n| made_bytes(l, n.as_str()?)))
        };
        let here = raw(self.layout)?;
        for (src, target) in &self.names.mapping.target_bytes {
            let old = self.layout.disk(src)?.size_bytes;
            if *target <= old || self.opts.fit_by(src).is_some() {
                continue;
            }
            let t = fit::Target {
                disk: src.clone(),
                path: String::new(),
                size_bytes: *target,
            };
            for by in [By::Fill, By::FillLv] {
                let f = fit::fit_each(&self.layout.v, &[(t.clone(), by)]);
                let l = f.v.and_then(|v| Layout::from_json(v).ok());
                let Some(now) = l.and_then(|l| raw(&l)).filter(|&n| n > here) else {
                    continue;
                };
                let part = f.disks.first().and_then(|d| d.part.as_ref());
                let pct = part.map(|p| {
                    (p.new_sectors
                        .saturating_sub(p.old_sectors)
                        .saturating_mul(100))
                    .div_ceil(p.old_sectors.max(1))
                });
                let by = match pct {
                    Some(p) if by == By::Fill && p <= super::FIT_MAX => By::Largest(p),
                    _ => by,
                };
                return Some((by.flag(src), scaled(d.most, (now, here))));
            }
        }
        None
    }

    /// The mount stage's mounts of the file systems IS says, and the places of
    /// the backup whose files go onto them, or onto another.
    fn placed(&self, is: &dyn Fn(&str) -> bool) -> (Vec<String>, Vec<(String, bool)>) {
        let landing = self.landing(&self.last.mounts, &self.last.globs);
        let mut on = Vec::new();
        let mut places = Vec::new();
        for (at, _) in &self.last.mounts {
            let own = match landing.goes(at) {
                Goes::On(_, Some(dir)) => is(dir.fs()),
                _ => false,
            };
            if own && !on.contains(at) {
                on.push(at.clone());
            }
            places.push((at.clone(), own));
        }
        (on, places)
    }

    /// Whether what the restore writes onto the btrfs FS is compressed: by a
    /// property, by fstab, or by an option of the mount stage's.
    fn btrfs_compresses(&self, fs: &Value) -> bool {
        let devices = fs.arr_at(&["devices"]).iter().filter_map(Value::as_str);
        let here: Vec<String> = devices.filter_map(|d| self.names.dev(d)).collect();
        self.btrfs_forces_zstd(fs)
            || Self::btrfs_has_compression_property(fs)
            || self.btrfs_fstab_compresses(fs)
            || self.last.mounts.iter().any(|(_, c)| {
                mounted(c)
                    .is_some_and(|(dev, opts, _)| compresses(opts) && here.iter().any(|h| h == dev))
            })
    }

    /// `space` of the btrfs FS, which FORMAT makes.
    fn btrfs_space(&mut self, fs: &Value, format: &[Cmd]) -> Option<Doubt> {
        let uuid = fs.get_str("uuid")?.to_string();
        // (None: made another type, or nothing is made on it.)
        let sb = self.btrfs_super(fs)?;
        let devices: Vec<&str> = fs
            .arr_at(&["devices"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if devices.is_empty() || devices.iter().any(|d| self.names.dev(d).is_none()) {
            return None;
        }
        let raw: Option<u64> = sum(devices.iter().map(|d| self.made_bytes(d)));
        let raw = raw?;
        let n = devices.len() as u64;
        // As it is made, which isn't always as it was: of a mirror with a dead
        // disk, say.
        let here: Vec<String> = devices.iter().filter_map(|d| self.names.dev(d)).collect();
        let mkfs = format.iter().map(|c| &c.argv).find(|a| {
            a.first().is_some_and(|p| p == "mkfs.btrfs") && a.iter().any(|x| here.contains(x))
        })?;
        let profile = |flag: &str| {
            let i = mkfs.iter().position(|a| a == flag)?;
            mkfs.get(i + 1).map(String::as_str)
        };
        let data = copies(profile("-d"), n);
        let size = scaled(raw, (data.1, data.0));
        // (mkfs.btrfs makes none so small: its own error to give.)
        if raw < super::seeds::LEAST {
            return None;
        }
        let compressed = self.btrfs_compresses(fs);
        let space = Space { fs };
        let first = self.fs_on(devices[0]);
        let (mounts, places) = self.placed(&|f: &str| f == first);
        let used = sb.get("bytes_used").and_then(Value::as_u64);
        // What the source's could hold.
        let old = sb.get("total_bytes").and_then(Value::as_u64).map(|t| {
            let had = sb.get_u64_lenient("num_devices").unwrap_or(n);
            let first = fs.at(&["allocation_profiles", "data", "0"]);
            let (a, b) = copies(first.and_then(Value::as_str), had);
            scaled(t, (b, a))
        });
        let Some(live) = space.of(if compressed {
            "live_disk_bytes"
        } else {
            "live_bytes"
        }) else {
            // An older dump, or one whose time ran out before the live system
            // was measured: never refused for it.
            // (One no smaller than the source's, which held it, holds it too.)
            let smaller = old.is_none_or(|old| size < old);
            if let Some(used) = used.filter(|&u| smaller && u > size) {
                let known = fs.at(&["space", "why"]).and_then(Value::as_str);
                let why = known.map_or(
                    "the dump is older than bko-holt's figures for that".into(),
                    |w| format!("the dump couldn't measure it: {w}"),
                );
                self.coded_note(tight(
                    "btrfs", &uuid,
                    format!("btrfs {uuid}: WARNING: it may not fit: the source's file system had {} in use, its snapshots among them, and the one made here can hold {}; how much of that the live system needs isn't known ({why})", human(used), human(size)),
                    used, size,
                ));
            }
            return sure_doubt(fs, &uuid, &space, compressed, size, mounts, places);
        };
        let doubt = sure_doubt(fs, &uuid, &space, compressed, size, mounts, places);
        if doubt.is_some() {
            return doubt;
        }
        // The metadata, in what the data's profile makes of its copies.
        let meta = copies(profile("-m"), n);
        let metadata = space.of("metadata_bytes").unwrap_or(0);
        let metadata = scaled(metadata, (meta.0 * data.1, meta.1 * data.0));
        let was = old.zip(used).map(|(t, u)| (t, t.saturating_sub(u)));
        let kept = reserve(size, was);
        let how = if compressed {
            ", compressed as it was on the source"
        } else {
            ""
        };
        let need = live.saturating_add(metadata);
        if need.saturating_add(kept) > size {
            let last = if self.after(fs, compressed) == (vec![], 0) {
                ""
            } else {
                ", and its snapshots least of all"
            };
            let text = format!(
                "btrfs {uuid}: WARNING: the live system may not fit{last}: its files take about {}{how}, and the metadata {}; the file system made here can hold {}, of which {} should stay free.  If it runs full, the restore stops before the system can start.  Restore to a bigger disk to be sure",
                human(live),
                human(metadata),
                human(size),
                human(kept)
            );
            self.coded_note(tight("btrfs", &uuid, text, need, size));
            return None;
        }
        self.snapshots_note(fs, &uuid, compressed, &[live, metadata, kept, size]);
        None
    }

    /// The snapshots of the btrfs FS that the restore makes after the live
    /// system, the newest first, with what each adds; COMPRESSED: on a file
    /// system that compresses.  A copy in full takes all it holds.
    /// And how many of them the dump didn't measure.
    fn after(&self, fs: &Value, compressed: bool) -> (Vec<Snapshot>, usize) {
        let plan = fs.get_str("uuid").and_then(|u| self.btrfs.get(u));
        let list = fs.arr_at(&["subvolumes"]);
        let known: Vec<(Sub, &Value)> = list.iter().filter_map(|v| Some((sub_of(v)?, v))).collect();
        let subs: Vec<Sub> = known.iter().map(|(s, _)| s.clone()).collect();
        let mut out: Vec<Snapshot> = Vec::new();
        let mut unknown = 0;
        for i in newest_first(&subs) {
            let (s, v) = &known[i];
            let figure = |k: &str| {
                let k = if compressed {
                    format!("{k}_disk_bytes")
                } else {
                    format!("{k}_bytes")
                };
                v.at(&["space", &k]).and_then(Value::as_u64)
            };
            let flag = |k: &str| v.at(&["space", k]).and_then(Value::as_bool);
            let both = if self.opts.btrfs_copy {
                let one = figure("full")
                    .filter(|_| flag("seen") == Some(true) && flag("live") == Some(false));
                one.map(|n| (n, n))
            } else if plan.is_some_and(|p| p.is_shared(&s.path)) {
                let both = figure("adds").zip(figure("adds_most"));
                unknown += usize::from(both.is_none());
                both
            } else {
                None
            };
            let Some((least, most)) = both else { continue };
            // A slot's own subvolumes come and go with it.
            let slot = slot_child(&s.path).map(|(slot, _)| slot);
            match out.iter_mut().find(|x| Some(x.path.as_str()) == slot) {
                Some(x) => {
                    x.least = x.least.saturating_add(least);
                    x.most = x.most.saturating_add(most);
                }
                None => out.push(Snapshot {
                    path: s.path.clone(),
                    least,
                    most,
                }),
            }
        }
        (out, unknown)
    }

    /// Whether the snapshots of FS fit beside the live system: LIVE, METADATA,
    /// KEPT free and the SIZE of it all.
    fn snapshots_note(&mut self, fs: &Value, uuid: &str, compressed: bool, figures: &[u64; 4]) {
        let [live, metadata, kept, size] = *figures;
        let (all, unknown) = self.after(fs, compressed);
        let unknown = match unknown {
            0 => String::new(),
            n => format!(
                "; how much {n} of its snapshots hold isn't known, as the dump's time ran out before it had measured them, so they may not fit"
            ),
        };
        if all.is_empty() {
            self.notes.push(format!("btrfs {uuid}: the live system takes about {}; the file system made here can hold {}{unknown}", human(live + metadata), human(size)));
            return;
        }
        let room = size - kept - metadata - live;
        let range = |a: u64, b: u64| {
            let (a, b) = (human(a), human(b));
            if a == b { a } else { format!("{a} to {b}") }
        };
        let (least, most) = all.iter().fold((0u64, 0u64), |(a, b), s| {
            (a.saturating_add(s.least), b.saturating_add(s.most))
        });
        if most <= room {
            self.notes.push(format!("btrfs {uuid}: the live system takes about {}, and its {} snapshots {} more; the file system made here can hold {}{unknown}", human(live + metadata), all.len(), range(least, most), human(size)));
            return;
        }
        let over = left_over(&all, room);
        let names: Vec<String> = over
            .iter()
            .map(|(s, never)| {
                let how = if *never { "won't fit" } else { "may not fit" };
                format!("{} ({how}: {})", s.path, range(s.least, s.most))
            })
            .collect();
        let shown = names
            .iter()
            .take(NAMED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = match names.len().saturating_sub(NAMED) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let what = if all.len() == 1 {
            "the snapshot doesn't fit for certain".to_string()
        } else {
            format!("not all {} snapshots fit for certain", all.len())
        };
        let text = format!(
            "btrfs {uuid}: WARNING: {what}: the file system made here can hold {}; the live system takes about {}, and {} should stay free.  That leaves {}, and the snapshots need {}.  By the estimate these don't fit, the newest first: {shown}{more}{unknown}.  The restore goes on and makes them all the same: if they fill the disk, it stops before the system can start.  Restore to a bigger disk to have them all",
            human(size),
            human(live + metadata),
            human(kept),
            human(room),
            range(least, most)
        );
        let paths: Vec<Value> = over
            .iter()
            .map(|(s, _)| Value::from(s.path.as_str()))
            .collect();
        let n = Note::new(NoteCode::SnapshotsMayNotFit, text)
            .with("fstype", "btrfs")
            .with("id", uuid)
            .with("snapshots", Value::Arr(paths))
            .with(
                "needed_bytes",
                live.saturating_add(metadata).saturating_add(most),
            )
            .with("most_bytes", size);
        self.coded_note(n);
    }

    /// The most that the ZFS pool P can hold as the plan makes it: all of its
    /// devices, but one of each mirror's.  (Its own part of the space, and
    /// RAID-Z's parity, aren't taken off.)
    fn pool_most(&self, p: &Value) -> Option<u64> {
        let root = p.at(&["vdevs", "vdevs"])?.as_object()?.first()?;
        let mut all = 0u64;
        for (name, v) in root.1.get("vdevs")?.as_object()? {
            let bytes: Option<Vec<u64>> = leaves(name, v)
                .into_iter()
                .map(|at| self.made_bytes(&self.names.src_of_path(at)?))
                .collect();
            let bytes = bytes?;
            let one = match v.get_str("vdev_type") {
                Some("mirror" | "replacing" | "spare") => bytes.iter().copied().max()?,
                _ => sum(bytes.iter().map(|&b| Some(b)))?,
            };
            all = all.saturating_add(one);
        }
        Some(all)
    }

    /// `space` of the ZFS pool POOL: the datasets that are mounted, of whose
    /// snapshots the backup has none.
    fn zfs_space(&mut self, pool: &Value) -> Option<Doubt> {
        let name = pool.get_str("name")?.to_string();
        let here = self.zname(&name);
        let of_pool = |ds: &str| ds.split('/').next() == Some(here.as_str());
        let sets: HashSet<String> = self
            .last
            .mounts
            .iter()
            .filter(|(_, c)| c.argv.first().is_some_and(|p| p == "zfs"))
            .filter_map(|(_, c)| mounted(c).map(|(ds, _, _)| ds.to_string()))
            .filter(|ds| of_pool(ds))
            .collect();
        let all = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let live: Vec<&Value> = all
            .iter()
            .filter(|d| {
                d.get_str("name")
                    .is_some_and(|n| sets.contains(&self.zname(n)))
            })
            .collect();
        if live.is_empty() || live.len() < sets.len() {
            return None;
        }
        let most = self.pool_most(pool)?;
        let logical = sum(live.iter().map(|d| {
            d.at(&["space", "logical_referenced_bytes"])
                .and_then(Value::as_u64)
        }));
        let referenced = sum(live
            .iter()
            .map(|d| d.get("referenced").and_then(Value::as_u64)));
        let (logical, referenced) = (logical?, referenced?);
        let off = |d: &Value| {
            let dedup =
                std::iter::successors(d.get_str("name"), |n| n.rsplit_once('/').map(|(up, _)| up))
                    .find_map(|n| {
                        let d = all.iter().find(|d| d.get_str("name") == Some(n))?;
                        d.at(&["properties", "dedup", "value"])
                            .and_then(Value::as_str)
                    });
            d.get_str("compression") == Some("off") && dedup.is_none_or(|v| v == "off")
        };
        if live.iter().all(|d| off(d)) && logical / 10 * 9 > most {
            let fss: Vec<String> = live
                .iter()
                .filter_map(|d| d.get_str("name"))
                .map(|n| format!("zfs {n}"))
                .collect();
            let (mounts, places) = self.placed(&|f: &str| fss.iter().any(|x| x == f));
            return Some(Doubt {
                what: format!("ZFS pool {name}"),
                fstype: "zfs",
                id: name,
                mounts,
                need: logical / 10 * 9,
                most,
                places,
                globs: vec![],
                grown: None,
            });
        }
        // What the pool's file systems could use between them on the source,
        // and so of the devices here.
        let root = all.iter().find(|d| d.get_str("name") == Some(&name))?;
        let share = |k: &str| root.get(k).and_then(Value::as_u64);
        let (used, free) = (share("used")?, share("available")?);
        let was = used.saturating_add(free);
        let size = scaled(was, (most, pool.get("size").and_then(Value::as_u64)?));
        let kept = reserve(size, Some((was, free)));
        if referenced.saturating_add(kept) > size {
            let text = format!(
                "ZFS pool {name}: WARNING: the live system may not fit: its datasets take at least {} without what they share (a clone comes back as a dataset of its own); the pool made here can hold about {}, of which {} should stay free.  If it runs full, the restore stops before the system can start.  Restore to a bigger disk to be sure",
                human(referenced),
                human(size),
                human(kept)
            );
            self.coded_note(tight("zfs", &name, text, referenced, size));
        }
        None
    }
}

/// The bytes of the source device NAME as a restore of L makes it.  None for
/// a whole disk, which is the target's, of any size.
fn made_bytes(l: &Layout, name: &str) -> Option<u64> {
    if l.disk(name).is_some() {
        return None;
    }
    let part = l.disks.iter().find_map(|d| {
        let p = d.parts.iter().find(|p| p.name == name)?;
        p.sectors.checked_mul(d.sector_size.max(512))
    });
    part.or_else(|| l.device(name)?.get("size_bytes")?.as_u64())
}

/// Whether anything may compress what a restore of the dump V writes onto its
/// btrfs FS, whose superblock is SB.
pub(super) fn may_compress(v: &Value, fs: &Value, sb: &Value) -> bool {
    let on = |m: &Value| {
        let d = m.get_str("device").or_else(|| m.get_str("resolves_to"));
        d.is_some_and(|d| {
            fs.arr_at(&["devices"])
                .iter()
                .any(|x| x.as_str() == Some(d))
        })
    };
    let lines = ["mounts", "fstab"]
        .into_iter()
        .flat_map(|k| v.arr_at(&["storage", k]));
    fs.at(&["space", "live_compressed"])
        .and_then(Value::as_bool)
        != Some(false)
        || sb
            .arr_at(&["features"])
            .iter()
            .any(|f| f.as_str().is_some_and(|f| f.starts_with("compress_")))
        || Builder::btrfs_has_compression_property(fs)
        || lines
            .filter(|m| on(m))
            .any(|m| m.get_str("options").is_some_and(compresses))
}

/// NEED and MOST for a refusal: one decimal, as `human` rounds from 100 up,
/// or as many as it takes to tell them apart.
pub(crate) fn figures(need: u64, most: u64) -> (String, String) {
    const U: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let said = |n: u64, digits: usize| {
        let up = (1..U.len()).filter(|i| n >> (10 * (i + 1)) > 0).count();
        #[allow(clippy::cast_precision_loss, reason = "for people")]
        let x = n as f64 / (1u64 << (10 * (up + 1))) as f64;
        format!("{x:.digits$} {}", U[up])
    };
    (1..6)
        .map(|digits| (said(need, digits), said(most, digits)))
        .find(|(a, b)| a != b || need == most)
        .unwrap_or_else(|| (format!("{need} B"), format!("{most} B")))
}

/// "Nothing was written. ", where that is so of a run by OPTS: a stage after
/// the partition stage runs on a disk that is erased already.
pub(super) fn nothing_written(opts: &Options) -> &'static str {
    let first = |s: &Stage| matches!(s, Stage::Plan | Stage::Partition);
    if opts.stages().iter().any(first) {
        "Nothing was written. "
    } else {
        ""
    }
}

/// How a refusal says what to do, and what turns it off.
pub(super) const BIGGER_DISK: &str = "Restore to a bigger disk.";
pub(super) const IF_WRONG: &str = " If you're sure this is wrong, use `--no-space-check`.";

/// The refusal in doubt, for a live system that takes more than SIZE at
/// the least.
#[allow(
    clippy::too_many_arguments,
    reason = "what `btrfs_space` has worked out"
)]
fn sure_doubt(
    fs: &Value,
    uuid: &str,
    space: &Space<'_>,
    compressed: bool,
    size: u64,
    mounts: Vec<String>,
    places: Vec<(String, bool)>,
) -> Option<Doubt> {
    let marked = fs
        .at(&["space", "live_compressed"])
        .and_then(Value::as_bool);
    let need = space.of("live_sure_bytes").filter(|&n| n > size)?;
    if compressed || marked == Some(true) {
        return None;
    }
    Some(Doubt {
        what: format!("btrfs {uuid}"),
        fstype: "btrfs",
        id: uuid.to_string(),
        mounts,
        need,
        most: size,
        places,
        globs: vec![],
        grown: None,
    })
}

/// How many snapshots a note names.
const NAMED: usize = 20;

/// The note of a live system that may not fit.
fn tight(fstype: &str, id: &str, text: String, need: u64, most: u64) -> Note {
    Note::new(NoteCode::LiveMayNotFit, text)
        .with("fstype", fstype)
        .with("id", id)
        .with("needed_bytes", need)
        .with("most_bytes", most)
}

/// The paths of the devices of the vdev V, called NAME.
fn leaves<'v>(name: &'v str, v: &'v Value) -> Vec<&'v str> {
    match v.get("vdevs").and_then(Value::as_object) {
        Some(kids) if !kids.is_empty() => kids.iter().flat_map(|(n, k)| leaves(n, k)).collect(),
        _ => vec![v.get_str("path").unwrap_or(name)],
    }
}

/// Asks the backup about BUILT's doubts (the module doc), with the archiver
/// EXE: a problem for each that it bears out, else a note.  ASK: whether the
/// archiver may be asked at all (`rawlist::may_list`).
pub(crate) fn confirm(
    sys: &Sys,
    opts: &Options,
    exe: Option<&str>,
    built: &Built,
    ask: bool,
    problems: &mut Vec<Problem>,
    notes: &mut Notes,
) {
    // (A stage after them runs on disks that are erased already.)
    let erases = |s: &Stage| {
        matches!(
            s,
            Stage::Plan | Stage::Partition | Stage::Assemble | Stage::Format
        )
    };
    if built.space.is_empty() || !opts.stages().iter().any(erases) {
        return;
    }
    let sums = if opts.no_space_check {
        Err("--no-space-check was given".to_string())
    } else {
        // Asked once: a run plans more than once, and --json twice at a time.
        let known = sys
            .space_sums
            .borrow()
            .iter()
            .find(|(d, _)| *d == built.space)
            .cloned();
        known.map_or_else(
            || {
                let sums = listed(sys, opts, exe, ask, &built.space);
                // (A failure too: it may have taken all its time.)
                sys.space_sums
                    .borrow_mut()
                    .push((built.space.clone(), sums.clone()));
                sums
            },
            |(_, sums)| sums,
        )
    };
    for (i, d) in built.space.iter().enumerate() {
        let on = if d.mounts.is_empty() {
            String::new()
        } else {
            format!(" ({})", some_of(&d.mounts))
        };
        let details = format!("Details: {}{on}; no compression on the new disk", d.what);
        match &sums {
            Ok(sums) if sums[i] > d.most => {
                let need = sums[i].min(d.need);
                let (needs, most) = figures(need, d.most);
                let (place, way) = match &d.grown {
                    Some((flag, then)) if *then >= need => (
                        "its partition on this disk",
                        format!(
                            "The disk is bigger than the old one, but the partition keeps its old size: let it grow with `{flag}` (in bko-rescue: \"Grow the system partition\")."
                        ),
                    ),
                    _ => ("this disk", BIGGER_DISK.to_string()),
                };
                let text = format!(
                    "{}The live system needs at least {needs}, but {place} can hold only {most}. {way}{IF_WRONG} {details}.",
                    nothing_written(opts)
                );
                problems.push(
                    Problem::new(ProblemCode::LiveWontFit, text)
                        .with("fstype", d.fstype)
                        .with("id", d.id.as_str())
                        .with("mounts", d.mounts.clone())
                        .with("needed_bytes", need)
                        .with("most_bytes", d.most),
                );
            }
            sums => {
                let (need, most) = figures(d.need, d.most);
                let text = match sums {
                    Ok(sums) => format!(
                        "the live system may not fit: on the source it took at least {need}, and this disk can hold only {most}; the backup has less than that ({} at least), so the restore goes on",
                        human(sums[i])
                    ),
                    Err(why) => format!(
                        "the live system won't fit by the dump's figures: it needs at least {need}, and this disk can hold only {most}.  The restore goes on all the same, as how much the backup holds isn't known: {why}.  If the disk runs full, the restore stops before the system can start"
                    ),
                };
                notes.push(tight(
                    d.fstype,
                    &d.id,
                    format!("{}: WARNING: {text}.  {details}", d.what),
                    d.need,
                    d.most,
                ));
            }
        }
    }
}

/// How much of the backup goes onto each of DOUBTS at the least, by the
/// archiver's listing of all of it; or why that isn't known.
fn listed(
    sys: &Sys,
    opts: &Options,
    exe: Option<&str>,
    ask: bool,
    doubts: &[Doubt],
) -> Result<Vec<u64>, String> {
    let repo = opts.repo.as_deref().ok_or("no --repo was given")?;
    if super::rawvol::is_restic(&opts.archiver) {
        return Err("restic doesn't say which files have holes".into());
    }
    let exe = exe.ok_or("the archiver isn't here")?;
    let asks = super::rawlist::asks_password(opts);
    if !ask || asks && !opts.commit {
        return Err("the archiver would ask for the password (give --password-file)".into());
    }
    if let Some(why) = super::rawlist::hidden(opts, repo) {
        return Err(why.into());
    }
    let mut args = super::rawlist::repo_args(opts, repo);
    args.extend(["--no-progress", "ls", "--json", "--long", "--recursive"].map(String::from));
    for g in &doubts[0].globs {
        args.extend(["--glob".into(), g.clone()]);
    }
    args.push(opts.snapshot.clone());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let env = super::rawlist::repo_env(opts, repo);
    // Recommended: give this check a progress bar.  It reads all of the
    // backup's trees, which on a slow link takes all the time it has
    // (`Sys::read_archiver`), and nothing shows meanwhile but this line.
    eprintln!(
        "bko-holt load: by the dump's figures the live system won't fit this disk; adding up what the backup holds, to be sure (for 2 minutes at most)"
    );
    let mut sum = Sum::new(doubts);
    let ran = sys.read_archiver(exe, &args, &env, asks, &mut |b| sum.feed(b));
    ran.map_err(|e| format!("listing it failed: {}", super::plan::text_repo_redacted(&e)))?;
    sum.end()
}

/// The archiver's listing (`ls --json --long`: one array of objects) as it
/// comes, added up for each doubt.  A file counts with its size, which the
/// restore writes out in full: but for one with holes, or so small that it
/// may go into the metadata, and one of several names once.
#[allow(clippy::struct_excessive_bools, reason = "a scanner's state")]
struct Sum {
    /// By place: which of the sums it is of.
    places: HashMap<String, Vec<usize>>,
    sums: Vec<u64>,
    /// The file system compresses something of it (`sums` don't hold then).
    compressed: bool,
    linked: HashSet<(u64, u64)>,
    object: Vec<u8>,
    depth: u32,
    in_text: bool,
    escaped: bool,
    /// The array's end came.
    ended: bool,
    bad: bool,
}

/// `linux.inode_flags`' bit for compression (chattr +c), which the restore
/// sets, as it does the attribute `btrfs.compression`.
const COMPRESS: u64 = 4;
/// The most an object of the listing may take: one file's names and
/// attributes.
const OBJECT_MOST: usize = 16 << 20;

impl Sum {
    fn new(doubts: &[Doubt]) -> Self {
        let mut places: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, d) in doubts.iter().enumerate() {
            for (at, own) in &d.places {
                let e = places
                    .entry(at.trim_end_matches('/').to_string())
                    .or_default();
                if *own {
                    e.push(i);
                }
            }
        }
        Sum {
            places,
            sums: vec![0; doubts.len()],
            compressed: false,
            linked: HashSet::new(),
            object: Vec::new(),
            depth: 0,
            in_text: false,
            escaped: false,
            ended: false,
            bad: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.bad {
                return;
            }
            if self.depth > 0 {
                self.object.push(b);
                self.bad = self.object.len() > OBJECT_MOST;
            }
            if self.in_text {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => self.in_text = false,
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => self.in_text = true,
                b'{' => {
                    if self.depth == 0 {
                        self.object.push(b);
                    }
                    self.depth += 1;
                }
                b'}' if self.depth > 0 => {
                    self.depth -= 1;
                    if self.depth == 0 {
                        self.node();
                        self.object.clear();
                    }
                }
                b'}' => self.bad = true,
                b']' if self.depth == 0 => self.ended = true,
                _ => {}
            }
        }
    }

    /// The object read whole.
    fn node(&mut self) {
        let Some(v) = std::str::from_utf8(&self.object)
            .ok()
            .and_then(|t| crate::json::parse(t).ok())
        else {
            self.bad = true;
            return;
        };
        let number = |k: &str| v.get(k).and_then(Value::as_u64);
        let flags = v
            .at(&["generic_attributes", "linux.inode_flags"])
            .and_then(Value::as_u64);
        let named = |x: &Value| x.get_str("name") == Some("btrfs.compression");
        self.compressed |= flags.is_some_and(|f| f & COMPRESS != 0)
            || v.arr_at(&["extended_attributes"]).iter().any(named);
        let holes = v
            .at(&["generic_attributes", "unix.sparse"])
            .is_some_and(|s| *s != Value::Bool(false));
        let size = number("size").unwrap_or(0);
        if v.get_str("type") != Some("file") || holes || size <= COUNTED_FROM {
            return;
        }
        if number("links").unwrap_or(1) > 1 {
            let (Some(inode), Some(dev)) = (number("inode"), number("device_id")) else {
                return;
            };
            if !self.linked.insert((dev, inode)) {
                return;
            }
        }
        let path = v.get_str("path").unwrap_or_default();
        let path = format!("/{}", path.trim_start_matches('/'));
        let mut at = path.as_str();
        while let Some((up, _)) = at.rsplit_once('/') {
            if let Some(of) = self.places.get(up) {
                for &i in of {
                    self.sums[i] = self.sums[i].saturating_add(size);
                }
                return;
            }
            at = up;
        }
    }

    fn end(self) -> Result<Vec<u64>, String> {
        if self.bad || !self.ended || self.depth > 0 {
            return Err("its listing isn't one bko-holt can read".into());
        }
        if self.compressed {
            return Err("some of its files are marked for compression, so nobody can say how much they take".into());
        }
        Ok(self.sums)
    }
}
