//! What becomes of each btrfs subvolume and snapshot: made, shared with
//! another's data, mounted by ID, or left out as a snapshot tool's.

use super::Builder;
use super::names::{num, s};
use super::sharing::{beside, default_subvolume};
use crate::json::Value;
use crate::load::layout::may_mount_btrfs;
use crate::load::snapshots;
use crate::mounts::{last_value, split_options};
use std::collections::{BTreeMap, BTreeSet};

/// A Timeshift snapshot's subvolume (`BigLinux`'s; Mint's or Manjaro's with
/// Timeshift in btrfs mode): `timeshift-btrfs/snapshots/NAME/@...` in the
/// top level, mounted nowhere and in no backup path (shared.rs), so the
/// backup has none of it.  Its NAME (Timeshift's date), or None.  Made, it
/// would be an empty restore point: restoring it would empty `/`.
pub(super) fn timeshift_snapshot<'a>(
    path: &'a str,
    mounts: &[crate::load::shared::Mount],
    others: &[String],
) -> Option<&'a str> {
    let name = crate::load::shared::timeshift_name(path)?;
    unbacked(path, mounts, others).then_some(name)
}

/// The subvolume `path` is mounted nowhere and in no backup path
/// (shared.rs): the backup has none of it, and load makes it empty.
fn unbacked(path: &str, mounts: &[crate::load::shared::Mount], others: &[String]) -> bool {
    let mounted = mounts.iter().any(|m| m.subvol == path);
    !mounted && crate::load::shared::backup_path(mounts, others, path).is_none()
}

/// A Nobara updater rollback subvolume (docs/design/nobara.md, gap (a)):
/// `.nobara-updater/JOB/NAME` in the top level, JOB nobara-updater's job ID
/// (32 lowercase hex digits), NAME `saved` (the read-only snapshot of `/`
/// before an update), `root` (its writable snapshot, the recovery entry's
/// root) or `displaced` (the old root, once a recovered root took its
/// name): `update_recovery.py`'s `create_recovery` and `prune_recovery`,
/// `update_btrfs.py`'s `MANAGED`.  Mounted nowhere and in no backup path,
/// so the backup has none of it.  Its JOB, or None.  Made, it would be an
/// empty rollback target: the recovery entry would boot an empty `/`.
pub(super) fn nobara_updater_snapshot<'a>(
    path: &'a str,
    mounts: &[crate::load::shared::Mount],
    others: &[String],
) -> Option<&'a str> {
    let (job, name) = nobara_job_path(path)?;
    (matches!(name, "saved" | "root" | "displaced") && unbacked(path, mounts, others))
        .then_some(job)
}

/// `.nobara-updater/JOB/NAME` split: JOB a nobara-updater job ID (32
/// lowercase hex digits), NAME a single name.
pub(crate) fn nobara_job_path(path: &str) -> Option<(&str, &str)> {
    let (job, name) = path.strip_prefix(".nobara-updater/")?.split_once('/')?;
    let hex = job.len() == 32 && job.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (hex && !name.contains('/')).then_some((job, name))
}

/// A subvolume load doesn't make, since the backup has none of it: a
/// snapshot tool's own copy of the system (`timeshift_snapshot`,
/// `nobara_updater_snapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NotMade {
    Timeshift,
    NobaraUpdater,
}

impl NotMade {
    /// The kind of `path`'s subvolume and its snapshot's name (Timeshift's
    /// NAME, nobara-updater's JOB), if it's one load doesn't make.
    pub(super) fn of<'a>(
        path: &'a str,
        mounts: &[crate::load::shared::Mount],
        others: &[String],
    ) -> Option<(Self, &'a str)> {
        timeshift_snapshot(path, mounts, others)
            .map(|n| (Self::Timeshift, n))
            .or_else(|| {
                nobara_updater_snapshot(path, mounts, others).map(|j| (Self::NobaraUpdater, j))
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
    let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
    let (all, _) = split_options(&o);
    !all.iter().any(|o| ["nofail", "noauto"].contains(o))
}

impl Builder<'_> {
    /// Each btrfs's plan of shared snapshots (shared.rs), from its
    /// subvolumes and the mounts the mount stage makes of it; with
    /// --btrfs-snapshots copy, only its aliases.  Not by --repo: each stage
    /// may run on its own (--only), and format's must be restore's.
    pub(super) fn btrfs_plans(&mut self) {
        use crate::load::shared::{Mount, Sub};
        if self.fam.is_some() {
            return;
        }
        let share = !self.opts.btrfs_copy;
        // Every mount point the backup read: one of another filesystem at
        // or above a path where a subvolume would show again means the
        // backup holds that filesystem's files there, not an alias's.
        let others = crate::load::shared::backup_mount_points(&self.layout.v);
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let Some(uuid) = s(&fs, "uuid") else { continue };
            let strip = |p: &str| {
                p.trim_start_matches("<FS_TREE>/")
                    .trim_start_matches('/')
                    .to_string()
            };
            let mut subs: Vec<Sub> = fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    Some(Sub {
                        path: strip(&s(v, "path")?),
                        id: v.get("id").and_then(Value::as_u64),
                        generation: v.get("gen").and_then(Value::as_u64),
                        uuid: s(v, "uuid"),
                        parent_uuid: s(v, "parent_uuid"),
                        readonly: v.get("readonly").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect();
            let devs: Vec<String> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.as_str().map(str::to_string))
                .collect();
            let by_id = |id: u64| {
                if id == 5 {
                    Some(String::new())
                } else {
                    subs.iter()
                        .find(|x| x.id == Some(id))
                        .map(|x| x.path.clone())
                }
            };
            let default = fs
                .at(&["default_subvolume", "id"])
                .and_then(Value::as_u64)
                .unwrap_or(5);
            // The subvolume that a line's options name (no such one: None), if
            // they name any.
            let line_mounts = |e: &Value| {
                // fstab's \040 decoded, as libmount does (audit records-2).
                let o = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
                match last_value(&o, "subvol=") {
                    Some(p) => Some(Some(strip(p))),
                    None => last_value(&o, "subvolid=")
                        .and_then(|i| i.parse().ok())
                        .map(by_id),
                }
            };
            let mut needed: BTreeMap<String, String> = self
                .btrfs_lines(&devs)
                .filter(|l| may_stop_the_start(l) && !self.skips(l))
                .filter_map(|l| Some((line_mounts(l)??, s(l, "file")?)))
                .collect();
            let mut mounts = Vec::new();
            // The lines whose place had nothing mounted, which the mount
            // stage doesn't mount either (load/unlisted.rs): no mount
            // point of the backup's.  Their subvolumes are planned where
            // another mount shows them (the top level's at /mnt/pool), as
            // any unmounted subvolume is (audit, btrfs noauto subvolume).
            let mut unmounted = Vec::new();
            for e in self.layout.arr(&["storage", "fstab"]) {
                if !may_mount_btrfs(e)
                    || !s(e, "resolves_to").is_some_and(|r| devs.contains(&r))
                    || self.skips(e)
                {
                    continue;
                }
                let Some(target) = s(e, "file").filter(|f| f.starts_with('/')) else {
                    continue;
                };
                let skip = s(e, "resolves_to")
                    .is_some_and(|r| self.unmounted_kind(e, &target, &r) == Some(false));
                let subvol = line_mounts(e).unwrap_or_else(|| {
                    // transactional-update's /: the booted slot, which the
                    // mount stage mounts (a pending update's default isn't).
                    match crate::load::transactional::booted_root(&self.layout.v)
                        .filter(|_| target == "/")
                    {
                        Some(b) => Some(strip(&b)),
                        None => by_id(default),
                    }
                });
                if let Some(subvol) = subvol {
                    if skip {
                        unmounted.push(Mount { target, subvol });
                    } else {
                        mounts.push(Mount { target, subvol });
                    }
                }
            }
            // The source's mounts of it that no fstab line made (a mount by
            // hand, a .mount unit: load/unlisted.rs), which the backup holds
            // its files at and the mount stage mounts too.
            let sub_paths: Vec<String> = subs.iter().map(|x| x.path.clone()).collect();
            let ways = self.unlisted_btrfs(&devs, &sub_paths, &mut mounts);
            self.unlisted_btrfs_ways.extend(ways);
            // KDE Linux: its tree is the top level at / (load/kdelinux.rs),
            // whatever fstab says.  A line the user added (the same btrfs's
            // subvol=/ at /mnt/top) would plan the shared snapshots from
            // paths the backup doesn't have; the mount stage ignores fstab
            // there too.
            let kde = self.kdelinux_btrfs_mounts(&devs, &subs);
            if !kde.is_empty() {
                mounts = kde;
            }
            // GNOME OS: the root's top level at / (load/gnomeos.rs).
            let gn = self.gnomeos_btrfs_mounts(&devs);
            if !gn.is_empty() {
                mounts = gn;
            }
            let mounts = self.mounts_as_read(&uuid, &devs, &mounts, &others);
            // What a bind mount without them shows: its source is in the tree.
            for l in self.layout.arr(&["storage", "fstab"]) {
                let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
                let is_bind = split_options(&o)
                    .0
                    .iter()
                    .any(|x| ["bind", "rbind"].contains(x));
                let Some((from, file)) = s(l, "spec").zip(s(l, "file")) else {
                    continue;
                };
                if is_bind && from.starts_with('/') && may_stop_the_start(l) && !self.skips(l) {
                    let from = crate::mounts::unescape(&from);
                    let its = crate::load::shared::shown_at(&subs, &mounts, &others, &from);
                    needed.extend(its.filter(|p| !needed.contains_key(p)).map(|p| (p, file)));
                }
            }
            // Timeshift's and nobara-updater's snapshots: not in the
            // backup, so neither made by format nor planned as shared
            // snapshots.  Their IDs are burnt by format's placeholders when
            // a later subvolume needs its own.
            let nm: Vec<(String, NotMade, String)> = subs
                .iter()
                .filter_map(|x| {
                    NotMade::of(&x.path, &mounts, &others)
                        // (Made empty, for the line of fstab.)
                        .filter(|_| !needed.contains_key(&x.path))
                        .map(|(k, n)| (x.path.clone(), k, n.to_string()))
                })
                .collect();
            for kind in [NotMade::Timeshift, NotMade::NobaraUpdater] {
                let names: BTreeSet<&str> = nm
                    .iter()
                    .filter(|(_, k, _)| *k == kind)
                    .map(|(_, _, n)| n.as_str())
                    .collect();
                if names.is_empty() {
                    continue;
                }
                let one = names.len() == 1;
                let list = names.iter().copied().collect::<Vec<_>>().join(", ");
                let n = names.len();
                match kind {
                    NotMade::Timeshift => {
                        let (s_, verb) = if one { ("", "is") } else { ("s", "are") };
                        self.notes.push(format!(
                            "btrfs {uuid}: {n} Timeshift snapshot{s_} ({list}) {verb} not in the backup; not made"
                        ));
                    }
                    // Each job holds two or three subvolumes (saved, root,
                    // displaced): the note counts jobs.
                    NotMade::NobaraUpdater => {
                        let (s_, their) = if one { ("", "its") } else { ("s", "their") };
                        self.notes.push(format!(
                            "btrfs {uuid}: {n} nobara-updater recovery job{s_} ({list}): {their} snapshots are not in the backup; not made"
                        ));
                        // A job's recovery entry and its kernel, on /boot,
                        // come back with /boot, and boot a root that isn't
                        // made; prune_recovery, finding no .nobara-updater,
                        // never removes them (docs/design/nobara.md).  The
                        // job booted (its root at /) keeps its entry.
                        let dead: Vec<&str> = names
                            .iter()
                            .copied()
                            .filter(|j| {
                                let root = format!(".nobara-updater/{j}/root");
                                !mounts.iter().any(|m| m.subvol == root)
                            })
                            .collect();
                        if !dead.is_empty() {
                            let one = dead.len() == 1;
                            let (s_, it, boot) = if one {
                                ("y", "it", "boots")
                            } else {
                                ("ies", "them", "boot")
                            };
                            let files: Vec<String> = dead
                                .iter()
                                .map(|j| format!("/boot/loader/entries/nobara-recovery-{j}.conf and /boot/nobara-updater/{j}/"))
                                .collect();
                            self.notes.push(format!(
                                "btrfs {uuid}: nobara-updater's recovery entr{s_} ({}), restored with /boot, {boot} nothing: {} root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove {it}; delete {it}, and unset nobara_fallback in /boot/grub2/grubenv if it is set",
                                files.join("; "),
                                if one { "its" } else { "their" }
                            ));
                        }
                    }
                }
            }
            // (The links between snapshots run through those too.)
            let all = subs.clone();
            if !nm.is_empty() {
                subs.retain(|x| !nm.iter().any(|(p, _, _)| *p == x.path));
                self.not_made.insert(
                    uuid.clone(),
                    nm.into_iter().map(|(p, k, _)| (p, k)).collect(),
                );
            }
            // Any other subvolume the backup has none of (mounted nowhere,
            // and no mount shows it: below none, or covered there by
            // another mount, `shared::hidden`): format makes it, empty, so
            // that the others keep their IDs and the tree its shape.  One
            // the backup read through a mount of its own isn't (by hand at
            // its own path inside /, which load mounts nowhere:
            // load/unlisted.rs), nor one that holds subvolumes the backup
            // has (openSUSE's @, all of whose content is @/home, @/var...;
            // one with files of its own besides is said where the dump
            // knows of them, `has_files`), nor that of a line that
            // isn't mounted, whose own note says it's made empty
            // (`line_unmounted`).
            let read: BTreeSet<String> = self
                .layout
                .arr(&["storage", "backup_sources"])
                .iter()
                .filter(|e| s(e, "device").is_some_and(|d| devs.contains(&d)))
                .filter_map(|e| crate::covered::source_subvol(&self.layout.v, e))
                .collect();
            let backed = |p: &str| !unbacked(p, &mounts, &others) || read.contains(p);
            // (One that holds such others, only where the dump knows of files in it.)
            let lost = devs.iter().next().map(|d| self.lost_subvolumes(d));
            let lost = lost.unwrap_or_default();
            let empty: Vec<String> = subs
                .iter()
                .filter(|x| !backed(&x.path))
                .filter(|x| {
                    let inner = format!("{}/", x.path);
                    lost.contains(&x.path)
                        || !subs
                            .iter()
                            .any(|y| y.path.starts_with(&inner) && backed(&y.path))
                })
                .filter(|x| !unmounted.iter().any(|u| u.subvol == x.path))
                .map(
                    |x| match crate::load::shared::hidden(&mounts, &others, &x.path) {
                        Some(h) => format!(
                            "{} (at {}, covered by the mount at {})",
                            x.path, h.path, h.by
                        ),
                        None => x.path.clone(),
                    },
                )
                .collect();
            if !empty.is_empty() {
                let (s_, verb, its, it) = if empty.len() == 1 {
                    ("", "is", "its", "it")
                } else {
                    ("s", "are", "their", "them")
                };
                self.notes.push(format!(
                    "btrfs {uuid}: {} subvolume{s_} {verb} made empty, the backup having none of {its} files (mounted nowhere, and no mount of the backup's shows {it}): {}",
                    empty.len(),
                    empty.join(", ")
                ));
            }
            // Booted into a nobara-updater recovery root: it is restored,
            // and only its own entry boots it; the system's other entries
            // name its usual root, which the backup has none of.
            if let Some(job) = mounts.iter().filter(|m| m.target == "/").find_map(|m| {
                nobara_job_path(&m.subvol)
                    .filter(|(_, name)| *name == "root")
                    .map(|(job, _)| job.to_string())
            }) {
                let others_empty = if empty.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; an entry whose root is one made empty ({}) boots an empty root",
                        empty.join(", ")
                    )
                };
                self.notes.push(format!(
                    "btrfs {uuid}: the source ran from nobara-updater's recovery root .nobara-updater/{job}/root (at /), restored there: its entry nobara-recovery-{job} boots it{others_empty}"
                ));
            }
            // The IDs that a line of fstab or a boot entry goes by.
            let line = |x: &Sub| Some((x.id?, self.line_by_id(&devs, x.id?)?));
            let line_ids: BTreeSet<u64> = all.iter().filter_map(line).map(|(id, _)| id).collect();
            let by_id = all
                .iter()
                .filter_map(|x| Some((x.path.clone(), line(x)?.1)));
            let by_id: BTreeMap<String, (String, bool)> = by_id.collect();
            // Where the tree isn't fstab's, the mounts here aren't the system's.
            let mut plan = if self.fstab_tree() {
                let facts = crate::load::shared::Facts {
                    all: &all,
                    is_needed: &|at| crate::load::elsewhere::for_the_boot(&self.layout.v, at),
                    not_held: &|m| self.not_held(&devs, m),
                    is_part: &|x| self.may_be_part(&devs, x),
                    needs_id: &|x| self.needs_id(&fs, &devs, x),
                    line_ids: &line_ids,
                };
                crate::load::shared::plan_mounted(&subs, &mounts, &others, &facts)
            } else {
                crate::load::shared::plan_among(&subs, &mounts, &others, &line_ids)
            };
            let moved = plan.shared.iter().filter(|x| x.id != Some(x.new_id));
            let moved = moved.filter_map(|x| Some((x.id?, &x.path, by_id.get(&x.path)?)));
            let moved = moved.map(|(id, path, (what, stops))| {
                let how = snapshots::by_name(path, id, stops.then(|| self.fstab()).as_deref());
                format!("{what} goes by the ID {id} of {path}, which that can't have here, and so finds nothing to mount; {how}")
            });
            let moved: Vec<String> = moved.collect();
            plan.notes.extend(moved);
            // (Not where the backup has other files at its own mount:
            // load/elsewhere.rs.)
            plan.aliases.retain(|a| !self.has_its_own(a));
            plan.alias_mounts.retain(|(a, _)| !self.has_its_own(a));
            if share {
                self.notes
                    .extend(plan.notes.iter().map(|n| format!("btrfs {uuid}: {n}")));
                if self.opts.repo.is_none() && !plan.shared.is_empty() {
                    let list: Vec<&str> = plan.shared.iter().map(|x| x.path.as_str()).collect();
                    self.notes.push(format!(
                        "btrfs {uuid}: the snapshots {} are made by the restore stage, with --repo; to restore by hand, give --btrfs-snapshots copy (format then makes them, for a restore in full)",
                        list.join(", ")
                    ));
                }
            } else {
                plan.shared.clear();
                plan.filled.clear();
            }
            if self.opts.repo.is_none() {
                for a in &plan.aliases {
                    self.notes.push(format!("btrfs {uuid}: {a} is a subvolume mounted elsewhere, seen again there: a restore by hand leaves it out"));
                }
            }
            plan.notes.clear();
            let its = plan.shared.iter().map(|x| &x.path);
            let its = its.chain(plan.filled.iter().map(|f| &f.path));
            let files = its.map(|p| {
                let dir = p.rsplit_once('/').map_or("", |(d, _)| d);
                let files = beside(p).split_whitespace();
                let files = files.filter_map(|f| {
                    crate::load::shared::backup_path(&mounts, &others, &format!("{dir}/{f}"))
                });
                (p.clone(), files.collect())
            });
            plan.beside = files.collect();
            let a_name = crate::load::shared::backup_path(&mounts, &others, "x");
            plan.top_at = a_name.map(|p| p[..p.len() - 1].to_string());
            plan.by_id = by_id;
            plan.needed = needed;
            plan.unfinished = snapshots::free_prefix(all.iter().map(|x| x.path.as_str()));
            self.btrfs.insert(uuid, plan);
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

    /// Whether X, a mounted snapshot of the btrfs on DEVS, may be mounted as a
    /// working part of the system.  Not if its line in fstab has `nofail` or
    /// `noauto` (the user, 2026-12-25; X is read-only, or one of Timeshift's).  Nor
    /// where people look at an old state, below /mnt, /media, /run or /tmp: with a
    /// line that needs it, it is live there too (`Plan::needed`), but made again as
    /// a snapshot, which shares more.  Without a line it may be: the dump doesn't
    /// say whether a unit mounted it or somebody by hand.
    fn may_be_part(&self, devs: &[String], x: &crate::load::shared::Own) -> bool {
        let is_aside = ["/mnt", "/media", "/run", "/tmp"]
            .iter()
            .any(|d| crate::load::shared::under_dir(&x.at, d));
        let is_its = |l: &&Value| s(l, "file").is_some_and(|f| crate::covered::trim(&f) == x.at);
        let mut its = self.btrfs_lines(devs).filter(is_its).peekable();
        // DECISION(nofail-snapshot-not-live): a read-only snapshot whose fstab line has nofail or
        // noauto isn't part of the live system, so it may fail. Alternative: every mounted one is.
        // User, 2026-12-25.
        !is_aside && (its.peek().is_none() || its.any(may_stop_the_start))
    }

    /// The restored system's fstab, from here.
    pub(super) fn fstab(&self) -> String {
        format!("{}/etc/fstab", self.opts.target)
    }

    /// What mounts a subvolume of the btrfs on DEVS by its ID ID: a line of fstab, or a
    /// boot entry that the dump has; and whether it is a line without `nofail` or
    /// `noauto`, which stops the start.
    fn line_by_id(&self, devs: &[String], id: u64) -> Option<(String, bool)> {
        let is_its = |l: &&Value| {
            let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
            last_value(&o, "subvolid=").and_then(|i| i.parse().ok()) == Some(id)
        };
        let stops = |l: &&Value| may_stop_the_start(l) && !self.skips(l);
        let mut plain = self.btrfs_lines(devs).filter(is_its).filter(stops);
        let line = plain.next().or_else(|| self.btrfs_lines(devs).find(is_its));
        if let Some((l, file)) = line.and_then(|l| Some((l, s(l, "file")?))) {
            return Some((format!("fstab's line for {file}"), stops(&l)));
        }
        let boot = self.layout.v.get("boot").map(Value::compact);
        let mut after = boot.iter().flat_map(|b| b.split("subvolid=").skip(1));
        let has_id =
            |t: &str| t.split(|c: char| !c.is_ascii_digit()).next() == Some(&id.to_string());
        after.any(has_id).then(|| ("a boot entry".into(), false))
    }

    /// What goes by the ID ID of a subvolume of the btrfs FS on DEVS: a line of
    /// fstab, the default subvolume, a qgroup's limit or place in another.
    fn goes_by_id(&self, fs: &Value, devs: &[String], id: u64) -> Option<String> {
        if let Some((what, _)) = self.line_by_id(devs, id) {
            return Some(format!("{what} goes by that"));
        }
        if default_subvolume(fs) == id {
            return Some("it is the default subvolume".into());
        }
        let group = format!("0/{id}");
        let groups = fs.get("qgroups").and_then(Value::as_array);
        let is_used = |q: &Value| {
            let parents = q.get("parents").and_then(Value::as_array);
            parents.is_some_and(|p| !p.is_empty())
                || ["max_referenced", "max_exclusive"]
                    .iter()
                    .any(|k| num(q, k).is_some())
        };
        let its = groups.into_iter().flatten();
        let mut its = its.filter(|q| s(q, "qgroupid").as_deref() == Some(&group));
        its.any(is_used)
            .then(|| format!("its qgroup {group} has a limit, or is in another"))
    }

    /// What goes by the ID of the mounted snapshot X, of the btrfs FS on DEVS,
    /// or may.
    fn needs_id(
        &self,
        fs: &Value,
        devs: &[String],
        x: &crate::load::shared::Own,
    ) -> Option<String> {
        let is_its = |l: &Value| s(l, "file").is_some_and(|f| crate::covered::trim(&f) == x.at);
        if let Some(why) = x.id.and_then(|id| self.goes_by_id(fs, devs, id)) {
            return Some(why);
        }
        let has_line = self.btrfs_lines(devs).any(is_its);
        (!has_line).then(|| "what mounted it, no line of fstab, may go by that".into())
    }

    /// The kind of `v`, a subvolume of the btrfs `fs`, if it is one of the
    /// snapshots `btrfs_plans` found outside the backup, which aren't made.
    pub(crate) fn not_made_kind(&self, fs: &Value, v: &Value) -> Option<NotMade> {
        let nm = s(fs, "uuid").and_then(|u| self.not_made.get(&u))?;
        let p = s(v, "path")?;
        nm.get(p.trim_start_matches("<FS_TREE>/").trim_start_matches('/'))
            .copied()
    }
}
