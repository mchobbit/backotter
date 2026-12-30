//! What the format stage makes inside a new btrfs: its subvolumes with their
//! own IDs, the default one, and quota.

use super::Builder;
use super::btrfsplan::NotMade;
use super::cmd::Cmd;
use super::datasets::KEYSTORE;
use super::names::{num, s};
use super::sharing::LateMarks;
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::load::late::Kind;
use crate::load::layout::{Layout, may_mount_btrfs};
use crate::load::shtools::RUN;
use crate::mounts::last_value;
use std::collections::BTreeMap;

/// Where load mounts the top level (subvolid 5) of the btrfs UUID:
/// `RUN_DIR/btrfs/UUID`, the UUID made one file-name word by
/// `other::safe_run_token`.  A real fsid stays as it is; a layout's `/` or
/// `..` can't take the mount out of `RUN_DIR/btrfs` (ext-audit 002).  Every
/// stage's TOP comes from here, so the format, restore and boot stages
/// agree on it.
pub(crate) fn btrfs_top(uuid: &str) -> String {
    format!(
        "{RUN_DIR}/btrfs/{}",
        crate::other::safe_run_token(uuid, "fs")
    )
}

/// Load's own mount points for LAYOUT outside --target, which a run that was
/// killed may have left mounted: its btrfs top levels (the format, restore
/// and boot stages'), and format's keystore.  Those of a btrfs that --reformat
/// makes another type of too: the run that was killed may have been one
/// without it, and LAYOUT has that btrfs in `load_reformat.was` alone.
pub(crate) fn run_mounts(layout: &Layout) -> Vec<String> {
    let btrfs = layout.arr(&["storage", "btrfs"]).iter();
    let was = layout
        .v
        .at(&["load_reformat", "was"])
        .and_then(Value::as_object);
    let was = was.into_iter().flatten().map(|(_, content)| content);
    let was = was.filter(|c| c.get_str("type") == Some("btrfs"));
    let uuids = btrfs
        .chain(was)
        .filter_map(|f| f.get("uuid").and_then(Value::as_str));
    let mut all: Vec<String> = uuids.map(btrfs_top).collect();
    all.push(format!("{RUN_DIR}/{KEYSTORE}"));
    all
}

/// A subvolume the plan makes: what it is a snapshot of, and the
/// directories in it, by their path there, where one is nested (Some: its
/// path) and on the way to one (None).  A snapshot starts with those its
/// origin has by then, but btrfs takes nothing nested along: in its place
/// is an empty directory, in which nothing can be made.
struct MadeSub {
    origin: Option<String>,
    dirs: BTreeMap<String, Option<String>>,
}

/// The subvolumes made so far, by path.
#[derive(Default)]
struct Nesting(BTreeMap<String, MadeSub>);

/// What is in the way of a subvolume that goes in HOLDER, a snapshot of
/// ORIGIN: the paths of those directories in HOLDER, deepest first, each with
/// what is nested there in ORIGIN, or None on the way to one.
struct InWay {
    holder: String,
    origin: Option<String>,
    dirs: Vec<(String, Option<String>)>,
}

impl InWay {
    /// Their removal, for PATH: rmdir, only what is empty.  AT: where a path
    /// is now.
    fn rmdir(&self, path: &str, at: impl Fn(&str) -> String) -> Option<Cmd> {
        let InWay {
            holder,
            origin,
            dirs,
        } = self;
        if dirs.is_empty() {
            return None;
        }
        let place = dirs
            .iter()
            .find_map(|(_, nested)| nested.as_ref())
            .map_or("there".into(), |n| format!("where {n} is nested"));
        let mut rmdir = Cmd::new(&["rmdir"]).why(format!(
            "{holder}, a snapshot of {}, has an empty directory {place}: {path} is made in its place",
            origin.as_deref().unwrap_or_default()
        ));
        // In HOLDER itself: a subvolume made early that goes there has a
        // temporary name yet, which AT would give for its path.
        rmdir
            .argv
            .extend(dirs.iter().map(|(d, _)| format!("{}/{d}", at(holder))));
        Some(rmdir)
    }
}

impl Nesting {
    fn made(&mut self, path: &str, origin: Option<String>) {
        let from = origin.as_ref().and_then(|o| self.0.get(o));
        let mut dirs = from.map(|m| m.dirs.clone()).unwrap_or_default();
        // Made in its own origin, it isn't in itself.
        dirs.retain(|_, nested| nested.as_deref() != Some(path));
        self.0.insert(path.into(), MadeSub { origin, dirs });
    }

    /// The commands that make room for PATH in its place: the directory it
    /// is in, and in a snapshot the removal (rmdir: only what is empty) of
    /// such an empty directory in its way.  That one is where PATH goes
    /// (transactional-update's /etc in each slot), or below there, with the
    /// directories down to it, or above, where a real one is made instead.
    /// AT: where a path is now, under TOP.
    fn place(&mut self, path: &str, top: &str, at: impl Fn(&str) -> String) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        if let Some((parent, _)) = at(path).rsplit_once('/') {
            if parent != top {
                cmds.push(Cmd::new(&["mkdir", "-p", parent]));
            }
        }
        let Some(way) = self.in_way(path, true) else {
            return cmds;
        };
        if let Some(rmdir) = way.rmdir(path, at) {
            let above = way.holder.len() + 1 + way.dirs[0].0.len() < path.len();
            cmds.insert(if above { 0 } else { cmds.len() }, rmdir);
        }
        cmds
    }

    /// What is in the way of PATH, and goes.  NOW: PATH is made there next; if
    /// not (a shared snapshot's, which the restore stage makes), what is in its
    /// very place stays till then.
    fn in_way(&mut self, path: &str, now: bool) -> Option<InWay> {
        let holder = self.0.iter_mut();
        let holder = holder.filter(|(h, _)| path.starts_with(&format!("{h}/")));
        let (holder, made) = holder.max_by_key(|(h, _)| h.len())?;
        let rest = &path[holder.len() + 1..];
        // Deepest first.
        let way: Vec<(String, Option<String>)> = made
            .dirs
            .iter()
            .rev()
            .filter(|(d, nested)| {
                (now && *d == rest)
                    || d.starts_with(&format!("{rest}/"))
                    || (nested.is_some() && rest.starts_with(&format!("{d}/")))
            })
            .map(|(d, nested)| (d.clone(), nested.clone()))
            .collect();
        made.dirs.retain(|d, _| !way.iter().any(|(w, _)| w == d));
        if now {
            for (i, _) in rest.match_indices('/') {
                made.dirs.entry(rest[..i].into()).or_insert(None);
            }
            made.dirs.insert(rest.into(), Some(path.into()));
        }
        Some(InWay {
            holder: holder.clone(),
            origin: made.origin.clone(),
            dirs: way,
        })
    }
}

/// A command for the quota group of a subvolume made by the restore stage: its
/// place, then the command, where `0/-` stands for the group of the ID it has
/// here.  What an earlier attempt made is there already.
const OF_ITS_GROUP: &str = r#"id=$(btrfs inspect-internal rootid "$1") || exit; shift 2
for w do shift; [ "$w" != 0/- ] || w=0/$id; set -- "$@" "$w"; done
o=$(LC_ALL=C "$@" 2>&1) && exit 0
case $o in *'File exists'*) exit 0 ;; esac
printf '%s\n' "$o" >&2; exit 1"#;

impl Builder<'_> {
    /// The subvolumes a btrfs's mounts name, for a layout that doesn't list
    /// them (a dump that couldn't run btrfs: NixOS's, before its tools were
    /// on the dump's path): fstab's subvol= and those mounted when it was
    /// dumped, without the top level, parents first.
    fn btrfs_named_subvolumes(&self, fs: &Value) -> Vec<String> {
        let devs: Vec<String> = fs
            .get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().map(str::to_string))
            .collect();
        let strip = |p: &str| {
            p.trim_start_matches("<FS_TREE>/")
                .trim_matches('/')
                .to_string()
        };
        let mut names: Vec<String> = Vec::new();
        for e in self.layout.arr(&["storage", "fstab"]) {
            if !may_mount_btrfs(e) || !s(e, "resolves_to").is_some_and(|r| devs.contains(&r)) {
                continue;
            }
            // fstab's \040 decoded, as libmount does (audit records-2).
            let o = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
            names.extend(last_value(&o, "subvol=").map(strip));
        }
        names.extend(
            fs.get("mounted_subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    let (at, sv) = (s(m, "target").unwrap_or_default(), s(m, "subvol")?);
                    Some(crate::covered::subvol_at(&self.layout.v, &at, &sv))
                }),
        );
        names.retain(|p| {
            !p.is_empty() && !p.split('/').any(|c| c.is_empty() || c == "." || c == "..")
        });
        names.sort_by(|a, b| {
            a.matches('/')
                .count()
                .cmp(&b.matches('/').count())
                .then(a.cmp(b))
        });
        names.dedup();
        names
    }

    pub(super) fn btrfs_inside(&mut self, uuid: &str, dev: &str, fs: &Value, out: &mut Vec<Cmd>) {
        let mut subs = fs
            .get("subvolumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if fs.get("subvolumes").and_then(Value::as_array).is_none() {
            let named = self.btrfs_named_subvolumes(fs);
            if !named.is_empty() {
                self.notes.push(format!(
                    "btrfs {uuid}: the layout doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, {}: any other comes back as a plain directory, without its properties",
                    named.join(", ")
                ));
                subs = named
                    .into_iter()
                    .map(|p| crate::json::Obj::new().set("path", p).build())
                    .collect();
            }
        }
        // Timeshift's and nobara-updater's snapshots aren't made, nor their
        // NAME or JOB directories (btrfs_plans noted them).  (UUID, path)
        // of each, for a subvolume made from one.
        let nm_ids = self.not_made_ids(fs);
        let nm_uuids: Vec<(String, String)> = subs
            .iter()
            .filter(|v| self.not_made_kind(fs, v).is_some())
            .filter_map(|v| {
                let p = s(v, "path")?;
                Some((
                    s(v, "uuid")?,
                    p.trim_start_matches("<FS_TREE>/").to_string(),
                ))
            })
            .collect();
        subs.retain(|v| self.not_made_kind(fs, v).is_none());
        let quota = fs
            .get("quota_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default_id = fs
            .at(&["default_subvolume", "id"])
            .and_then(Value::as_u64)
            .unwrap_or(5);
        // `btrfs subvolume set-default` sets the incompat flag DEFAULT_SUBVOL
        // whatever the ID it names, and nothing else sets it: a source on
        // which it was run for ID 5 (BigLinux's big-btrfs-fix-to-timeshift,
        // at every boot) has the flag with the top level as its default.
        let flag_only = default_id == 5
            && fs
                .get("features")
                .and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("default_subvol")));
        if subs.is_empty() && !quota && default_id == 5 && !flag_only {
            return;
        }
        let top = btrfs_top(uuid);
        out.push(Cmd::new(&["mkdir", "-p", &top]));
        out.push(
            Cmd::new(&["mount", "-t", "btrfs", "-o", "subvolid=5", dev, &top])
                .why(format!("btrfs {uuid}: its subvolumes")),
        );
        let mut list: Vec<(String, Value)> = subs
            .iter()
            .filter_map(|v| {
                Some((
                    s(v, "path")?.trim_start_matches("<FS_TREE>/").to_string(),
                    v.clone(),
                ))
            })
            .collect();
        // In the source's ID order, so that each gets the source's ID: btrfs
        // numbers subvolumes from 256 up, and a gap (a deleted subvolume)
        // is burnt with a placeholder, deleted once all are made.  A
        // subvolume inside another always has the larger ID.
        list.sort_by_key(|(p, v)| {
            (
                v.get("id").and_then(Value::as_u64).unwrap_or(u64::MAX),
                p.clone(),
            )
        });
        let mut next = 256u64;
        let mut placeholders = Vec::new();
        let mut made: Vec<(String, String)> = Vec::new();
        let mut nesting = Nesting::default();
        let plan = self.btrfs.get(uuid).cloned().unwrap_or_default();
        // Nested subvolumes in path order: one made (by ID) before the
        // subvolume it is nested in (moved there after it was made, on the
        // source) is made at the top level under a temporary name and moved
        // into place once all are made, parents first.  (its temporary
        // path, its path.)
        let made_here: Vec<String> = list
            .iter()
            .map(|(p, _)| p.clone())
            .filter(|p| !plan.is_shared(p))
            .collect();
        let mut nested_later: Vec<(String, String)> = Vec::new();
        for (i, (path, v)) in list.iter().enumerate() {
            // A shared snapshot is made after the restore (restore stage).
            if plan.is_shared(path) {
                continue;
            }
            if let Some(id) = v.get("id").and_then(Value::as_u64) {
                while next < id && id - next <= 4096 {
                    let ph = format!("{top}/.bko-holt-placeholder-{next}");
                    out.push(
                        Cmd::new(&["btrfs", "subvolume", "create", &ph])
                            .why(format!("burns ID {next}, unused on the source")),
                    );
                    placeholders.push(ph);
                    next += 1;
                }
                next = next.max(id.saturating_add(1));
            }
            // Where PATH is now: below a subvolume still at its temporary
            // name, there.
            let now_at = |p: &str, later: &[(String, String)]| -> String {
                later
                    .iter()
                    .filter(|(_, q)| p == q || p.starts_with(&format!("{q}/")))
                    .max_by_key(|(_, q)| q.len())
                    .map_or_else(
                        || format!("{top}/{p}"),
                        |(tmp, q)| format!("{tmp}{}", &p[q.len()..]),
                    )
            };
            let early = made_here
                .iter()
                .any(|a| path.starts_with(&format!("{a}/")) && !nesting.0.contains_key(a));
            let full = if early {
                let tmp = format!(
                    "{top}/.bko-holt-nested-{}",
                    v.get("id").and_then(Value::as_u64).unwrap_or(i as u64)
                );
                nested_later.push((tmp.clone(), path.clone()));
                tmp
            } else {
                let at = |p: &str| now_at(p, &nested_later);
                out.extend(nesting.place(path, &top, at));
                at(path)
            };
            // A snapshot is made as one of its origin (still empty: the
            // restore fills both), so that it stays a snapshot.
            let origin = v
                .get("parent_uuid")
                .and_then(Value::as_str)
                .and_then(|pu| made.iter().find(|(u, _)| u == pu))
                .map(|(_, p)| p.clone());
            nesting.made(path, origin.clone());
            match &origin {
                Some(o) => out.push(
                    Cmd::new(&[
                        "btrfs",
                        "subvolume",
                        "snapshot",
                        &now_at(o, &nested_later),
                        &full,
                    ])
                    .why(format!("a snapshot of {o}, as on the source")),
                ),
                None => out.push(Cmd::new(&["btrfs", "subvolume", "create", &full])),
            }
            if let Some(u) = s(v, "uuid") {
                made.push((u, path.clone()));
            }
            for (k, pv) in v
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if k == "ro" {
                    continue; // read-only comes after the restore (boot)
                }
                if let Some(val) = pv.as_str() {
                    out.push(Cmd::new(&["btrfs", "property", "set", &full, k, val]));
                }
            }
            let later = v.get("parent_uuid").and_then(Value::as_str).and_then(|pu| {
                list.iter().find(|(p, w)| {
                    plan.is_shared(p) && w.get("uuid").and_then(Value::as_str) == Some(pu)
                })
            });
            let unmade_origin = v
                .get("parent_uuid")
                .and_then(Value::as_str)
                .and_then(|pu| nm_uuids.iter().find(|(u, _)| u == pu));
            if let Some((o, _)) = later {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of {o}, which is made after the restore; it's made as a plain subvolume"));
            } else if let Some((_, o)) = unmade_origin.filter(|_| origin.is_none()) {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of {o}, which isn't made (not in the backup); it's made as a plain subvolume"));
            } else if origin.is_none() && v.get("parent_uuid").is_some_and(|p| !p.is_null()) {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of a subvolume that's gone; it's made as a plain subvolume"));
            }
        }
        // The nested subvolumes made early, into place: parents first.
        nested_later.sort_by_key(|(_, p)| (p.matches('/').count(), p.clone()));
        for (tmp, path) in &nested_later {
            let at = |p: &str| format!("{top}/{p}");
            out.extend(nesting.place(path, &top, at));
            out.push(Cmd::new(&["mv", "-T", tmp, &at(path)]).why(format!(
                "{path}, made before the subvolume it is nested in (its ID is smaller: it was moved there on the source), into place"
            )));
        }
        // A shared snapshot's place too, though it's made later: the main
        // restore makes the directories down to it, and one there.
        for x in &plan.shared {
            let way = nesting.in_way(&x.path, false);
            out.extend(way.and_then(|w| w.rmdir(&x.path, |p| format!("{top}/{p}"))));
        }
        if !placeholders.is_empty() {
            let mut a = vec![
                "btrfs".to_string(),
                "subvolume".into(),
                "delete".into(),
                "--commit-after".into(),
            ];
            a.extend(placeholders);
            out.push(Cmd {
                argv: a,
                ..Cmd::default()
            });
            out.push(
                Cmd::new(&["btrfs", "subvolume", "sync", &top])
                    .why("the placeholders gone before quotas are on (no qgroups for them)"),
            );
        }
        if default_id != 5 {
            match list.iter().find(|(_, v)| v.get("id").and_then(Value::as_u64) == Some(default_id)) {
                Some((p, _)) if plan.is_shared(p) => {} // set once it's made
                Some((p, _)) => out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &format!("{top}/{p}")])),
                None => match nm_ids.iter().find(|(i, _)| *i == default_id) {
                    Some((_, k)) => self.problems.push(format!("btrfs {uuid}: the default subvolume (ID {default_id}) is a {}, which isn't in the backup", k.what())),
                    None => self.problems.push(format!("btrfs {uuid}: the default subvolume (ID {default_id}) isn't in its subvolume list")),
                },
            }
        } else if flag_only {
            out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &top]).why(format!("btrfs {uuid}: the default stays the top level (ID 5), set as on the source, whose superblock has the default_subvol flag that only set-default sets")));
        }
        // With shared snapshots, full qgroups go on after the restore,
        // which they would slow down, with the IDs those got.  Simple
        // quotas are on from mkfs (-O squota) and count only extents
        // written while on: nothing of them waits for the restore but the
        // shared snapshots' own qgroups (btrfs_quota).
        if quota && (plan.shared.is_empty() || self.btrfs_squota(fs)) {
            self.btrfs_quota(fs, &top, &plan, None, out);
        }
        out.push(Cmd::new(&["umount", &top]));
    }

    /// The btrfs FS has simple quotas (`simple_quota`, mkfs's `squota`):
    /// in sysfs's feature list or its superblock's.
    pub(crate) fn btrfs_squota(&self, fs: &Value) -> bool {
        let has = |v: Option<&Value>| {
            v.and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("simple_quota")))
        };
        has(fs.get("features"))
            || fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|d| self.layout.content(d))
                .any(|c| has(c.get("features")))
    }

    /// Quotas, as the source had them: on, the higher-level qgroups
    /// (snapper's 1/0), their members and limits.  A shared snapshot's
    /// level-0 qgroup is by the ID it has here (`OF_ITS_GROUP`).
    ///
    /// Simple quotas (docs/design/kde-linux.md, "Simple quotas") are on
    /// from `mkfs -O squota` and count only the extents written while they
    /// are: never a full `quota enable` (which would turn on full
    /// qgroups) and no rescan (simple quotas have none).  Their
    /// higher-level qgroups, members and limits are made in the format
    /// stage (AFTER false), but for the shared snapshots' level-0 qgroups,
    /// which don't exist until the restore stage makes them (AFTER: how it
    /// marks a snapshot's steps, but not a live subvolume's).
    pub(super) fn btrfs_quota(
        &self,
        fs: &Value,
        top: &str,
        plan: &crate::load::shared::Plan,
        marks: Option<&LateMarks<'_>>,
        out: &mut Vec<Cmd>,
    ) {
        let top = top.to_string();
        let after = marks.is_some();
        let squota = self.btrfs_squota(fs);
        // In the restore stage (AFTER), a qgroup or a membership an
        // earlier attempt made is there already, and btrfs refuses it
        // again with EEXIST: that one is taken as made (Try again, Go on
        // after a reboot: audit meta-3).  Any other failure fails.
        let made_once = |argv: &[&str]| -> Cmd {
            if !after {
                return Cmd::new(argv);
            }
            let mut a: Vec<String> = vec![
                "sh".into(),
                "-c".into(),
                "o=$(LC_ALL=C \"$@\" 2>&1) && exit 0; case $o in *'File exists'*) exit 0 ;; esac; printf '%s\\n' \"$o\" >&2; exit 1".into(),
                "sh".into(),
            ];
            a.extend(argv.iter().map(|w| (*w).to_string()));
            Cmd {
                argv: a,
                ..Cmd::default()
            }
        };
        // The shared snapshot whose level-0 qgroup it is, or that holds the
        // subvolume whose it is, and that one's path.
        let made_later = |id: &str| -> Option<(String, String)> {
            let n = id.strip_prefix("0/")?.parse::<u64>().ok()?;
            plan.shared.iter().find_map(|x| {
                let kids = x.children.iter().map(|c| (c.id, &c.path));
                let mut all = kids.chain([(x.id, &x.path)]);
                let (_, p) = all.find(|(i, _)| *i == Some(n))?;
                Some((x.path.clone(), p.clone()))
            })
        };
        {
            if !squota {
                out.push(Cmd::new(&["btrfs", "quota", "enable", &top]));
                out.push(Cmd::new(&["btrfs", "quota", "rescan", "-w", &top]));
            }
            let mut qgroups = fs
                .get("qgroups")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // A Timeshift or nobara-updater snapshot's level-0 qgroup: its
            // subvolume isn't made.
            let ts: Vec<String> = self
                .not_made_ids(fs)
                .iter()
                .map(|(i, _)| format!("0/{i}"))
                .collect();
            qgroups.retain(|q| !s(q, "qgroupid").is_some_and(|id| ts.contains(&id)));
            // Higher-level qgroups (snapper's 1/0), their members, and limits.
            for q in &qgroups {
                let Some(id) = s(q, "qgroupid") else { continue };
                if !id.starts_with("0/") && !(squota && after) {
                    out.push(made_once(&["btrfs", "qgroup", "create", &id, &top]));
                }
            }
            for q in &qgroups {
                let Some(id) = s(q, "qgroupid") else { continue };
                let later = made_later(&id);
                if squota && later.is_some() != after {
                    continue;
                }
                let from = out.len();
                for p in q
                    .get("parents")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    out.push(made_once(&[
                        "btrfs",
                        "qgroup",
                        "assign",
                        "--no-rescan",
                        &id,
                        p,
                        &top,
                    ]));
                }
                for (k, flag) in [("max_referenced", None), ("max_exclusive", Some("-e"))] {
                    if let Some(n) = num(q, k) {
                        let mut a = vec!["btrfs".to_string(), "qgroup".into(), "limit".into()];
                        a.extend(flag.map(str::to_string));
                        a.extend([n.to_string(), id.clone(), top.clone()]);
                        out.push(Cmd {
                            argv: a,
                            ..Cmd::default()
                        });
                    }
                }
                let Some((snapshot, path)) = later.filter(|_| after) else {
                    continue;
                };
                for c in &mut out[from..] {
                    let its = c.argv.iter().skip_while(|w| *w != "btrfs");
                    let its = its.map(|w| if *w == id { "0/-" } else { w }.to_string());
                    let args = [format!("{top}/{path}"), RUN.to_string()].into_iter();
                    *c = Cmd::script(OF_ITS_GROUP, &args.chain(its).collect::<Vec<_>>())
                        .why(format!("{path}: its qgroup, by the ID it has here"));
                }
                if let Some(m) = marks {
                    m.set(&mut out[from..], Some((&snapshot, None)), Kind::Quota);
                }
            }
            if !squota
                && qgroups.iter().any(|q| {
                    q.get("parents")
                        .and_then(Value::as_array)
                        .is_some_and(|p| !p.is_empty())
                })
            {
                out.push(Cmd::new(&["btrfs", "quota", "rescan", "-w", &top]));
            }
        }
    }

    /// The source's IDs of the btrfs `fs`'s snapshots that aren't made,
    /// with their kinds.
    fn not_made_ids(&self, fs: &Value) -> Vec<(u64, NotMade)> {
        fs.get("subvolumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some((
                    v.get("id").and_then(Value::as_u64)?,
                    self.not_made_kind(fs, v)?,
                ))
            })
            .collect()
    }
}
