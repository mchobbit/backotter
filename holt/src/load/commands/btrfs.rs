//! What the format stage makes inside a new btrfs: its subvolumes with their
//! own IDs, the default one, and quota.

use super::Builder;
use super::btrfsplan::NotMade;
use super::cmd::Cmd;
use super::datasets::KEYSTORE;
use super::names::{num, s};
use super::sharing::{LateMarks, default_subvolume};
use crate::json::Value;
use crate::load::late::Kind;
use crate::load::layout::{Layout, may_mount_btrfs};
use crate::load::shared::Plan;
use crate::load::shtools::RUN;
use crate::load::{RUN_DIR, Stage};
use crate::mounts::last_value;
use crate::report::human;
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
    // autorewritten
    let btrfs = layout.arr(&["storage", "btrfs"]).iter();
    let was = layout.v.at(&["load_reformat", "was"]);
    let was = was.and_then(Value::as_object).into_iter().flatten();
    let was = was
        .map(|(_, content)| content)
        .filter(|c| c.get_str("type") == Some("btrfs"));
    let uuids = btrfs.chain(was).filter_map(|f| f.get_str("uuid"));
    let keystore = format!("{RUN_DIR}/{KEYSTORE}");
    uuids.map(btrfs_top).chain([keystore]).collect()
}

/// The path of the subvolume V of the dump, from the top level.
fn path_of(v: &Value) -> Option<String> {
    Some(s(v, "path")?.trim_start_matches("<FS_TREE>/").to_string())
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
        // autorewritten
        if self.dirs.is_empty() {
            return None;
        }
        let holder = &self.holder;
        let nested = self.dirs.iter().find_map(|(_, nested)| nested.as_ref());
        let place = nested.map_or("there".into(), |n| format!("where {n} is nested"));
        // In HOLDER itself: a subvolume made early that goes there has a
        // temporary name yet, which AT would give for its path.
        let inside = at(holder);
        let dirs = self.dirs.iter().map(|(d, _)| format!("{inside}/{d}"));
        let argv: Vec<String> = ["rmdir".to_string()].into_iter().chain(dirs).collect();
        Some(Cmd::new(&argv).why(format!(
            "{holder}, a snapshot of {}, has an empty directory {place}: {path} is made in its place",
            self.origin.as_deref().unwrap_or_default()
        )))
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
        // autoreviewed: original kept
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
        // autoreviewed: original kept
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

/// A command that makes a qgroup or a membership in the restore stage.  One
/// that an earlier attempt made is there already, and btrfs refuses it again
/// with EEXIST: that is taken as made (Try again, Go on after a reboot: audit
/// meta-3).  Any other failure fails.
const MADE_ONCE: &str = r#"o=$(LC_ALL=C "$@" 2>&1) && exit 0; case $o in *'File exists'*) exit 0 ;; esac; printf '%s\n' "$o" >&2; exit 1"#;

/// Sets a qgroup's limit, once the files are there: whose it is, the size in
/// words and in bytes, its ID, `-e` for what it has alone, where the top level
/// is, then the command.  btrfs takes a limit that is passed already, and then
/// refuses every write: said.
const LIMIT: &str = r#"who=$1; size=$2; max=$3; id=$4; kind=$5; top=$6; shift 7
"$@" || exit
groups=$(LC_ALL=C btrfs qgroup show -re --raw --sync "$top") || exit
printf '%s\n' "$groups" | while read -r group used alone rest; do
  [ "$group" = "$id" ] || continue
  [ "$kind" != -e ] || used=$alone
  [ "$used" -lt "$max" ] || printf '%s\n' "warning: $who: the source's limit, $size, is set, but its files take all of that here, as a restore writes files that shared room in full. Nothing more can be written there until you delete files or set a bigger limit: btrfs qgroup limit ${kind:+$kind }SIZE $id MOUNTPOINT" >&2
done"#;

/// Takes off the limits of the qgroups of the btrfs on a device, mounted at a
/// place, that an earlier attempt set: of those with the IDs given, or of all.
const LIMITS_OFF: &str = r#"dev=$1; top=$2; shift 2; ids=" $* "
mkdir -p "$top" && mount -t btrfs -o subvolid=5,noatime "$dev" "$top" || exit
LC_ALL=C btrfs qgroup show -re --raw "$top" 2>/dev/null | {
  s=0
  while read -r id used alone max max_alone rest; do
    case $id in [0-9]*/[0-9]*) ;; *) continue ;; esac
    case $ids in "  " | *" $id "*) ;; *) continue ;; esac
    [ "$max" = none ] || btrfs qgroup limit none "$id" "$top" || s=1
    [ "$max_alone" = none ] || btrfs qgroup limit -e none "$id" "$top" || s=1
  done
  exit $s
}
s=$?
umount "$top" || exit
exit $s"#;

/// What becomes of the default subvolume.
enum DefaultSubvolume {
    /// Nothing ever set it: it is the top level.
    Untouched,
    /// It was set to the top level.  `btrfs subvolume set-default` sets the
    /// incompat flag `DEFAULT_SUBVOL` whatever the ID it names, and nothing else
    /// sets it: a source on which it was run for ID 5 (`BigLinux`'s
    /// big-btrfs-fix-to-timeshift, at every boot) has the flag with the top
    /// level as its default.
    SetToTop,
    /// The subvolume of this ID.
    Id(u64),
}

impl DefaultSubvolume {
    fn of(fs: &Value) -> Self {
        let mut features = fs.arr_at(&["features"]).iter();
        match default_subvolume(fs) {
            5 if features.any(|x| x.as_str() == Some("default_subvol")) => Self::SetToTop,
            5 => Self::Untouched,
            id => Self::Id(id),
        }
    }
}

/// A subvolume of the dump: its path, and its entry.
type Listed = (String, Value);

/// Where the path P is now, under TOP: below a subvolume still at its temporary
/// name (EARLY: `Making::early`), there.
fn now_at(top: &str, early: &[(String, String)], p: &str) -> String {
    let around = early
        .iter()
        .filter(|(_, q)| p == q || p.starts_with(&format!("{q}/")))
        .max_by_key(|(_, q)| q.len());
    match around {
        Some((tmp, q)) => format!("{tmp}{}", &p[q.len()..]),
        None => format!("{top}/{p}"),
    }
}

/// The subvolumes of one btrfs as the format stage makes them, in the
/// source's ID order, so that each gets the source's ID: btrfs numbers
/// subvolumes from 256 up, and a gap (a deleted subvolume) is burnt with a
/// placeholder, deleted once all are made.  A subvolume inside another always
/// has the larger ID.
struct Making<'a> {
    /// Where the top level is mounted.
    top: &'a str,
    /// The paths of all that this stage makes.
    paths: Vec<&'a str>,
    /// The ID btrfs gives the next one.
    next_id: u64,
    placeholders: Vec<String>,
    /// The source's UUIDs of those made so far, with their paths.
    made: Vec<(String, String)>,
    nesting: Nesting,
    /// Those made (by ID) before the subvolume they are nested in (moved there
    /// after they were made, on the source): made at the top level under a
    /// temporary name, and moved into place once all are made.  (Its temporary
    /// path, its path.)
    early: Vec<(String, String)>,
}

impl<'a> Making<'a> {
    fn new(top: &'a str, paths: Vec<&'a str>) -> Self {
        // autorewritten
        Self {
            top,
            paths,
            next_id: 256,
            placeholders: Vec::new(),
            made: Vec::new(),
            nesting: Nesting::default(),
            early: Vec::new(),
        }
    }

    /// Uses up the unused IDs before ID.
    fn burn_ids_to(&mut self, id: u64, out: &mut Vec<Cmd>) {
        // autorewritten
        while self.next_id < id && id - self.next_id <= 4096 {
            let unused = self.next_id;
            let placeholder = format!("{}/.bko-holt-placeholder-{unused}", self.top);
            out.push(
                Cmd::new(&["btrfs", "subvolume", "create", &placeholder])
                    .why(format!("burns ID {unused}, unused on the source")),
            );
            self.placeholders.push(placeholder);
            self.next_id += 1;
        }
        self.next_id = self.next_id.max(id.saturating_add(1));
    }

    /// Whether PATH's turn comes before that of a subvolume it is nested in.
    fn is_early(&self, path: &str) -> bool {
        self.paths
            .iter()
            .any(|a| path.starts_with(&format!("{a}/")) && !self.nesting.0.contains_key(*a))
    }

    /// The path of the subvolume made already that V is a snapshot of.
    fn origin(&self, v: &Value) -> Option<String> {
        let parent = v.get_str("parent_uuid")?;
        let origin = self.made.iter().find(|(uuid, _)| uuid == parent)?;
        Some(origin.1.clone())
    }

    /// Makes the subvolume V at PATH, the NTH of the list, with its
    /// properties; returns whether it is made as a snapshot.
    fn make(&mut self, nth: usize, path: &str, v: &Value, out: &mut Vec<Cmd>) -> bool {
        // autorewritten
        let id = v.get_u64("id");
        if let Some(id) = id {
            self.burn_ids_to(id, out);
        }
        let full = if self.is_early(path) {
            let tmp = format!("{}/.bko-holt-nested-{}", self.top, id.unwrap_or(nth as u64));
            self.early.push((tmp.clone(), path.to_string()));
            tmp
        } else {
            let at = |p: &str| now_at(self.top, &self.early, p);
            out.extend(self.nesting.place(path, self.top, at));
            at(path)
        };
        // A snapshot is made as one of its origin (still empty: the
        // restore fills both), so that it stays a snapshot.
        let origin = self.origin(v);
        self.nesting.made(path, origin.clone());
        out.push(match &origin {
            Some(o) => {
                let from = now_at(self.top, &self.early, o);
                Cmd::new(&["btrfs", "subvolume", "snapshot", &from, &full])
                    .why(format!("a snapshot of {o}, as on the source"))
            }
            None => Cmd::new(&["btrfs", "subvolume", "create", &full]),
        });
        if let Some(uuid) = s(v, "uuid") {
            self.made.push((uuid, path.to_string()));
        }
        let properties = v.get("properties").and_then(Value::as_object);
        for (name, value) in properties.into_iter().flatten() {
            // (Read-only comes after the restore: boot.)
            if let Some(value) = value.as_str().filter(|_| name != "ro") {
                out.push(Cmd::new(&["btrfs", "property", "set", &full, name, value]));
            }
        }
        origin.is_some()
    }

    /// Moves those made early into place: parents first.
    fn move_early(&mut self, out: &mut Vec<Cmd>) {
        // autorewritten
        let top = self.top;
        self.early
            .sort_by_key(|(_, p)| (p.matches('/').count(), p.clone()));
        for (tmp, path) in &self.early {
            let at = |p: &str| format!("{top}/{p}");
            out.extend(self.nesting.place(path, top, at));
            out.push(Cmd::new(&["mv", "-T", tmp, &at(path)]).why(format!(
                "{path}, made before the subvolume it is nested in (its ID is smaller: it was moved there on the source), into place"
            )));
        }
    }

    /// Clears the place of each shared snapshot of PLAN too, though it's made
    /// later: the main restore makes the directories down to it, and one there.
    fn clear_shared(&mut self, plan: &Plan, out: &mut Vec<Cmd>) {
        for x in &plan.shared {
            let way = self.nesting.in_way(&x.path, false);
            out.extend(way.and_then(|w| w.rmdir(&x.path, |p| format!("{}/{p}", self.top))));
        }
    }

    fn delete_placeholders(self, out: &mut Vec<Cmd>) {
        // autorewritten
        if self.placeholders.is_empty() {
            return;
        }
        let delete = ["btrfs", "subvolume", "delete", "--commit-after"].map(str::to_string);
        let argv: Vec<String> = delete.into_iter().chain(self.placeholders).collect();
        out.push(Cmd::new(&argv));
        out.push(
            Cmd::new(&["btrfs", "subvolume", "sync", self.top])
                .why("the placeholders gone before quotas are on (no qgroups for them)"),
        );
    }
}

/// The shared snapshot of PLAN whose level-0 qgroup ID is, or that holds the
/// subvolume whose it is, and that one's path.
fn made_later(plan: &Plan, id: &str) -> Option<(String, String)> {
    let n = id.strip_prefix("0/")?.parse::<u64>().ok()?;
    plan.shared.iter().find_map(|x| {
        let children = x.children.iter().map(|c| (c.id, &c.path));
        let (_, path) = children
            .chain([(x.id, &x.path)])
            .find(|(i, _)| *i == Some(n))?;
        Some((x.path.clone(), path.clone()))
    })
}

/// The step ARGV that makes a qgroup or a membership; ONCE: where an earlier
/// attempt may have made it.
fn made_once(argv: &[&str], once: bool) -> Cmd {
    if once {
        Cmd::script(MADE_ONCE, argv)
    } else {
        Cmd::new(argv)
    }
}

/// The steps that give the qgroup Q, ID, its places in others.
fn qgroup_places(q: &Value, id: &str, top: &str, once: bool) -> Vec<Cmd> {
    let parents = q.arr_at(&["parents"]).iter().filter_map(Value::as_str);
    parents
        .map(|p| {
            let argv = ["btrfs", "qgroup", "assign", "--no-rescan", id, p, top];
            made_once(&argv, once)
        })
        .collect()
}

/// The limits of the qgroup Q, ID: `-e` for the one of what it has alone, the
/// bytes, and the command that sets it.
fn qgroup_limits(q: &Value, id: &str, top: &str) -> Vec<(&'static str, u64, Cmd)> {
    [("", "max_referenced"), ("-e", "max_exclusive")]
        .into_iter()
        .filter_map(|(kind, key)| {
            let n = num(q, key)?;
            let size = n.to_string();
            let words = ["btrfs", "qgroup", "limit", kind, &size, id, top];
            let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
            Some((kind, n, Cmd::new(&words)))
        })
        .collect()
}

/// Whether the qgroup ID counted a subvolume of FS that is gone (`<stale>`):
/// btrfs keeps such a level-0 group, but takes no place or limit for one that
/// was never there.
fn is_stale(fs: &Value, id: &str) -> bool {
    let of = id.strip_prefix("0/").and_then(|n| n.parse::<u64>().ok());
    let Some((of, subs)) = of.filter(|n| *n != 5).zip(fs.get_arr("subvolumes")) else {
        return false;
    };
    !subs.iter().any(|v| v.get_u64("id") == Some(of))
}

/// The step C for the qgroup ID of the subvolume at PATH, by the ID that one
/// has here.
fn of_its_group(c: &Cmd, id: &str, top: &str, path: &str) -> Cmd {
    let words = c.argv.iter().skip_while(|w| *w != "btrfs");
    let words = words.map(|w| if w == id { "0/-" } else { w }.to_string());
    let args = [format!("{top}/{path}"), RUN.to_string()].into_iter();
    Cmd::script(OF_ITS_GROUP, &args.chain(words).collect::<Vec<_>>())
        .why(format!("{path}: its qgroup, by the ID it has here"))
}

impl Builder<'_> {
    /// The subvolumes a btrfs's mounts name, for a layout that doesn't list
    /// them (a dump that couldn't run btrfs: NixOS's, before its tools were
    /// on the dump's path): fstab's subvol= and those mounted when it was
    /// dumped, without the top level, parents first.
    fn btrfs_named_subvolumes(&self, fs: &Value) -> Vec<String> {
        // autorewritten
        let devs = fs.arr_at(&["devices"]);
        let is_on_it = |e: &Value| {
            e.get_str("resolves_to")
                .is_some_and(|r| devs.iter().any(|d| d.as_str() == Some(r)))
        };
        let lines = self.layout.arr(&["storage", "fstab"]).iter();
        let of_lines = lines
            .filter(|e| may_mount_btrfs(e) && is_on_it(e))
            .filter_map(|e| {
                // fstab's \040 decoded, as libmount does (audit records-2).
                let o = crate::mounts::unescape(e.get_str("options").unwrap_or_default());
                let subvol = last_value(&o, "subvol=")?;
                let subvol = subvol.trim_start_matches("<FS_TREE>/").trim_matches('/');
                Some(subvol.to_string())
            });
        let mounted = fs.arr_at(&["mounted_subvolumes"]).iter().filter_map(|m| {
            let at = m.get_str("target").unwrap_or_default();
            let subvol = m.get_str("subvol")?;
            Some(crate::covered::subvol_at(&self.layout.v, at, subvol))
        });
        let is_plain = |p: &String| !p.split('/').any(|c| matches!(c, "" | "." | ".."));
        let mut names: Vec<String> = of_lines.chain(mounted).filter(is_plain).collect();
        names.sort_by_cached_key(|p| (p.matches('/').count(), p.clone()));
        names.dedup();
        names
    }

    /// The subvolumes of the btrfs UUID, whose entry is FS; one whose dump
    /// doesn't list them has those its mounts name, with a note.
    fn btrfs_subvolumes(&mut self, uuid: &str, fs: &Value) -> Vec<Value> {
        // autorewritten
        if let Some(listed) = fs.get_arr("subvolumes") {
            return listed.clone();
        }
        let named = self.btrfs_named_subvolumes(fs);
        if !named.is_empty() {
            self.notes.push(format!(
                "btrfs {uuid}: the layout doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, {}: any other comes back as a plain directory, without its properties",
                named.join(", ")
            ));
        }
        named
            .into_iter()
            .map(|p| crate::json::Obj::new().set("path", p).build())
            .collect()
    }

    /// Makes what is inside the new btrfs UUID on DEV, whose entry in the dump
    /// is FS: its subvolumes, the default one, and quota.
    pub(super) fn btrfs_inside(&mut self, uuid: &str, dev: &str, fs: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let subs = self.btrfs_subvolumes(uuid, fs);
        // Timeshift's and nobara-updater's snapshots aren't made, nor their
        // NAME or JOB directories (btrfs_plans noted them).
        let (not_made, subs): (Vec<Value>, Vec<Value>) = subs
            .into_iter()
            .partition(|v| self.not_made_kind(fs, v).is_some());
        let quota = fs.get_bool("quota_enabled").unwrap_or(false);
        let default = DefaultSubvolume::of(fs);
        if subs.is_empty() && !quota && matches!(default, DefaultSubvolume::Untouched) {
            return;
        }
        let top = btrfs_top(uuid);
        out.push(Cmd::new(&["mkdir", "-p", &top]));
        out.push(
            Cmd::new(&["mount", "-t", "btrfs", "-o", "subvolid=5", dev, &top])
                .why(format!("btrfs {uuid}: its subvolumes")),
        );
        let mut list: Vec<Listed> = subs
            .into_iter()
            .filter_map(|v| Some((path_of(&v)?, v)))
            .collect();
        list.sort_by_cached_key(|(p, v)| (v.get_u64("id").unwrap_or(u64::MAX), p.clone()));
        let plan = self.btrfs.get(uuid).cloned().unwrap_or_default();
        // (A shared snapshot is made after the restore: restore stage.)
        let here = || {
            list.iter()
                .enumerate()
                .filter(|(_, (p, _))| !plan.is_shared(p))
        };
        let mut making = Making::new(&top, here().map(|(_, (p, _))| p.as_str()).collect());
        for (nth, (path, v)) in here() {
            let is_snapshot = making.make(nth, path, v, out);
            let origin = lost_origin(v, is_snapshot, &list, &plan, &not_made);
            self.notes.extend(origin.map(|origin| {
                format!("btrfs {uuid}: {path} was a snapshot of {origin}; it's made as a plain subvolume")
            }));
        }
        making.move_early(out);
        making.clear_shared(&plan, out);
        making.delete_placeholders(out);
        self.set_default(uuid, &default, fs, &list, &plan, out);
        // Full qgroups go on after the restore, which they would slow down:
        // in the restore stage with shared snapshots, with the IDs those
        // got, else in the boot stage.  Simple quotas are on from mkfs (-O
        // squota) and count only extents written while on: nothing of them
        // waits for the restore but the shared snapshots' own qgroups
        // (btrfs_quota), and every limit.
        if quota {
            if self.btrfs_squota(fs) {
                self.btrfs_quota(fs, &top, &plan, None, out);
            }
            self.quota_later(uuid, dev, fs, &plan);
        }
        out.push(Cmd::new(&["umount", &top]));
    }

    /// Sets the default subvolume of the btrfs UUID, FS, whose subvolumes LIST
    /// has.
    fn set_default(
        &mut self,
        uuid: &str,
        default: &DefaultSubvolume,
        fs: &Value,
        list: &[Listed],
        plan: &Plan,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let top = btrfs_top(uuid);
        let id = match *default {
            DefaultSubvolume::Untouched => return,
            DefaultSubvolume::SetToTop => {
                out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &top]).why(format!("btrfs {uuid}: the default stays the top level (ID 5), set as on the source, whose superblock has the default_subvol flag that only set-default sets")));
                return;
            }
            DefaultSubvolume::Id(id) => id,
        };
        if let Some((path, _)) = list.iter().find(|(_, v)| v.get_u64("id") == Some(id)) {
            // (A shared one is set once it's made.)
            if !plan.is_shared(path) {
                let path = format!("{top}/{path}");
                out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &path]));
            }
            return;
        }
        let not_made = self.not_made_ids(fs);
        self.problems.push(match not_made.iter().find(|(i, _)| *i == id) {
            Some((_, kind)) => format!("btrfs {uuid}: the default subvolume (ID {id}) is a {}, which isn't in the backup", kind.what()),
            None => format!("btrfs {uuid}: the default subvolume (ID {id}) isn't in its subvolume list"),
        });
    }

    /// The btrfs FS has simple quotas (`simple_quota`, mkfs's `squota`):
    /// in sysfs's feature list or its superblock's.
    pub(crate) fn btrfs_squota(&self, fs: &Value) -> bool {
        let has = |v: &Value| {
            let mut features = v.arr_at(&["features"]).iter();
            features.any(|x| x.as_str() == Some("simple_quota"))
        };
        let devices = fs.arr_at(&["devices"]).iter().filter_map(Value::as_str);
        let mut contents = devices.filter_map(|d| self.layout.content(d));
        has(fs) || contents.any(has)
    }

    /// Quotas, as the source had them: on, the higher-level qgroups
    /// (snapper's 1/0), and their members.  A shared snapshot's level-0
    /// qgroup is by the ID it has here (`OF_ITS_GROUP`), and gets its limits
    /// too; the others' limits wait for the boot stage (`quota_later`).
    ///
    /// Simple quotas (docs/design/kde-linux.md, "Simple quotas") are on
    /// from `mkfs -O squota` and count only the extents written while they
    /// are: never a full `quota enable` (which would turn on full
    /// qgroups) and no rescan (simple quotas have none).  Their
    /// higher-level qgroups and members are made in the format stage, but for
    /// the shared snapshots' level-0 qgroups, which don't exist until the
    /// restore stage makes them.
    ///
    /// MARKS: in the restore stage, how it marks a snapshot's steps, but not a
    /// live subvolume's.
    pub(super) fn btrfs_quota(
        &self,
        fs: &Value,
        top: &str,
        plan: &Plan,
        marks: Option<&LateMarks<'_>>,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let after = marks.is_some();
        let squota = self.btrfs_squota(fs);
        let once = after || !squota;
        let rescan = Cmd::new(&["btrfs", "quota", "rescan", "-w", top]);
        if !squota {
            out.push(Cmd::new(&["btrfs", "quota", "enable", top]));
            out.push(rescan.clone());
        }
        let qgroups = self.made_qgroups(fs);
        // Higher-level qgroups (snapper's 1/0); then members.
        if !(squota && after) {
            for (id, _) in qgroups.iter().filter(|(id, _)| !id.starts_with("0/")) {
                out.push(made_once(&["btrfs", "qgroup", "create", id, top], once));
            }
        }
        for &(id, q) in &qgroups {
            let later = made_later(plan, id);
            // (Without --repo nothing makes a shared snapshot.)
            if (later.is_some() && !after) || (squota && later.is_none() && after) {
                continue;
            }
            let mut steps = qgroup_places(q, id, top, once);
            if let (Some(marks), Some((snapshot, path))) = (marks, later) {
                steps.extend(qgroup_limits(q, id, top).into_iter().map(|(_, _, c)| c));
                for c in &mut steps {
                    *c = of_its_group(c, id, top, &path);
                }
                marks.set(&mut steps, Some((&snapshot, None)), Kind::Quota);
            }
            out.extend(steps);
        }
        if !squota
            && qgroups
                .iter()
                .any(|(_, q)| !q.arr_at(&["parents"]).is_empty())
        {
            out.push(rescan);
        }
    }

    /// The qgroups of FS that the restored system gets, with their IDs: not a
    /// Timeshift or nobara-updater snapshot's level-0 one, whose subvolume
    /// isn't made, nor one whose subvolume was gone (`is_stale`).
    fn made_qgroups<'v>(&self, fs: &'v Value) -> Vec<(&'v str, &'v Value)> {
        let not_made = self.not_made_ids(fs);
        let not_made: Vec<String> = not_made.iter().map(|(i, _)| format!("0/{i}")).collect();
        let qgroups = fs.arr_at(&["qgroups"]).iter();
        qgroups
            .filter_map(|q| Some((q.get_str("qgroupid")?, q)))
            .filter(|(id, _)| !not_made.iter().any(|n| n == id) && !is_stale(fs, id))
            .collect()
    }

    /// What waits for the end of the boot stage of the quotas of the btrfs
    /// UUID on DEV, FS: every limit but a shared snapshot's own, and full
    /// qgroups where the restore stage doesn't turn them on.  A limit counts
    /// more here than on the source, as the restore writes files that share
    /// blocks there (reflinks, deduplicated ones) in full, and would stop at
    /// it; so a stage run again takes off those set before (`LIMITS_OFF`).
    fn quota_later(&mut self, uuid: &str, dev: &str, fs: &Value, plan: &Plan) {
        let top = btrfs_top(uuid);
        let mut steps = Vec::new();
        if !self.btrfs_squota(fs) && (plan.shared.is_empty() || self.opts.repo.is_none()) {
            self.btrfs_quota(fs, &top, plan, None, &mut steps);
        }
        let all = fs.arr_at(&["qgroups"]).iter();
        let stale: Vec<&str> = all
            .filter_map(|q| q.get_str("qgroupid"))
            .filter(|id| is_stale(fs, id))
            .collect();
        if !stale.is_empty() {
            self.notes.push(format!(
                "btrfs {uuid}: quota groups of subvolumes that were gone aren't made: {}",
                stale.join(", ")
            ));
        }
        // (The boot stage leaves those that the restore stage set.)
        let (mut limited, mut its) = (false, vec![dev, &top]);
        for (id, q) in self.made_qgroups(fs) {
            let limits = qgroup_limits(q, id, &top);
            limited |= !limits.is_empty();
            if limits.is_empty() || made_later(plan, id).is_some() {
                continue;
            }
            its.push(id);
            let whose = id.strip_prefix("0/").and_then(|n| n.parse::<u64>().ok());
            let mut subs = fs.arr_at(&["subvolumes"]).iter();
            let path = subs
                .find(|v| whose.is_some() && v.get_u64("id") == whose)
                .and_then(path_of);
            let who = match path {
                Some(path) => format!("btrfs {uuid}: {path} (qgroup {id})"),
                None => format!("btrfs {uuid}: qgroup {id}"),
            };
            for (kind, n, c) in limits {
                let (size, max) = (human(n), n.to_string());
                let args = [&who, &size, &max, id, kind, &top, RUN].map(String::from);
                let args: Vec<String> = args.into_iter().chain(c.argv).collect();
                steps.push(Cmd::script(LIMIT, &args).warns().why(format!(
                    "{who}: the source's limit, once the files are there: they can take more room here than there"
                )));
            }
        }
        let mut off = |stage, args: &[&str]| {
            let c = Cmd::script(LIMITS_OFF, args).why(format!(
                "btrfs {uuid}: the quota limits that an earlier attempt set, off until the files are there (none on a first run)"
            ));
            self.limits_off.push((stage, c));
        };
        if limited {
            off(Stage::Restore, &its[..2]);
        }
        if its.len() > 2 {
            off(Stage::Boot, &its);
        }
        if steps.is_empty() {
            return;
        }
        let mount = [
            "mount",
            "-t",
            "btrfs",
            "-o",
            "subvolid=5,noatime",
            dev,
            &top,
        ];
        self.rules_later.push(Cmd::new(&["mkdir", "-p", &top]));
        self.rules_later
            .push(Cmd::new(&mount).why(format!("btrfs {uuid}: its quotas")));
        self.rules_later.append(&mut steps);
        self.rules_later.push(Cmd::new(&["umount", &top]));
    }

    /// The steps of STAGE that take limits off (`quota_later`).
    pub(super) fn limits_off_in(&self, stage: Stage) -> Vec<Cmd> {
        let its = self.limits_off.iter().filter(|(s, _)| *s == stage);
        its.map(|(_, c)| c.clone()).collect()
    }

    /// The source's IDs of the btrfs `fs`'s snapshots that aren't made,
    /// with their kinds.
    fn not_made_ids(&self, fs: &Value) -> Vec<(u64, NotMade)> {
        fs.arr_at(&["subvolumes"])
            .iter()
            .filter_map(|v| Some((v.get_u64("id")?, self.not_made_kind(fs, v)?)))
            .collect()
    }
}

/// What V was a snapshot of, where it can't be made as one: its origin is made
/// later (LIST, PLAN), isn't made (`NOT_MADE`), or is gone.  `IS_SNAPSHOT`: it is
/// made as one.
fn lost_origin(
    v: &Value,
    is_snapshot: bool,
    list: &[Listed],
    plan: &Plan,
    not_made: &[Value],
) -> Option<String> {
    // autorewritten
    let parent = v.get("parent_uuid").filter(|p| !p.is_null())?;
    let is_parent = |w: &Value| parent.as_str().is_some() && w.get("uuid") == Some(parent);
    let mut shared = list.iter().filter(|(p, _)| plan.is_shared(p));
    if let Some((path, _)) = shared.find(|(_, w)| is_parent(w)) {
        return Some(format!("{path}, which is made after the restore"));
    }
    if is_snapshot {
        return None;
    }
    let unmade = not_made.iter().filter(|w| is_parent(w)).find_map(path_of);
    Some(unmade.map_or_else(
        || "a subvolume that's gone".into(),
        |path| format!("{path}, which isn't made (not in the backup)"),
    ))
}
