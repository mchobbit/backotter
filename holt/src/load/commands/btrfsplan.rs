//! What becomes of each btrfs subvolume and snapshot: made, shared with
//! another's data, mounted by ID, or left out as a snapshot tool's.

use super::Builder;
use super::names::{num, s};
use super::sharing::default_subvolume;
use crate::json::Value;
use crate::load::layout::may_mount_btrfs;
use crate::load::shared::{self, InRow, Mount, Own, Plan, Sub};
use crate::load::snapshots;
use crate::load::toprow::{self, TopRow};
use crate::mounts::{last_value, split_options};
use std::collections::{BTreeMap, BTreeSet};

/// The subvolume `path` is mounted nowhere and in no backup path
/// (shared.rs): the backup has none of it, and load makes it empty.
fn unbacked(path: &str, mounts: &[Mount], others: &[String]) -> bool {
    let mounted = mounts.iter().any(|m| m.subvol == path);
    !mounted && shared::backup_path(mounts, others, path).is_none()
}

/// `.nobara-updater/JOB/NAME` split: JOB a nobara-updater job ID (32
/// lowercase hex digits), NAME a single name.
pub(crate) fn nobara_job_path(path: &str) -> Option<(&str, &str)> {
    let (job, name) = path.strip_prefix(".nobara-updater/")?.split_once('/')?;
    let hex = job.len() == 32 && job.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (hex && !name.contains('/')).then_some((job, name))
}

/// A subvolume load doesn't make, since the backup has none of it: a
/// snapshot tool's own copy of the system.  Made, it would be an empty one to
/// go back to: restoring it would empty `/`, or the recovery entry boot an
/// empty one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NotMade {
    /// A Timeshift snapshot's (`BigLinux`'s; Mint's or Manjaro's with Timeshift
    /// in btrfs mode): `timeshift-btrfs/snapshots/NAME/@...` in the top level.
    Timeshift,
    /// A Nobara updater rollback subvolume (docs/design/nobara.md, gap (a)):
    /// `.nobara-updater/JOB/NAME` in the top level, JOB nobara-updater's job ID,
    /// NAME `saved` (the read-only snapshot of `/` before an update), `root`
    /// (its writable snapshot, the recovery entry's root) or `displaced` (the
    /// old root, once a recovered root took its name): `update_recovery.py`'s
    /// `create_recovery` and `prune_recovery`, `update_btrfs.py`'s `MANAGED`.
    NobaraUpdater,
}

impl NotMade {
    /// The kind of `path`'s subvolume and its snapshot's name (Timeshift's
    /// NAME, its date; nobara-updater's JOB), if it's one load doesn't make:
    /// mounted nowhere and in no backup path (shared.rs).
    pub(super) fn of<'a>(
        path: &'a str,
        mounts: &[Mount],
        others: &[String],
    ) -> Option<(Self, &'a str)> {
        Self::by_name(path).filter(|_| unbacked(path, mounts, others))
    }

    /// The same, wherever the backup has its files.
    pub(super) fn by_name(path: &str) -> Option<(Self, &str)> {
        let timeshifts = shared::timeshift_name(path).map(|n| (Self::Timeshift, n));
        timeshifts.or_else(|| {
            let (job, name) = nobara_job_path(path)?;
            matches!(name, "saved" | "root" | "displaced").then_some((Self::NobaraUpdater, job))
        })
    }

    pub(super) fn what(self) -> &'static str {
        match self {
            Self::Timeshift => "Timeshift snapshot",
            Self::NobaraUpdater => "Nobara updater snapshot",
        }
    }
}

/// Whether the system stops as it starts where it can't mount what the line L of
/// fstab names.
fn may_stop_the_start(l: &Value) -> bool {
    !options(l).iter().any(|o| o == "nofail" || o == "noauto")
}

/// The options of the line L of fstab, its \040 decoded, as libmount does
/// (audit records-2).
fn option_text(l: &Value) -> String {
    crate::mounts::unescape(l.get_str("options").unwrap_or_default())
}

/// Those options, one by one.
fn options(l: &Value) -> Vec<String> {
    let text = option_text(l);
    let (all, _) = split_options(&text);
    all.iter().map(ToString::to_string).collect()
}

/// The path P of a subvolume, from the top level.
fn from_the_top(p: &str) -> &str {
    p.trim_start_matches("<FS_TREE>/").trim_start_matches('/')
}

/// The subvolumes that FS, an entry of `storage.btrfs`, lists.
fn listed_subs(fs: &Value) -> Vec<Sub> {
    // autorewritten
    let listed = fs.arr_at(&["subvolumes"]).iter();
    listed
        .filter_map(|v| {
            Some(Sub {
                path: from_the_top(v.get_str("path")?).to_string(),
                id: v.get_u64("id"),
                generation: v.get_u64("gen"),
                uuid: s(v, "uuid"),
                parent_uuid: s(v, "parent_uuid"),
                readonly: v.get_bool("readonly") == Some(true),
            })
        })
        .collect()
}

/// Whether the line L of fstab mounts at the place of the snapshot X.
fn is_at(l: &Value, x: &Own) -> bool {
    l.get_str("file")
        .is_some_and(|f| crate::covered::trim(f) == x.at)
}

/// A btrfs of the dump that a plan is made for.
struct Planned<'a> {
    /// Its entry in `storage.btrfs`.
    entry: &'a Value,
    uuid: &'a str,
    /// Its source devices.
    devs: Vec<String>,
    subs: Vec<Sub>,
    /// Every mount point the backup read: one of another filesystem at
    /// or above a path where a subvolume would show again means the
    /// backup holds that filesystem's files there, not an alias's.
    others: &'a [String],
}

impl Planned<'_> {
    /// The path of the subvolume with the ID ID.
    fn path_of(&self, id: u64) -> Option<String> {
        if id == 5 {
            return Some(String::new());
        }
        let sub = self.subs.iter().find(|x| x.id == Some(id))?;
        Some(sub.path.clone())
    }

    /// The subvolume that the options of the line L of fstab name (no such one:
    /// None); DEFAULT: where they name none.
    fn of_line(&self, l: &Value, default: impl FnOnce() -> Option<String>) -> Option<String> {
        let o = option_text(l);
        if let Some(path) = last_value(&o, "subvol=") {
            return Some(from_the_top(path).to_string());
        }
        match last_value(&o, "subvolid=").and_then(|i| i.parse().ok()) {
            Some(id) => self.path_of(id),
            None => default(),
        }
    }

    /// Those of its subvolumes that load doesn't make: Timeshift's and
    /// nobara-updater's snapshots.  They aren't in the backup, so neither made
    /// by format nor planned as shared snapshots.  Their IDs are burnt by
    /// format's placeholders when a later subvolume needs its own.  (One that
    /// is NEEDED is made empty, for its line of fstab.)
    fn not_made(&self, mounts: &[Mount], needed: &BTreeMap<String, String>) -> Vec<LeftOut> {
        // autorewritten
        let subs = self.subs.iter().filter(|x| !needed.contains_key(&x.path));
        subs.filter_map(|x| {
            let (kind, name) = NotMade::of(&x.path, mounts, self.others)?;
            Some(LeftOut {
                path: x.path.clone(),
                kind,
                name: name.to_string(),
            })
        })
        .collect()
    }

    /// The paths in the backup, or else in its ROW, of the files beside each snapshot of
    /// PLAN.  (One with a mount of its own may have them in the row only.)
    fn beside(
        &self,
        plan: &Plan,
        mounts: &[Mount],
        row: Option<&TopRow>,
    ) -> BTreeMap<String, Vec<String>> {
        // autorewritten
        let shared = plan.shared.iter().map(|x| &x.path);
        let all = shared.chain(plan.filled.iter().map(|f| &f.path));
        all.map(|p| {
            let dir = p.rsplit_once('/').map_or("", |(dir, _)| dir);
            let files = shared::beside(p).split_whitespace();
            let files = files.filter_map(|f| {
                let path = format!("{dir}/{f}");
                let at = shared::backup_path(mounts, self.others, &path);
                at.or_else(|| row?.backup_path(&path))
            });
            (p.clone(), files.collect())
        })
        .collect()
    }

    /// Those of its subvolumes that only ROW has (`Builder::in_row`), each with what it
    /// takes to make it as a snapshot, if it can be one: it has files, as far as the dump
    /// knows (an empty one may have to be there as the system starts, which copies it to
    /// `/`, as NixOS does with a blank root), nothing is nested in it, and a live subvolume
    /// that the backup has is a relative of it.
    fn as_snapshots(
        &self,
        in_row: &BTreeSet<&str>,
        row: Option<&TopRow>,
        mounts: &[Mount],
        not_held: &dyn Fn(&Mount) -> Option<String>,
    ) -> InRow {
        let is_empty = |path: &str| {
            let mut all = self.entry.arr_at(&["subvolumes"]).iter();
            let its = all.find(|v| v.get_str("path").map(from_the_top) == Some(path));
            its.and_then(|v| v.bool_at(&["space", "has_files"])) == Some(false)
        };
        let all = self
            .subs
            .iter()
            .filter(|s| in_row.contains(s.path.as_str()));
        all.map(|s| {
            let mut others = self.subs.iter().filter(|o| o.path != s.path);
            let is_whole = !is_empty(&s.path) && !others.any(|o| shared::under(&o.path, &s.path));
            let live = || shared::nearest_live(s, &self.subs, mounts, not_held);
            let at = row.and_then(|r| r.backup_path(&s.path));
            let how = at.filter(|_| is_whole).and_then(|at| Some((at, live()?)));
            (s.path.clone(), how)
        })
        .collect()
    }
}

/// A subvolume that isn't made, and its snapshot's name (`NotMade::of`).
struct LeftOut {
    path: String,
    kind: NotMade,
    name: String,
}

/// What the notes say of LEFT, the subvolumes of the btrfs UUID that aren't
/// made; MOUNTS: that btrfs's.
fn not_made_notes(uuid: &str, left: &[LeftOut], mounts: &[Mount]) -> Vec<String> {
    // autorewritten
    let names = |kind| -> BTreeSet<&str> {
        let its = left.iter().filter(|x| x.kind == kind);
        its.map(|x| x.name.as_str()).collect()
    };
    let list = |names: &BTreeSet<&str>| names.iter().copied().collect::<Vec<_>>().join(", ");
    let mut notes = Vec::new();
    let snapshots = names(NotMade::Timeshift);
    if !snapshots.is_empty() {
        let n = snapshots.len();
        let (s_, verb) = if n == 1 { ("", "is") } else { ("s", "are") };
        notes.push(format!(
            "btrfs {uuid}: {n} Timeshift snapshot{s_} ({}) {verb} not in the backup; not made",
            list(&snapshots)
        ));
    }
    // Each job holds two or three subvolumes (saved, root, displaced): the
    // note counts jobs.
    let jobs = names(NotMade::NobaraUpdater);
    if !jobs.is_empty() {
        let n = jobs.len();
        let (s_, their) = if n == 1 { ("", "its") } else { ("s", "their") };
        notes.push(format!(
            "btrfs {uuid}: {n} nobara-updater recovery job{s_} ({}): {their} snapshots are not in the backup; not made",
            list(&jobs)
        ));
    }
    notes.extend(dead_entries_note(uuid, &jobs, mounts));
    notes
}

/// The note on the recovery entries of nobara-updater's JOBS that boot nothing.
/// A job's entry and its kernel, on /boot, come back with /boot, and boot a
/// root that isn't made; `prune_recovery`, finding no .nobara-updater, never
/// removes them (docs/design/nobara.md).  The job booted (its root at /) keeps
/// its entry.
fn dead_entries_note(uuid: &str, jobs: &BTreeSet<&str>, mounts: &[Mount]) -> Option<String> {
    // autorewritten
    let is_booted = |job: &str| {
        let root = format!(".nobara-updater/{job}/root");
        mounts.iter().any(|m| m.subvol == root)
    };
    let files: Vec<String> = jobs
        .iter()
        .filter(|job| !is_booted(job))
        .map(|job| {
            format!(
                "/boot/loader/entries/nobara-recovery-{job}.conf and /boot/nobara-updater/{job}/"
            )
        })
        .collect();
    let (y, it, boot, its) = match files.len() {
        0 => return None,
        1 => ("y", "it", "boots", "its"),
        _ => ("ies", "them", "boot", "their"),
    };
    Some(format!(
        "btrfs {uuid}: nobara-updater's recovery entr{y} ({}), restored with /boot, {boot} nothing: {its} root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove {it}; delete {it}, and unset nobara_fallback in /boot/grub2/grubenv if it is set",
        files.join("; ")
    ))
}

/// The note on the EMPTY subvolumes of the btrfs UUID.
fn made_empty_note(uuid: &str, empty: &[String]) -> Option<String> {
    // autorewritten
    let (s_, verb, its, it) = match empty.len() {
        0 => return None,
        1 => ("", "is", "its", "it"),
        _ => ("s", "are", "their", "them"),
    };
    Some(format!(
        "btrfs {uuid}: {} subvolume{s_} {verb} made empty, the backup having none of {its} files (mounted nowhere, and no mount of the backup's shows {it}): {}",
        empty.len(),
        empty.join(", ")
    ))
}

/// The note on a source booted into a nobara-updater recovery root: it is
/// restored, and only its own entry boots it; the system's other entries name
/// its usual root, which the backup has none of (EMPTY).
fn recovery_root_note(uuid: &str, mounts: &[Mount], empty: &[String]) -> Option<String> {
    // autorewritten
    let mut roots = mounts.iter().filter(|m| m.target == "/");
    let (job, _) =
        roots.find_map(|m| nobara_job_path(&m.subvol).filter(|(_, name)| *name == "root"))?;
    let others_empty = if empty.is_empty() {
        String::new()
    } else {
        format!(
            "; an entry whose root is one made empty ({}) boots an empty root",
            empty.join(", ")
        )
    };
    Some(format!(
        "btrfs {uuid}: the source ran from nobara-updater's recovery root .nobara-updater/{job}/root (at /), restored there: its entry nobara-recovery-{job} boots it{others_empty}"
    ))
}

/// The notes on what the backup has at AT of the btrfs FS that no mount showed, and that PLAN
/// doesn't make as snapshots (`Plan::rest`).  `BY_HAND`: there is no --repo.
fn rest_notes(fs: &Planned<'_>, at: &str, plan: &Plan, by_hand: bool) -> Vec<String> {
    let (uuid, rest) = (fs.uuid, &plan.rest);
    let and = match rest.len() {
        0 => "",
        1 => ", and the subvolume ",
        _ => ", and the subvolumes ",
    };
    let has = format!(
        "btrfs {uuid}: the backup also has, at {at}, what no mount showed when it was made: the files of the top level itself{and}{}.",
        rest.join(", ")
    );
    if by_hand {
        return vec![format!("{has} {}", how_by_hand(fs, at, plan))];
    }
    let in_full = if rest.is_empty() {
        ""
    } else {
        ", each subvolume in full, so without what it shared with another"
    };
    let mut out = vec![format!(
        "{has} They are restored in the snapshots stage, after boot{in_full}"
    )];
    let needed = plan.needed.iter().filter(|(p, _)| rest.contains(p));
    let needed = needed.map(|(p, line)| format!("{p}, which fstab mounts at {line}"));
    let default = default_subvolume(fs.entry);
    let default = fs.path_of(default).filter(|p| rest.contains(p));
    let default = default.map(|p| format!("{p}, the default subvolume"));
    out.extend(needed.chain(default).map(|what| {
        format!("btrfs {uuid}: {what}, is empty until the snapshots stage has run: let that end before you start the restored system")
    }));
    out
}

/// How to restore that without load.
fn how_by_hand(fs: &Planned<'_>, at: &str, plan: &Plan) -> String {
    // (Load makes those as snapshots, and their places stay free here.)
    let in_row = plan.shared.iter().filter(|x| x.in_row);
    let beside = in_row.clone().filter_map(|x| plan.beside.get(&x.path));
    let beside = beside.flatten().filter_map(|f| f.strip_prefix(at));
    let out: BTreeSet<&str> = in_row
        .map(|x| x.path.as_str())
        .chain(beside.map(|f| f.trim_start_matches('/')))
        .collect();
    let out = Vec::from_iter(out).join(", ");
    let but = if out.is_empty() {
        out
    } else {
        format!(", but for {out}, and what is in them")
    };
    let quotas = if fs.entry.get_bool("quota_enabled") == Some(true) {
        "  Then turn its quotas on, and set its limits: load does that in the snapshots stage"
    } else {
        ""
    };
    format!(
        "Only a load with --repo restores them.  By hand, after the restore and before the boot stage: mount this btrfs with -o subvolid=5, and restore {at} onto that{but}, with the archiver's --numeric-id and --target-metadata, and with neither --exact nor --delete, which would delete all that the backup has elsewhere{quotas}"
    )
}

impl Builder<'_> {
    /// Each btrfs's plan of shared snapshots (shared.rs), from its
    /// subvolumes and the mounts the mount stage makes of it; with
    /// --btrfs-snapshots copy, only its aliases.  Not by --repo: each stage
    /// may run on its own (--only), and format's must be restore's.
    pub(super) fn btrfs_plans(&mut self) {
        // autorewritten
        if self.fam.is_some() {
            return;
        }
        let others = shared::backup_mount_points(&self.layout.v);
        for entry in self.layout.arr(&["storage", "btrfs"]) {
            let Some(uuid) = entry.get_str("uuid") else {
                continue;
            };
            let devs = entry.arr_at(&["devices"]).iter().filter_map(Value::as_str);
            let fs = Planned {
                entry,
                uuid,
                devs: devs.map(str::to_string).collect(),
                subs: listed_subs(entry),
                others: &others,
            };
            let plan = self.btrfs_plan(&fs);
            self.btrfs.insert(uuid.to_string(), plan);
        }
        for at in toprow::of_no_btrfs(&self.layout.v) {
            self.notes.push(format!(
                "the backup also has files at {at}, of a btrfs that this restore doesn't make: they aren't restored"
            ));
        }
    }

    /// The plan of FS, with the notes on it.
    fn btrfs_plan(&mut self, fs: &Planned<'_>) -> Plan {
        // autorewritten
        let uuid = fs.uuid;
        let (mounts, unmounted) = self.btrfs_mounts(fs);
        let needed = self.needed_subvolumes(fs, &mounts);
        let row = TopRow::of(&self.layout.v, fs.entry);
        let in_row = row.as_ref().map(|r| self.in_row(fs, r, &mounts));
        let in_row = in_row.unwrap_or_default();
        let mut left_out = fs.not_made(&mounts, &needed);
        left_out.retain(|l| !in_row.contains(l.path.as_str()));
        let mut subs = fs.subs.clone();
        subs.retain(|x| !left_out.iter().any(|l| l.path == x.path));
        let snapshots = fs.as_snapshots(&in_row, row.as_ref(), &mounts, &|m| {
            self.not_held(&fs.devs, m)
        });
        let mut plan = self.plan_of_snapshots(fs, &subs, &mounts, &needed, &snapshots);
        let told = std::mem::take(&mut plan.notes);
        if self.opts.btrfs_copy {
            plan.shared.clear();
            plan.filled.clear();
        }
        let rest = fs.subs.iter().map(|x| &x.path);
        let rest = rest.filter(|p| in_row.contains(p.as_str()) && !plan.is_shared(p));
        plan.rest = rest.cloned().collect();
        plan.rest_at = row.as_ref().and_then(|r| r.backup_path(""));
        let notes = not_made_notes(uuid, &left_out, &mounts);
        self.notes.extend(notes);
        if !left_out.is_empty() {
            let kinds = left_out.into_iter().map(|l| (l.path, l.kind));
            self.not_made.insert(uuid.to_string(), kinds.collect());
        }
        let mut empty = self.made_empty(fs, &subs, &mounts, &unmounted);
        empty.retain(|(path, _)| !plan.is_shared(path));
        let lacking = empty.iter().filter(|(path, _)| !plan.rest.contains(path));
        let lacking: Vec<String> = lacking.map(|(_, name)| name.clone()).collect();
        self.notes.extend(made_empty_note(uuid, &lacking));
        let recovery = recovery_root_note(uuid, &mounts, &lacking);
        self.notes.extend(recovery);
        plan.needed = needed;
        // (Not where the backup has other files at its own mount:
        // load/elsewhere.rs.)
        plan.aliases.retain(|a| !self.has_its_own(a));
        plan.alias_mounts.retain(|(a, _)| !self.has_its_own(a));
        self.plan_notes(uuid, &plan, &told);
        // (Of a mount that another one hid, only the row has the files.)
        let read = toprow::read_by_the_backup(&self.layout.v, &mounts);
        let shown = if row.is_some() { &read } else { &mounts };
        plan.beside = fs.beside(&plan, shown, row.as_ref());
        if let Some(at) = &plan.rest_at {
            let notes = rest_notes(fs, at, &plan, self.opts.repo.is_none());
            self.notes.extend(notes);
        }
        let a_name = shared::backup_path(&mounts, fs.others, "x");
        plan.top_at = a_name.map(|p| p[..p.len() - 1].to_string());
        // (The links between snapshots run through those not made too.)
        plan.unfinished = snapshots::free_prefix(fs.subs.iter().map(|x| x.path.as_str()));
        plan
    }

    /// The mounts of FS that the mount stage makes, as the backup read them;
    /// and those of the lines whose place had nothing mounted, which the mount
    /// stage doesn't mount either (load/unlisted.rs): no mount point of the
    /// backup's.  Their subvolumes are planned where another mount shows them
    /// (the top level's at /mnt/pool), as any unmounted subvolume is (audit,
    /// btrfs noauto subvolume).
    fn btrfs_mounts(&mut self, fs: &Planned<'_>) -> (Vec<Mount>, Vec<Mount>) {
        // autorewritten
        let (mut mounts, mut unmounted) = (Vec::new(), Vec::new());
        for l in self.btrfs_lines(&fs.devs).filter(|l| !self.skips(l)) {
            let Some(target) = s(l, "file").filter(|f| f.starts_with('/')) else {
                continue;
            };
            let Some(subvol) = fs.of_line(l, || self.default_mounted(fs, &target)) else {
                continue;
            };
            let on = l.get_str("resolves_to").unwrap_or_default();
            if self.unmounted_kind(l, &target, on) == Some(false) {
                unmounted.push(Mount { target, subvol });
            } else {
                mounts.push(Mount { target, subvol });
            }
        }
        // The source's mounts of it that no fstab line made (a mount by
        // hand, a .mount unit: load/unlisted.rs), which the backup holds
        // its files at and the mount stage mounts too.
        let paths: Vec<String> = fs.subs.iter().map(|x| x.path.clone()).collect();
        let ways = self.unlisted_btrfs(&fs.devs, &paths, &mut mounts);
        self.unlisted_btrfs_ways.extend(ways);
        // KDE Linux: its tree is the top level at / (load/kdelinux.rs),
        // whatever fstab says.  A line the user added (the same btrfs's
        // subvol=/ at /mnt/top) would plan the shared snapshots from
        // paths the backup doesn't have; the mount stage ignores fstab
        // there too.
        let kde_linux = self.kdelinux_btrfs_mounts(&fs.devs, &fs.subs);
        // GNOME OS: the root's top level at / (load/gnomeos.rs).
        let gnome_os = self.gnomeos_btrfs_mounts(&fs.devs);
        for own in [kde_linux, gnome_os] {
            if !own.is_empty() {
                mounts = own;
            }
        }
        let mounts = self.mounts_as_read(fs.uuid, &fs.devs, &mounts, fs.others);
        (mounts, unmounted)
    }

    /// The subvolume of FS that is mounted at TARGET by a line that names none:
    /// the default one, but transactional-update's / is the booted slot, which
    /// the mount stage mounts (a pending update's default isn't).
    fn default_mounted(&self, fs: &Planned<'_>, target: &str) -> Option<String> {
        let booted = (target == "/")
            .then(|| crate::load::transactional::booted_root(&self.layout.v))
            .flatten();
        match booted {
            Some(slot) => Some(from_the_top(&slot).to_string()),
            None => fs.path_of(default_subvolume(fs.entry)),
        }
    }

    /// The subvolumes of FS that a line of fstab needs for the system to start,
    /// each with that line's place.
    fn needed_subvolumes(&self, fs: &Planned<'_>, mounts: &[Mount]) -> BTreeMap<String, String> {
        // autorewritten
        let is_needed = |l: &&Value| may_stop_the_start(l) && !self.skips(l);
        let mut needed: BTreeMap<String, String> = self
            .btrfs_lines(&fs.devs)
            .filter(is_needed)
            .filter_map(|l| Some((fs.of_line(l, || None)?, s(l, "file")?)))
            .collect();
        // What a bind mount without them shows: its source is in the tree.
        let lines = self.layout.arr(&["storage", "fstab"]).iter();
        for l in lines.filter(is_needed) {
            let (Some(from), Some(file)) = (l.get_str("spec"), l.get_str("file")) else {
                continue;
            };
            let is_bind = options(l).iter().any(|o| o == "bind" || o == "rbind");
            if is_bind && from.starts_with('/') {
                let from = crate::mounts::unescape(from);
                if let Some(path) = shared::shown_at(&fs.subs, mounts, fs.others, &from) {
                    needed.entry(path).or_insert_with(|| file.to_string());
                }
            }
        }
        needed
    }

    /// Those of SUBS, the subvolumes of FS that are made, that the backup has
    /// none of (mounted nowhere, and no mount shows it: below none, or covered
    /// there by another mount, `shared::hidden`), each with what the note calls
    /// it: format makes each, empty, so that the others keep their IDs and the
    /// tree its shape.
    fn made_empty(
        &self,
        fs: &Planned<'_>,
        subs: &[Sub],
        mounts: &[Mount],
        unmounted: &[Mount],
    ) -> Vec<(String, String)> {
        // autorewritten
        let read = self.read_by_itself(fs);
        let is_backed = |p: &str| !unbacked(p, mounts, fs.others) || read.contains(p);
        // Nor one that holds subvolumes the backup has (openSUSE's @, all of
        // whose content is @/home, @/var...), but where the dump knows of files
        // of its own in it (`has_files`).
        let lost = fs.devs.first().map(|d| self.lost_subvolumes(d));
        let lost = lost.unwrap_or_default();
        let holds_backed = |x: &Sub| {
            let inner = format!("{}/", x.path);
            subs.iter()
                .any(|y| y.path.starts_with(&inner) && is_backed(&y.path))
        };
        // Nor that of a line that isn't mounted, whose own note says it's made
        // empty (`line_unmounted`).
        let has_own_note = |x: &Sub| unmounted.iter().any(|u| u.subvol == x.path);
        subs.iter()
            .filter(|x| !is_backed(&x.path))
            .filter(|x| lost.contains(&x.path) || !holds_backed(x))
            .filter(|x| !has_own_note(x))
            .map(|x| {
                let name = match shared::hidden(mounts, fs.others, &x.path) {
                    Some(h) => format!(
                        "{} (at {}, covered by the mount at {})",
                        x.path, h.path, h.by
                    ),
                    None => x.path.clone(),
                };
                (x.path.clone(), name)
            })
            .collect()
    }

    /// The subvolumes of FS that the backup read through a mount of their own, also by
    /// hand at a path inside / (which load mounts nowhere: load/unlisted.rs).
    fn read_by_itself(&self, fs: &Planned<'_>) -> BTreeSet<String> {
        let sources = self.layout.arr(&["storage", "backup_sources"]).iter();
        sources
            .filter(|e| s(e, "device").is_some_and(|d| fs.devs.contains(&d)))
            .filter_map(|e| crate::covered::source_subvol(&self.layout.v, e))
            .collect()
    }

    /// The subvolumes of FS that no mount showed the backup, and that it has in ROW.
    fn in_row<'f>(&self, fs: &'f Planned<'_>, row: &TopRow, mounts: &[Mount]) -> BTreeSet<&'f str> {
        let read = self.read_by_itself(fs);
        let has_mount = |p: &str| mounts.iter().any(|m| m.subvol == p);
        let shown = toprow::read_by_the_backup(&self.layout.v, mounts);
        let is_in_row = |p: &&str| {
            !has_mount(p)
                && unbacked(p, &shown, fs.others)
                && !read.contains(*p)
                && row.backup_path(p).is_some()
        };
        let all = fs.subs.iter().map(|x| x.path.as_str());
        all.filter(is_in_row).collect()
    }

    /// The plan of SUBS, the subvolumes of FS that are made, by MOUNTS, with
    /// what goes by an ID.  NEEDED: `needed_subvolumes`; IN_ROW: `as_snapshots`.
    fn plan_of_snapshots(
        &self,
        fs: &Planned<'_>,
        subs: &[Sub],
        mounts: &[Mount],
        needed: &BTreeMap<String, String>,
        in_row: &InRow,
    ) -> Plan {
        // autorewritten
        // The IDs that a line of fstab or a boot entry goes by.
        let mut line_ids = BTreeSet::new();
        let mut by_id = BTreeMap::new();
        for x in &fs.subs {
            let line = x.id.and_then(|id| Some((id, self.line_by_id(fs, id)?)));
            if let Some((id, line)) = line {
                line_ids.insert(id);
                by_id.insert(x.path.clone(), line);
            }
        }
        let started = self.started(fs.entry, needed);
        let is_live = |path: &str, readonly| shared::is_live(&started, path, readonly);
        let is_short = self.short.contains(fs.uuid);
        // Where the tree isn't fstab's, the mounts here aren't the system's.
        let mut plan = if self.fstab_tree() {
            let facts = shared::Facts {
                all: &fs.subs,
                is_needed: &|at| crate::load::elsewhere::for_the_boot(&self.layout.v, at),
                not_held: &|m| self.not_held(&fs.devs, m),
                is_part: &|x| self.may_be_part(fs, x),
                needs_id: &|x| self.needs_id(fs, x),
                line_ids: &line_ids,
                is_live: &is_live,
                in_row,
                is_short,
            };
            shared::plan_mounted(subs, mounts, fs.others, &facts)
        } else {
            let (own, order) = (
                (&[][..], &[][..]),
                (&is_live as shared::LiveRule<'_>, is_short),
            );
            shared::plan_making(subs, mounts, fs.others, own, in_row, &line_ids, order)
        };
        for x in plan.shared.iter().filter(|x| x.id != Some(x.new_id)) {
            let (Some(id), Some((what, stops))) = (x.id, by_id.get(&x.path)) else {
                continue;
            };
            let path = &x.path;
            let how = snapshots::by_name(path, id, stops.then(|| self.fstab()).as_deref());
            plan.notes.push(format!("{what} goes by the ID {id} of {path}, which that can't have here, and so finds nothing to mount; {how}"));
        }
        plan.by_id = by_id;
        plan
    }

    /// The notes on PLAN, the btrfs UUID's: TOLD are its own.
    fn plan_notes(&mut self, uuid: &str, plan: &Plan, told: &[String]) {
        // autorewritten
        let by_hand = self.opts.repo.is_none();
        if !self.opts.btrfs_copy {
            self.notes
                .extend(told.iter().map(|n| format!("btrfs {uuid}: {n}")));
            if by_hand && !plan.shared.is_empty() {
                let list: Vec<&str> = plan.shared.iter().map(|x| x.path.as_str()).collect();
                self.notes.push(format!(
                    "btrfs {uuid}: the snapshots {} are made only with --repo; to restore by hand, give --btrfs-snapshots copy (format then makes them, for a restore in full)",
                    list.join(", ")
                ));
            }
        }
        if by_hand {
            self.notes.extend(plan.aliases.iter().map(|a| {
                format!("btrfs {uuid}: {a} is a subvolume mounted elsewhere, seen again there: a restore by hand leaves it out")
            }));
        }
    }

    /// The lines of fstab that mount a btrfs on DEVS.
    fn btrfs_lines<'v>(&'v self, devs: &'v [String]) -> impl Iterator<Item = &'v Value> + 'v {
        self.layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(move |l| {
                may_mount_btrfs(l) && s(l, "resolves_to").is_some_and(|d| devs.contains(&d))
            })
    }

    /// Whether X, a mounted snapshot of the btrfs FS, may be mounted as a
    /// working part of the system.  Not if its line in fstab has `nofail` or
    /// `noauto` (the user, 2026-12-25; X is read-only, or one of Timeshift's).  Nor
    /// where people look at an old state, below /mnt, /media, /run or /tmp: with a
    /// line that needs it, it is live there too (`Plan::needed`), but made again as
    /// a snapshot, which shares more.  Without a line it may be: the dump doesn't
    /// say whether a unit mounted it or somebody by hand.
    fn may_be_part(&self, fs: &Planned<'_>, x: &Own) -> bool {
        let is_aside = ["/mnt", "/media", "/run", "/tmp"]
            .iter()
            .any(|d| shared::under_dir(&x.at, d));
        let its: Vec<&Value> = self.btrfs_lines(&fs.devs).filter(|l| is_at(l, x)).collect();
        // DECISION(nofail-snapshot-not-live): a read-only snapshot whose fstab line has nofail or
        // noauto isn't part of the live system, so it may fail. Alternative: every mounted one is.
        // User, 2026-12-25.
        !is_aside && (its.is_empty() || its.into_iter().any(may_stop_the_start))
    }

    /// The restored system's fstab, from here.
    pub(super) fn fstab(&self) -> String {
        format!("{}/etc/fstab", self.opts.target)
    }

    /// What mounts a subvolume of the btrfs FS by its ID ID: a line of fstab, or a
    /// boot entry that the dump has; and whether it is a line without `nofail` or
    /// `noauto`, which stops the start.
    fn line_by_id(&self, fs: &Planned<'_>, id: u64) -> Option<(String, bool)> {
        // autorewritten
        let is_its = |l: &&Value| {
            let named = last_value(&option_text(l), "subvolid=").and_then(|i| i.parse().ok());
            named == Some(id)
        };
        let stops = |l: &Value| may_stop_the_start(l) && !self.skips(l);
        let its: Vec<&Value> = self.btrfs_lines(&fs.devs).filter(is_its).collect();
        let line = its.iter().find(|l| stops(l)).or(its.first());
        if let Some((l, file)) = line.and_then(|l| Some((l, l.get_str("file")?))) {
            return Some((format!("fstab's line for {file}"), stops(l)));
        }
        let boot = self.layout.v.get("boot")?.compact();
        let id = id.to_string();
        let digits = |t: &str| t.split(|c: char| !c.is_ascii_digit()).next() == Some(&id);
        let is_in_boot = boot.split("subvolid=").skip(1).any(digits);
        is_in_boot.then(|| ("a boot entry".into(), false))
    }

    /// What goes by the ID ID of a subvolume of the btrfs FS: a line of fstab, the
    /// default subvolume, a qgroup's limit or place in another.
    fn goes_by_id(&self, fs: &Planned<'_>, id: u64) -> Option<String> {
        // autorewritten
        if let Some((what, _)) = self.line_by_id(fs, id) {
            return Some(format!("{what} goes by that"));
        }
        if default_subvolume(fs.entry) == id {
            return Some("it is the default subvolume".into());
        }
        let group = format!("0/{id}");
        let is_used = |q: &Value| {
            !q.arr_at(&["parents"]).is_empty()
                || num(q, "max_referenced").is_some()
                || num(q, "max_exclusive").is_some()
        };
        let mut groups = fs.entry.arr_at(&["qgroups"]).iter();
        groups
            .any(|q| q.get_str("qgroupid") == Some(&group) && is_used(q))
            .then(|| format!("its qgroup {group} has a limit, or is in another"))
    }

    /// What goes by the ID of the mounted snapshot X, of the btrfs FS, or may.
    fn needs_id(&self, fs: &Planned<'_>, x: &Own) -> Option<String> {
        if let Some(why) = x.id.and_then(|id| self.goes_by_id(fs, id)) {
            return Some(why);
        }
        let has_line = self.btrfs_lines(&fs.devs).any(|l| is_at(l, x));
        (!has_line).then(|| "what mounted it, no line of fstab, may go by that".into())
    }

    /// The kind of `v`, a subvolume of the btrfs `fs`, if it is one of the
    /// snapshots `btrfs_plans` found outside the backup, which aren't made.
    pub(crate) fn not_made_kind(&self, fs: &Value, v: &Value) -> Option<NotMade> {
        let nm = s(fs, "uuid").and_then(|u| self.not_made.get(&u))?;
        let p = s(v, "path")?;
        nm.get(from_the_top(&p)).copied()
    }
}
