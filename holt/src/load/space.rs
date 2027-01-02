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
use super::late::{TOP, label};
use super::layout::Layout;
use super::shared::Sub;
use super::snapshots::rest::AHEAD;
use super::{Options, Stage};
use crate::json::Value;
use crate::report::{human, some_of};
use crate::sys::Sys;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Kept free for the live system: a tenth, but at most this.
const RESERVE_MOST: u64 = 50 << 30;
/// With less to keep free the watch over an archiver comes too late: up to 110 MiB more
/// were written between two looks, and what isn't on the disk yet may take half
/// (docs/design/live-first.md, 3.9).
const WATCHED_LEAST: u64 = 256 << 20;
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

/// What stays free on a file system of SIZE bytes for the live system: a
/// tenth, at most 50 GiB; where the source's was no bigger (WAS: its size, and
/// what was free on it), at most half of that, or a disk of the same size would
/// hold less than the source's did; on a smaller one at least 1 GiB, as the boot
/// stage writes its initramfs and the boot loader's files there.
fn reserve(size: u64, was: Option<(u64, u64)>) -> u64 {
    let tenth = (size / 10).min(RESERVE_MOST);
    match was {
        Some((old, free)) if size >= old => tenth.min(free / 2),
        Some(_) => tenth.max(1 << 30),
        None => tenth,
    }
}

/// How much a btrfs holds as the plan makes it.
struct Holds {
    /// For data.
    size: u64,
    /// How many copies of data and of metadata it keeps (`copies`).
    data: (u64, u64),
    meta: (u64, u64),
    /// The source's: its size, and how much was in use, one copy of the metadata with it.
    old: Option<u64>,
    used: Option<u64>,
    /// What stays free on it here (`reserve`).
    kept: u64,
    /// What stays free while the snapshots are made that the system starts without: that,
    /// but at least `WATCHED_LEAST`, or a tenth.
    watched: u64,
}

/// A snapshot that load makes after the main restore, and what it adds: in blocks
/// that nothing before it has, in whole files, and in those if nothing compresses.  Or the
/// subvolumes that no mount showed, as one: they are restored in one run.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    paths: Vec<String>,
    least: u64,
    most: u64,
    loose: u64,
    /// The same two in load's own order, whatever there was no room for before it.  (The
    /// dump counted what several share only for the oldest of them.)
    up_to: (u64, u64),
    is_live: bool,
}

/// The path of such a snapshot, and those of what is nested in it.
type Made<'a> = (&'a String, Vec<&'a String>);

/// What a btrfs gets besides what the dump counts as live.
#[derive(Debug, Default)]
struct After {
    /// The snapshots that the main restore writes in full; and if nothing
    /// compresses.
    full: (u64, u64),
    /// The others, in the order in which load makes them.
    made: Vec<Snapshot>,
    /// How many weren't measured.
    unknown: usize,
    /// The paths of all that the system starts without, in that order.
    late: Vec<String>,
    /// So many of those are no snapshots, but what no mount showed: the first ones.
    rest: usize,
}

impl After {
    /// What to call all that the system starts without.
    fn noun(&self) -> &'static str {
        if self.rest > 0 {
            "subvolumes"
        } else {
            "snapshots"
        }
    }
}

/// A to B, for a person.
fn range(a: u64, b: u64) -> String {
    let (a, b) = (human(a), human(b));
    if a == b { a } else { format!("{a} to {b}") }
}

/// Which of ALL, in the order in which load makes them, may be missing at the end where
/// there is ROOM for them.  One that finds no room is left out, and the next is tried.
/// (The live system's come first.)
fn missing(all: &[Snapshot], room: u64) -> Vec<&Snapshot> {
    // What those before it take, at most.
    let mut taken = 0u64;
    let may_miss = |s: &&Snapshot| {
        let with = taken.saturating_add(s.up_to.0);
        let fits = s.is_live || with <= room;
        taken = if fits { with } else { room };
        !fits
    };
    all.iter().filter(may_miss).collect()
}

/// The first `NAMED` of NAMES, for a person.
fn named(names: &[String]) -> String {
    let shown = names[..names.len().min(NAMED)].join(", ");
    match names.len().saturating_sub(NAMED) {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

/// The warning for the btrfs UUID that not all its snapshots may fit: WHAT, why, and
/// WHICH will be missing.  `HAS_REST`: `After::rest` isn't 0.
fn short_text(uuid: &str, what: &str, why: &str, which: &str, has_rest: bool) -> String {
    let rest = if has_rest {
        "what no mount showed when the backup was made (if there is no room for all of that, what is there of it stays), then "
    } else {
        ""
    };
    format!(
        "btrfs {uuid}: WARNING: {what}: {why}.  Load restores the live system first, then {rest}the snapshots, the newest first; one that finds no room is left out, and the next older one is tried.  {which}.  The restore goes on without those, names them at its end and ends with exit status 7; they stay in the backup.  Restore to a bigger disk to have them all"
    )
}

/// That warning's note: PATHS may be missing, and with all of them MOST bytes of SIZE
/// are needed.
fn short_note(uuid: &str, text: String, paths: Vec<Value>, most: u64, size: u64) -> Note {
    Note::new(NoteCode::SnapshotsMayNotFit, text)
        .with("fstype", "btrfs")
        .with("id", uuid)
        .with("snapshots", Value::Arr(paths))
        .with("needed_bytes", most)
        .with("most_bytes", size)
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
        // (`FreeBSD`'s dump has ZFS's figures; not a UFS's.)
        if !matches!(self.fam, None | Some(crate::other::Family::FreeBsd)) {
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

    /// How much the btrfs FS holds, which FORMAT makes.  (None: made another type, or
    /// nothing is made on it.)
    fn btrfs_holds(&self, fs: &Value, format: &[Cmd]) -> Option<Holds> {
        let sb = self.btrfs_super(fs)?;
        let devices: Vec<&str> = fs
            .arr_at(&["devices"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if devices.is_empty() || devices.iter().any(|d| self.names.dev(d).is_none()) {
            return None;
        }
        let targets = &self.names.mapping.target_bytes;
        let whole = |d: &str| targets.iter().find(|(src, _)| src == d).map(|t| t.1);
        let all = devices.iter().map(|d| {
            // (LUKS or an md array on whole disks is as big as those make it.)
            if self.layout.slaves(d).is_empty() {
                self.made_bytes(d).or_else(|| whole(d))
            } else {
                self.bytes_here(d, 0)
            }
        });
        let raw: u64 = sum(all)?;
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
        // (mkfs.btrfs makes none so small: its own error to give.)
        if raw < super::seeds::LEAST {
            return None;
        }
        let data = copies(profile("-d"), n);
        // What the source's could hold.  (fit.rs gives the whole's size anew, but
        // not its device's.)
        let had = sb.get_u64_lenient("num_devices").unwrap_or(n);
        let own = sb.at(&["device", "total_bytes"]).filter(|_| had == 1);
        let total = own.or_else(|| sb.get("total_bytes"));
        let old = total.and_then(Value::as_u64).map(|t| {
            let first = fs.at(&["allocation_profiles", "data", "0"]);
            let (a, b) = copies(first.and_then(Value::as_str), had);
            scaled(t, (b, a))
        });
        let (size, used) = (
            scaled(raw, (data.1, data.0)),
            sb.get("bytes_used").and_then(Value::as_u64),
        );
        // (What it said itself has all copies of the metadata, and is less.)
        let mut mounts = self.layout.arr(&["storage", "mounts"]).iter();
        let its = mounts.find(|m| m.get_str("device").is_some_and(|d| devices.contains(&d)));
        let said = its.and_then(|m| m.get_u64("available_bytes"));
        let free = |(t, u): (u64, u64)| t.saturating_sub(u).min(said.unwrap_or(u64::MAX));
        let kept = reserve(size, old.zip(used).map(|was| (was.0, free(was))));
        Some(Holds {
            size,
            data,
            meta: copies(profile("-m"), n),
            old,
            used,
            kept,
            watched: kept.max(WATCHED_LEAST.min(size / 10)),
        })
    }

    /// What stays free on the btrfs FS, which FORMAT makes, whatever becomes of the
    /// snapshots that the system starts without.
    pub(crate) fn keeps_free(&self, fs: &Value, format: &[Cmd]) -> Option<u64> {
        // DECISION(free-space-kept): where not all btrfs snapshots fit, some space stays free for
        // the system, and a snapshot that would use it is left out. Alternative: fill the disk.
        // User, 2026-12-25.
        self.btrfs_holds(fs, format).map(|h| h.watched)
    }

    /// `space` of the btrfs FS, which FORMAT makes.
    fn btrfs_space(&mut self, fs: &Value, format: &[Cmd]) -> Option<Doubt> {
        let uuid = fs.get_str("uuid")?.to_string();
        let Holds {
            size,
            data,
            meta,
            old,
            used,
            kept,
            watched,
        } = self.btrfs_holds(fs, format)?;
        let compressed = self.btrfs_compresses(fs);
        let is_short = self.short.contains(&uuid);
        // (Where the snapshots weren't all measured.)
        let is_big = used.is_some_and(|u| u.saturating_add(watched) > size);
        let space = Space { fs };
        let first = self.fs_on(fs.arr_at(&["devices"]).first()?.as_str()?);
        let (mounts, places) = self.placed(&|f: &str| f == first);
        let Some(live) = space.of(if compressed {
            "live_disk_bytes"
        } else {
            "live_bytes"
        }) else {
            // An older dump, or one whose time ran out before the live system
            // was measured: never refused for it.
            // (One no smaller than the source's, which held it, holds it too.)
            let smaller = old.is_none_or(|old| size < old);
            let known = fs.at(&["space", "why"]).and_then(Value::as_str);
            let why = known.map_or(
                "the dump is older than bko-holt's figures for that".into(),
                |w| format!("the dump couldn't measure it: {w}"),
            );
            if let Some(used) = used.filter(|&u| smaller && u > size) {
                self.coded_note(tight(
                    "btrfs", &uuid,
                    format!("btrfs {uuid}: WARNING: it may not fit: the source's file system had {} in use, its snapshots among them, and the one made here can hold {}; how much of that the live system needs isn't known ({why})", human(used), human(size)),
                    used, size,
                ));
            }
            if let Some(used) = used.filter(|_| is_short) {
                let plan = self.btrfs.get(&uuid);
                let has_rest = plan.is_some_and(|p| p.rest_at.is_some());
                let text = short_text(
                    &uuid,
                    if has_rest {
                        "not all subvolumes may fit"
                    } else {
                        "not all snapshots may fit"
                    },
                    &format!(
                        "the source's file system had {} in use, and the one made here can hold {}, of which {} stay free",
                        human(used),
                        human(size),
                        human(watched)
                    ),
                    &format!("Which will be missing isn't known ({why})"),
                    has_rest,
                );
                self.coded_note(short_note(&uuid, text, vec![], used, size));
            }
            if is_big {
                self.short.insert(uuid.clone());
            }
            return sure_doubt(fs, &uuid, &space, compressed, size, mounts, places);
        };
        let doubt = sure_doubt(fs, &uuid, &space, compressed, size, mounts, places);
        if doubt.is_some() {
            self.short.insert(uuid);
            return doubt;
        }
        let after = self.after(fs, compressed);
        let own = after.made.iter().filter(|s| s.is_live);
        let more = own.fold(after.full, |(a, b), s| {
            (a.saturating_add(s.most), b.saturating_add(s.loose))
        });
        // (The files that didn't compress there are in LIVE in full.)
        let loose = space.of("live_bytes").unwrap_or(live).max(live);
        // The metadata, in what the data's profile makes of its copies.
        let metadata = space.of("metadata_bytes").unwrap_or(0);
        let metadata = scaled(metadata, (meta.0 * data.1, meta.1 * data.0));
        let how = if compressed {
            ", compressed as it was on the source or not at all"
        } else {
            ""
        };
        let need = live.saturating_add(metadata).saturating_add(more.0);
        let need_all = loose.saturating_add(metadata).saturating_add(more.1);
        let is_tight = need.saturating_add(kept) > size;
        if is_tight {
            let with = if more.1 == 0 {
                String::new()
            } else {
                format!(
                    ", the snapshots that are restored with it {} more",
                    range(more.0, more.1)
                )
            };
            let text = format!(
                "btrfs {uuid}: WARNING: the live system may not fit: its files take about {}{how}{with}, and the metadata {}; the file system made here can hold {}, of which {} should stay free.  If there is no room for the live system, the restore stops before the system can start.  Restore to a bigger disk to be sure",
                range(live, loose),
                human(metadata),
                human(size),
                human(kept)
            );
            self.coded_note(tight("btrfs", &uuid, text, need, size));
        }
        if !is_tight || !after.late.is_empty() {
            let used = used.filter(|_| is_big && after.unknown > 0);
            self.snapshots_note(&uuid, &after, &[need, need_all, watched, size], used);
        }
        None
    }

    /// What the restore writes onto the btrfs FS besides what the dump counts as
    /// live; COMPRESSED: on a file system that compresses.
    fn after(&self, fs: &Value, compressed: bool) -> After {
        let plan = fs.get_str("uuid").and_then(|u| self.btrfs.get(u));
        let plan = plan.cloned().unwrap_or_default();
        let live = self.live_shared(fs, &plan);
        let is_short = { fs.get_str("uuid") }.is_some_and(|u| self.short.contains(u));
        let list = fs.arr_at(&["subvolumes"]);
        let known: BTreeMap<String, &Value> = list
            .iter()
            .filter_map(|v| Some((sub_of(v)?.path, v)))
            .collect();
        let of = |v: &Value, k: &str| v.at(&["space", k]).and_then(Value::as_u64);
        let loose = |v: &Value, k: &str| of(v, &format!("{k}_bytes"));
        let figure = |v: &Value, k: &str| {
            if compressed {
                of(v, &format!("{k}_disk_bytes"))
            } else {
                loose(v, k)
            }
        };
        let mut out = After::default();
        // The live system's come first (`Snapshots::all`), and of both those filled in
        // place; and a slot's own subvolumes with it.
        let filled = plan.filled.iter().map(|f| (&f.path, vec![]));
        let shared = plan.shared.iter().map(|s| {
            let kids = s.children.iter().map(|c| &c.path).collect();
            (&s.path, kids)
        });
        let mut all: Vec<Made<'_>> = filled.chain(shared).collect();
        all.sort_by_key(|(path, _)| !live.contains(*path));
        // Between the two comes what no mount showed, each subvolume in full.  (Of the top
        // level's own files the dump knows nothing.)
        let (mut rest, mut rest_bytes) = (Vec::new(), (0u64, 0u64));
        if plan.rest_at.is_some() {
            rest.push(TOP.to_string());
            out.late.push(TOP.to_string());
        }
        for path in &plan.rest {
            out.late.push(path.clone());
            let its = known.get(path).copied();
            let is_empty = its.and_then(|v| v.bool_at(&["space", "has_files"])) == Some(false);
            let full = its.and_then(|v| Some((figure(v, "full")?, loose(v, "full"))));
            let Some((most, if_loose)) = full.or(is_empty.then_some((0, None))) else {
                out.unknown += 1;
                continue;
            };
            rest.push(path.clone());
            rest_bytes.0 = rest_bytes.0.saturating_add(most);
            rest_bytes.1 = rest_bytes
                .1
                .saturating_add(if_loose.unwrap_or(most).max(most));
        }
        out.rest = out.late.len();
        // (`rest` stops that much before the free space is down to what stays.)
        let up_to = [rest_bytes.0, rest_bytes.1].map(|n| n.saturating_add(AHEAD));
        let rest = (out.rest > 0).then(|| Snapshot {
            paths: rest,
            least: rest_bytes.0,
            most: rest_bytes.0,
            loose: rest_bytes.1,
            up_to: up_to.into(),
            is_live: false,
        });
        let all_of = |of: &dyn Fn(&Value, &str) -> Option<u64>, k, (path, kids): &Made<'_>| {
            let its = std::iter::once(path).chain(kids);
            sum(its.map(|p| of(known.get(*p)?, k)))
        };
        // What the dump took each to be made from; an older one doesn't say, and went by
        // the source's order.
        let made_from = |path: &String| -> Option<&String> {
            if let Some(id) = known.get(path).and_then(|v| of(v, "made_from")) {
                let mut its = known.iter().filter(|(_, v)| v.get_u64("id") == Some(id));
                return its.next().map(|(p, _)| p);
            }
            let filled = plan.filled.iter().find(|f| f.path == *path);
            let shared = plan.get(path).map(|s| &s.source_base);
            shared.or(filled.map(|f| &f.live.1))
        };
        for its in &all {
            // Made from another one here, it may also get what that of the dump's had to
            // get, and so on; but no more than all its files.
            let (path, _) = its;
            let is_live = live.contains(*path);
            if !is_live {
                out.late.push((*path).clone());
            }
            let base = plan.get(path).map(|s| &s.base);
            // (With the newest first, one before it that isn't live may have found no room:
            // then it is made from what that would have been.)
            let may_lack = |b: &String| is_short && !is_live && !live.contains(b);
            let others = std::iter::successors(made_from(path), |b| made_from(b))
                .take_while(|b| Some(*b) != base || may_lack(b))
                .map_while(|b| all.iter().find(|(p, _)| *p == b));
            // (A damaged dump may have a ring of them.)
            let others: Vec<&Made<'_>> = others.take(all.len()).collect();
            let most_of = |of: &dyn Fn(&Value, &str) -> Option<u64>, others: &[&Made<'_>]| {
                let own = all_of(of, "adds_most", its)?;
                let more = sum(others.iter().map(|x| all_of(of, "adds_most", x)));
                let all = more.map_or(u64::MAX, |more| own.saturating_add(more));
                Some(all.min(all_of(of, "full", its).unwrap_or(all)).max(own))
            };
            let both = |others: &[&Made<'_>]| {
                let most = most_of(&figure, others)?;
                Some((most, most_of(&loose, others).unwrap_or(most).max(most)))
            };
            // (With the newest first, a file that several have counts once in the sum.)
            let once = if is_short && !is_live {
                &[][..]
            } else {
                &others
            };
            let all = all_of(&figure, "adds", its).zip(both(once));
            let Some(((least, (most, loose)), up_to)) = all.zip(both(&others)) else {
                out.unknown += 1;
                continue;
            };
            out.made.push(Snapshot {
                paths: vec![(*path).clone()],
                least,
                most,
                loose,
                up_to,
                is_live,
            });
        }
        let n_live = out.made.iter().filter(|s| s.is_live).count();
        out.made.splice(n_live..n_live, rest);
        // What else the backup has.
        for (path, v) in &known {
            let flag = |k: &str| v.at(&["space", k]).and_then(Value::as_bool);
            let is_made = plan.rest.contains(path) || { all.iter() }
                .any(|(p, kids)| *p == path || kids.contains(&path));
            let skipped = self.not_made_kind(fs, v).is_some();
            if flag("seen") == Some(true) && flag("live") == Some(false) && !is_made && !skipped {
                let (a, b) = (figure(v, "full"), loose(v, "full"));
                out.full.0 = out.full.0.saturating_add(a.unwrap_or(0));
                out.full.1 = out.full.1.saturating_add(b.or(a).unwrap_or(0));
            }
        }
        out
    }

    /// Whether the snapshots AFTER fit beside the live system: what that NEEDs, what
    /// stays free (KEPT) and the SIZE of it all.
    /// (NEED_ALL: if nothing compresses.)  USED: what the source had in use, where not all
    /// were measured and that is too much.
    fn snapshots_note(
        &mut self,
        uuid: &str,
        after: &After,
        &[need, need_all, kept, size]: &[u64; 4],
        used: Option<u64>,
    ) {
        let unknown = match after.unknown {
            0 => String::new(),
            n => format!(
                "; how much {n} of its {} hold isn't known, as the dump's time ran out before it had measured them, so they may not fit",
                after.noun()
            ),
        };
        let others: Vec<&Snapshot> = after.made.iter().filter(|s| !s.is_live).collect();
        let sum_of = |of: fn(&Snapshot) -> u64| {
            let all = others.iter().map(|s| of(s));
            all.fold(0, u64::saturating_add)
        };
        let (least, most) = (sum_of(|s| s.least), sum_of(|s| s.most));
        let need_them = range(least, sum_of(|s| s.loose));
        let room = size.saturating_sub(kept).checked_sub(need);
        // (NEED has the live ones already, by their most.)
        let own = after.made.iter().filter(|s| s.is_live);
        let all_room = own.fold(room.unwrap_or(0), |n, s| n.saturating_add(s.up_to.0));
        let over = missing(&after.made, all_room);
        // (The top level's own files have no figure.)
        let measured = others.iter().flat_map(|s| &s.paths).filter(|p| *p != TOP);
        let measured = measured.count();
        if room.is_some() && over.is_empty() && used.is_none() || after.late.is_empty() {
            let more = match measured {
                0 => String::new(),
                n => format!(", and {n} {} {need_them} more", after.noun()),
            };
            let newest = if self.short.contains(uuid) && after.late.len() > after.rest {
                ".  Load makes the newest snapshots first"
            } else {
                ""
            };
            self.notes.push(format!("btrfs {uuid}: the live system takes about {}{more}; the file system made here can hold {}{unknown}{newest}", range(need, need_all), human(size)));
            return;
        }
        // DECISION(snapshots-may-not-fit): btrfs snapshots that may not fit are only named, before
        // the erase and at the end. Alternative: refuse, or let the user pick which to restore.
        // User, 2026-12-25.
        let what = match after.late.len() {
            _ if after.rest > 0 => "not all subvolumes may fit".to_string(),
            1 => "the snapshot may not fit".to_string(),
            n => format!("not all {n} snapshots may fit"),
        };
        let needs = match measured {
            0 => String::new(),
            _ => format!(", and the {} need {need_them}", after.noun()),
        };
        let had = used.map_or_else(String::new, |used| {
            format!("; the source's file system had {} in use", human(used))
        });
        let why = format!(
            "the file system made here can hold {}; the live system takes about {}, and {} stay free.  That leaves {}{needs}{unknown}{had}",
            human(size),
            range(need, need_all),
            human(kept),
            human(room.unwrap_or(0)),
        );
        let names_of = |paths: &[String]| -> Vec<String> {
            paths.iter().map(|p| label(p).to_string()).collect()
        };
        let (paths, which) = if room.is_none() {
            let which = format!(
                "By the estimate there is no room for any of them: {}",
                named(&names_of(&after.late))
            );
            (after.late.clone(), which)
        } else if over.is_empty() {
            (vec![], "Which will be missing isn't known".into())
        } else {
            // (None of the rest is left out: it would stop part way, and nobody knows where.)
            let names = over.iter().flat_map(|s| {
                let mut names = names_of(&s.paths);
                if let Some(last) = names.last_mut() {
                    let all = if s.paths.len() > 1 { "together " } else { "" };
                    *last += &format!(" ({all}up to {})", human(s.up_to.1));
                }
                names
            });
            let shared = match over.len() {
                1 => "",
                _ => ".  What several of them share counts for each, so some of these may be there",
            };
            let which = format!(
                "By the estimate these may be missing: {}{shared}",
                named(&names.collect::<Vec<_>>())
            );
            let paths = over.iter().flat_map(|s| s.paths.clone());
            (paths.collect(), which)
        };
        let text = short_text(uuid, &what, &why, &which, after.rest > 0);
        let paths = paths.into_iter().map(Value::from).collect();
        let all = need.saturating_add(most).max(used.unwrap_or(0));
        self.coded_note(short_note(uuid, text, paths, all, size));
        self.short.insert(uuid.to_string());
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
            .filter(|(_, c)| {
                c.argv.first().is_some_and(|p| p == "zfs")
                    || self.fam.is_some()
                        && c.argv
                            .starts_with(&["mount", "-t", "zfs"].map(String::from))
            })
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
        let held = |d: &Value| {
            d.at(&["space", "logical_referenced_bytes"])
                .and_then(Value::as_u64)
        };
        let dedups = |d: &Value| {
            let dedup =
                std::iter::successors(d.get_str("name"), |n| n.rsplit_once('/').map(|(up, _)| up))
                    .find_map(|n| {
                        let d = all.iter().find(|d| d.get_str("name") == Some(n))?;
                        d.at(&["properties", "dedup", "value"])
                            .and_then(Value::as_str)
                    });
            dedup.is_some_and(|v| v != "off")
        };
        // (Where the restore's own copies share their blocks, it isn't known.)
        let referenced = sum(live
            .iter()
            .filter(|d| !dedups(d))
            .map(|d| held(d).and(d.get("referenced")?.as_u64())))?;
        let off = |d: &Value| d.get_str("compression") == Some("off") && !dedups(d);
        // Those that nothing makes smaller: what they hold is written out in
        // full, copies whose blocks the source shared (`cp` on ZFS 2.3 and
        // later, `FreeBSD` 15) too.
        let full: Vec<&&Value> = live.iter().filter(|d| off(d)).collect();
        let whole = sum(full.iter().map(|d| held(d)))?;
        if whole / 10 * 9 > most {
            let fss: Vec<String> = full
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
                need: whole / 10 * 9,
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
        // (Blocks that copies share count in `used` once for each, dedup's too:
        // more than the pool can hold.)
        let whole_pool = pool.get("size").and_then(Value::as_u64)?;
        let was = used.saturating_add(free).min(whole_pool);
        let size = scaled(was, (most, whole_pool));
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
const IF_WRONG: &str = " If you're sure this is wrong, use `--no-space-check`.";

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
                // DECISION(space-check): a live system that can't fit is refused before the erase,
                // unless --no-space-check. Alternative: only warn. User, 2026-12-25.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Three snapshots, and files of 1, 4 and 9 that some of them have: with the newest
    /// first, or one before it, one that finds no room is named, whatever they share.  The dump counted a
    /// file for the first that has it and isn't made from one that does.
    #[test]
    fn those_that_find_no_room_are_named() {
        let files = [1u64, 4, 9];
        let orders = [[2, 1, 0], [0, 2, 1], [1, 2, 0]];
        let all = (0..512).flat_map(|n| (0..20).map(move |room| (n, room)));
        for ((n, room), order) in all.flat_map(|x| orders.map(|order| (x, order))) {
            let has = |s: usize, f: usize| s < 3 && n >> (3 * f + s) & 1 == 1;
            // What S takes, made from BASE.
            let takes = |s: usize, base: usize| -> u64 {
                let its = (0..3).filter(|&f| has(s, f) && !has(base, f));
                its.map(|f| files[f]).sum()
            };
            let adds = [0, 1, 2].map(|s| takes(s, s.wrapping_sub(1)));
            let all = order.map(|s| {
                let (own, most) = (adds[s], adds[..=s].iter().sum());
                Snapshot {
                    paths: vec![s.to_string()],
                    least: own,
                    most: own,
                    loose: own,
                    up_to: (most, most),
                    is_live: false,
                }
            });
            let said = missing(&all, room);
            let (mut left, mut base) = (room, usize::MAX);
            for (s, x) in order.into_iter().zip(&all) {
                if takes(s, base) <= left {
                    left -= takes(s, base);
                    base = s;
                } else {
                    assert!(said.contains(&x), "{s} of {all:?} in {room}: {said:?}");
                }
            }
        }
    }
}
