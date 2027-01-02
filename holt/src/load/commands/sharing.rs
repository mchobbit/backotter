//! btrfs snapshots that share data with their origin, filled one from the
//! other so that they share it again; and what no mount of a btrfs showed when the backup
//! was made.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::Cmd;
use super::restore::with_repo_env;
use crate::json::Value;
use crate::load::late::{EXIT_NOT_THERE, Kind, Late, NOT_THERE, STATE, TOP};
use crate::load::shared::{Plan, Shared, beside, glob_literal, is_live, timeshift_name};
use crate::load::shtools::RUN;
use crate::load::{RUN_DIR, shell_quote, snapshots, state, toprow};
use std::collections::{BTreeMap, BTreeSet};

/// Whether the subvolume P is the subvolume PATH, or below it.
fn is_in(p: &str, path: &str) -> bool {
    let rest = p.strip_prefix(path);
    rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// A snapshot that load makes, or fills in its place.
struct Making<'a> {
    path: &'a str,
    /// The source's ID, by which it has its temporary name, and the one it gets.
    id: u64,
    new_id: u64,
    /// Where the backup has its files.
    at: &'a str,
    /// What it may clone from: where the backup has that, and its path.
    live: Option<&'a (String, String)>,
    is_live: bool,
    /// A line of fstab goes by its ID.
    is_by_id: bool,
    /// What the temporary names start with.
    prefix: &'a str,
    is_mounted: bool,
    in_place: bool,
    readonly: bool,
    /// The name of its Timeshift snapshot, if it is a part of one that is made after boot,
    /// all of it.  (Where the system starts from a part, the others go by the record that is
    /// there with that.)
    date: Option<&'a str>,
}

impl<'a> Making<'a> {
    fn of_filled(f: &'a crate::load::shared::Own) -> Self {
        // autoreviewed: original kept
        let id = f.id.unwrap_or_default();
        Self {
            path: &f.path,
            id,
            new_id: id,
            at: &f.at,
            live: Some(&f.live),
            is_live: false,
            is_by_id: false,
            prefix: snapshots::UNFINISHED,
            is_mounted: true,
            in_place: true,
            readonly: f.readonly,
            date: None,
        }
    }

    fn of_shared(x: &'a Shared) -> Self {
        // autorewritten
        Self {
            path: &x.path,
            id: x.id.unwrap_or(x.new_id),
            new_id: x.new_id,
            at: &x.backup,
            live: x.clone_from.as_ref(),
            is_live: false,
            is_by_id: false,
            prefix: snapshots::UNFINISHED,
            is_mounted: x.mounted,
            in_place: false,
            readonly: x.readonly,
            date: None,
        }
    }

    /// bko-holt's VERB for a snapshot below TOP (load/snapshots.rs).
    fn helper(verb: &str, top: &str) -> Vec<String> {
        let exe = crate::load::zfs_be::self_exe();
        [&exe, snapshots::VERB, verb, top]
            .map(String::from)
            .to_vec()
    }

    /// The same, for this one.
    fn step(&self, verb: &str, top: &str) -> Vec<String> {
        let mut args = Self::helper(verb, top);
        args.extend([self.path.to_string(), self.id.to_string()]);
        args.extend(self.how());
        args
    }

    /// What each of its steps has to know: that the list in the btrfs has it, and what
    /// the temporary names start with.
    fn how(&self) -> Vec<String> {
        let mut args = Vec::new();
        args.extend((!self.is_live).then(|| "--late".to_string()));
        if self.prefix != snapshots::UNFINISHED {
            args.extend(["--unfinished", self.prefix].map(String::from));
        }
        args
    }

    /// The step C, but only where the snapshot is whole, and in its place: it may have
    /// been deleted since, and something else be there.
    fn if_whole(&self, top: &str, c: Cmd) -> Cmd {
        let mut args = self.step("if-whole", top);
        args.push(RUN.to_string());
        args.extend(c.argv);
        Cmd {
            why: c.why,
            ..Cmd::new(&args)
        }
    }

    /// What puts it in its place.
    fn place(&self, top: &str) -> Cmd {
        let mut args = self.step("place", top);
        args.extend(self.date.map(|_| "--date".to_string()));
        Cmd::new(&args).why(format!("{}: whole, so in its place", self.path))
    }

    /// As one of the parts of its `date`, for bko-holt: whether the source had it
    /// writable, and which it is.
    fn part(&self) -> [String; 2] {
        let flag = if self.readonly { "--part" } else { "--rw" };
        [flag.to_string(), format!("{}:{}", self.id, self.path)]
    }

    /// What puts it aside when it fails, the Ith of ALL, which are made in that
    /// order.  Where something mounts it, or it is the live system's, an empty
    /// subvolume stays in its place.  The files `beside` it go too, but not while
    /// they tell of another.
    fn aside(&self, top: &str, all: &[Self], i: usize) -> Cmd {
        // autorewritten
        let mut args = self.step("aside", top);
        args.extend(["--new-id".to_string(), self.new_id.to_string()]);
        // (Nor one for what `format` made: an empty one would have another ID, and the
        // next run would take it for that.)
        let stays = !self.in_place && (self.is_mounted || self.is_live || self.is_by_id);
        let flags = [
            ("--by-id", self.is_by_id),
            ("--stays", stays),
            ("--ro", self.readonly),
        ];
        let given = flags.into_iter().filter(|(_, given)| *given);
        args.extend(given.map(|(flag, _)| flag.to_string()));
        for f in beside(self.path).split_whitespace() {
            args.extend(["--beside".to_string(), f.to_string()]);
        }
        if self.date.is_some() {
            args.push("--date".to_string());
            let others = all.iter().enumerate();
            let others = others.filter(|(j, x)| *j != i && x.date == self.date);
            args.extend(others.flat_map(|(_, x)| x.part()));
        } else if timeshift_name(self.path).is_some() {
            let dir = |p: &'a str| p.rsplit_once('/').map(|(d, _)| d);
            let others = all.iter().enumerate().filter(|(j, _)| *j != i);
            for (j, x) in others.filter(|(_, x)| dir(x.path) == dir(self.path)) {
                let when = if j > i { "--later" } else { "--sibling" };
                args.extend([when.to_string(), x.path.to_string()]);
            }
        }
        Cmd::new(&args)
    }
}

/// The ID of the default subvolume of FS, an entry of `storage.btrfs`.
pub(super) fn default_subvolume(fs: &Value) -> u64 {
    fs.u64_at(&["default_subvolume", "id"]).unwrap_or(5)
}

/// Marks the steps of a btrfs's snapshots (`Cmd::late`), those of PLAN; LIVE
/// (`Builder::live_shared`) are the live system's.
pub(super) struct LateMarks<'a> {
    fs: &'a str,
    live: BTreeSet<String>,
    plan: &'a Plan,
    /// For the snapshots stage, which nothing may end.
    is_late: bool,
}

impl LateMarks<'_> {
    /// CMDS, which do KIND, are OF's: a snapshot's path and its place in the
    /// restored tree, or all the snapshots'.
    pub(super) fn set(&self, cmds: &mut [Cmd], of: Option<(&str, Option<&str>)>, kind: Kind) {
        // autoreviewed: original kept
        let path = of.map(|(path, _)| path);
        let is_its = |p: &str| path.is_some_and(|x| is_in(p, x));
        let mut lines = self.plan.needed.iter();
        let line = lines.find(|(p, _)| is_its(p));
        let line = line.map(|(p, at)| (p.clone(), at.clone()));
        for c in cmds {
            c.late = Some(Late {
                fs: self.fs.to_string(),
                name: path.map(str::to_string),
                at: of.and_then(|(_, at)| at).map(str::to_string),
                is_live: !self.is_late && path.is_some_and(|p| self.live.contains(p)),
                is_rest: path.is_some_and(|p| self.plan.rest.iter().any(|r| r == p)),
                line: line.clone(),
                kind,
                ..Late::default()
            });
        }
    }

    /// CMDS make the snapshot X; UNDO puts it aside.
    fn makes(&self, cmds: &mut [Cmd], x: &Making<'_>, undo: &Cmd) {
        // autorewritten
        // (For who runs the steps by hand.)
        if let Some(c) = cmds.first_mut() {
            let how = if x.is_live {
                format!(
                    "if the backup hasn't got it (exit status {EXIT_NOT_THERE}), go on, and once all are made: {STATE}={NOT_THERE}"
                )
            } else {
                "if one of its steps fails, go on with the next one, and once all are made:"
                    .to_string()
            };
            let why = c.why.take().unwrap_or_default();
            c.why = Some(format!("{why}\n{how} {}", undo.shell().trim_end()));
        }
        self.set(cmds, Some((x.path, Some(x.at))), Kind::Makes);
        let plan = self.plan;
        let beside = plan.beside.get(x.path).cloned();
        let top_at = plan.top_at.as_ref();
        let kept_at = top_at.map(|t| format!("{t}{}", snapshots::unfinished(x.prefix, x.id)));
        for late in cmds.iter_mut().filter_map(|c| c.late.as_mut()) {
            late.mounted = x.is_mounted;
            late.ids = (x.id, x.new_id);
            late.is_by_id = x.is_by_id;
            late.in_place = x.in_place;
            late.beside = beside.clone().unwrap_or_default();
            late.kept_at.clone_from(&kept_at);
            late.undo = Some(Box::new(undo.clone()));
        }
    }
}

/// Steps of the snapshots stage that go by the first of all its btrfs's: without them no
/// snapshot of any is made.
fn for_all(cmds: &mut [Cmd]) {
    for c in cmds {
        c.late = Some(Late {
            kind: Kind::Opens,
            ..Late::default()
        });
    }
}

/// A command for the subvolume at `$1`, which may have been deleted since.
pub(super) const IF_THERE: &str = r#"[ -d "$1" ] || exit 0; shift 2; "$@""#;

/// The read-only flag `$1` for the subvolumes that are there of the others.
const EACH_RO: &str = r#"ro=$1; shift; s=0
for d do [ "$(stat -c %i "$d" 2>/dev/null)" != 256 ] || btrfs property set -ts "$d" ro "$ro" || s=1; done
exit $s"#;

/// Close's step for a list: the device, the top level's place, whether that is
/// read-only, and the command.  (Nothing is there where close ran before.)
pub(super) const LIST_END: &str = r#"dev=$1; top=$2; ro=$3; shift 4
[ -e "$dev" ] || exit 0
mkdir -p "$top" && mount -t btrfs -o subvolid=5,noatime "$dev" "$top" || exit
s=0
[ -z "$ro" ] || btrfs property set -ts "$top" ro false || s=1
"$@" || s=1
[ -z "$ro" ] || btrfs property set -ts "$top" ro true || s=1
umount "$top" || exit
exit $s"#;

/// A mount, but where something is mounted already (an earlier attempt's).
const MOUNT_ONCE: &str = r#"dir=$1; shift 2; mountpoint -q "$dir" || "$@""#;

/// The snapshot `--snapshot` names, and `path` (a path of the restored
/// tree) as a path in it: below its own `ID:PATH`'s PATH, if it has one
/// (a backup of a source mounted elsewhere, /mnt/src).
pub(super) fn snapshot_path(snapshot: &str, path: &str) -> (String, String) {
    let (id, below) = snapshot.split_once(':').unwrap_or((snapshot, ""));
    let below = below.trim_end_matches('/');
    let path = match (below, path) {
        ("", _) => path.to_string(),
        (_, "/") => below.to_string(),
        _ => format!("{below}{path}"),
    };
    (id.to_string(), path)
}

/// A btrfs that load makes snapshots of, or fills those that are there.
struct Sharing<'a> {
    /// Its entry in the dump's storage.btrfs, its UUID, and its device here.
    fs: &'a Value,
    uuid: &'a str,
    dev: String,
    /// Where its top level is mounted.
    top: String,
    plan: Plan,
    /// The live system's (`Builder::live_shared`).
    live: BTreeSet<String>,
}

impl Sharing<'_> {
    /// Those that the snapshots stage makes, or fills.
    fn late(&self) -> Vec<Making<'_>> {
        let all = Snapshots::of(self, true).all;
        all.into_iter().filter(|x| !x.is_live).collect()
    }

    /// What the backup has of it that no mount showed, but for what is made as a snapshot:
    /// the top level's own files, and the subvolumes of `Plan::rest`.
    fn rest(&self) -> Vec<Late> {
        let Some(top) = &self.plan.rest_at else {
            return Vec::new();
        };
        let of = |name: &str, at: String| Late {
            fs: self.uuid.to_string(),
            name: Some(name.to_string()),
            at: Some(at),
            is_rest: true,
            ..Late::default()
        };
        let subs = self.plan.rest.iter().map(|p| of(p, format!("{top}/{p}")));
        [of(TOP, top.clone())].into_iter().chain(subs).collect()
    }

    /// SNAPSHOTS, a text that speaks of those alone, or WITH_REST, where there is a rest.
    fn either<'t>(&self, snapshots: &'t str, with_rest: &'t str) -> &'t str {
        if self.plan.rest_at.is_some() {
            with_rest
        } else {
            snapshots
        }
    }

    /// The files beside its snapshots, by their paths from the top level, that only `fetch`
    /// restores.
    fn records(&self) -> BTreeSet<String> {
        let all = self.plan.beside.iter();
        let all = all.flat_map(|(path, files)| files.iter().map(move |f| (path, f)));
        let all = all.filter(|(_, f)| f.starts_with(toprow::DIR));
        all.filter_map(|(path, f)| {
            let (dir, name) = (path.rsplit_once('/')?.0, f.rsplit_once('/')?.1);
            Some(format!("{dir}/{name}"))
        })
        .collect()
    }

    fn is_top_read_only(&self) -> bool {
        self.fs.bool_at(&["top_level", "readonly"]) == Some(true)
    }

    /// The step that mounts the top level.
    fn mount(&self) -> [Cmd; 2] {
        let (dev, top) = (&*self.dev, &*self.top);
        let mount = ["mount", "-t", "btrfs", "-o", "subvolid=5,noatime", dev, top];
        [Cmd::new(&["mkdir", "-p", top]), Cmd::new(&mount)]
    }

    /// C, a step for the list in the top level, with that mounted for it, and writable.
    /// (The boot stage makes it read-only again.)
    fn with_list(&self, c: Cmd) -> Vec<Cmd> {
        let mut out = self.mount().to_vec();
        if self.is_top_read_only() {
            let off = ["btrfs", "property", "set", "-ts", &self.top, "ro", "false"];
            out.push(Cmd::new(&off));
        }
        out.extend([c, Cmd::new(&["umount", &self.top])]);
        out
    }
}

/// The snapshots of a btrfs: those that the restore stage makes, or those of the
/// snapshots stage (`is_late`).
pub(super) struct Snapshots<'a> {
    of: &'a Sharing<'a>,
    top: &'a str,
    plan: &'a Plan,
    is_late: bool,
    /// So many bytes stay free, whatever becomes of them.
    keep_free: Option<u64>,
    /// In the order they are filled: the live system's, then the others.  Of each
    /// group first the mounted ones that keep their place (`Plan::filled`), which
    /// others may be made from, then the shared ones, in the plan's order.
    all: Vec<Making<'a>>,
    mark: LateMarks<'a>,
}

impl<'a> Snapshots<'a> {
    fn of(of: &'a Sharing<'a>, is_late: bool) -> Self {
        // autorewritten
        let (plan, live) = (&of.plan, &of.live);
        let filled = plan.filled.iter().map(Making::of_filled);
        let all = filled.chain(plan.shared.iter().map(Making::of_shared));
        let live_dates: BTreeSet<&str> = live.iter().filter_map(|p| timeshift_name(p)).collect();
        let all = all.map(|x| {
            let is_live = live.contains(x.path);
            Making {
                is_live,
                is_by_id: plan.by_id.contains_key(x.path),
                prefix: &plan.unfinished,
                // (The boot stage makes what is filled in place of the live ones so.)
                readonly: x.readonly && !(is_live && x.in_place),
                date: timeshift_name(x.path).filter(|date| !live_dates.contains(date)),
                ..x
            }
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|x| !x.is_live);
        Self {
            of,
            top: &of.top,
            plan,
            is_late,
            keep_free: None,
            all,
            mark: LateMarks {
                fs: of.uuid,
                live: live.clone(),
                plan,
                is_late,
            },
        }
    }

    /// Those of this stage, each with its place among `all`.
    fn its(&self) -> impl Iterator<Item = (usize, &Making<'a>)> {
        let all = self.all.iter().enumerate();
        all.filter(|(_, x)| x.is_live != self.is_late)
    }

    /// Whether the btrfs's quotas go on in this stage: after all its snapshots.
    fn has_quota(&self) -> bool {
        // (With no shared one and no rest, format's quotas are on.)
        let is_on = self.of.fs.get_bool("quota_enabled") == Some(true);
        let has_rest = self.plan.rest_at.is_some();
        let waits = !self.is_late && (has_rest || self.all.iter().any(|x| !x.is_live));
        is_on && (has_rest || !self.plan.shared.is_empty()) && !waits
    }

    /// Where the top level's times are kept meanwhile.  (The snapshots stage has all of
    /// them mounted at once.)
    fn times(&self) -> String {
        let of = if self.is_late { self.of.uuid } else { "top" };
        format!("{RUN_DIR}/times.{of}")
    }

    /// The read-only subvolumes that hold a late one's place: nothing can be put there
    /// while they are.  BACK: those that aren't late ones, which get their own again.
    fn holders(&self, back: bool) -> Vec<String> {
        let subs = self.of.fs.arr_at(&["subvolumes"]).iter();
        let subs = subs.filter(|v| v.get_bool("readonly") == Some(true));
        let paths = subs.filter_map(|v| v.get_str("path"));
        let paths = paths.map(|p| p.trim_start_matches("<FS_TREE>/"));
        let holds = |p: &&str| self.its().any(|(_, x)| x.path != *p && is_in(x.path, p));
        // (`rest_read_only` is for those of the rest.)
        let is_rest = |p: &str| self.plan.rest.iter().any(|r| r == p);
        let is_late = |p: &str| is_rest(p) || self.its().any(|(_, x)| is_in(p, x.path));
        let mut out: Vec<String> = paths
            .filter(holds)
            .filter(|p| !(back && is_late(p)))
            .map(|p| format!("{}/{p}", self.top))
            .collect();
        if self.of.is_top_read_only() {
            out.push(self.top.to_string());
        }
        // (The top level first when writable, last when not.)
        if !back {
            out.reverse();
        }
        out
    }

    /// The step that gives the `holders` the flag RO.
    fn holders_ro(&self, ro: bool) -> Option<Cmd> {
        let mut args = self.holders(ro);
        if args.is_empty() {
            return None;
        }
        args.insert(0, ro.to_string());
        let why = if ro {
            "read-only again, as on the source: what holds a place of these snapshots"
        } else {
            "writable meanwhile: what holds a place of these snapshots"
        };
        Some(Cmd::script(EACH_RO, &args).why(why))
    }

    /// The steps that mount the top level.
    fn opening(&self) -> Vec<Cmd> {
        // autorewritten
        let [dir, mount] = self.of.mount();
        let mut steps = [
            dir,
            mount.why(format!(
                "btrfs {}: {} (noatime: reading them changes nothing)",
                self.of.uuid,
                if self.is_late {
                    self.of
                        .either("its shared snapshots", "its other subvolumes and snapshots")
                } else {
                    "its shared snapshots"
                }
            )),
        ];
        if !self.is_late {
            return [steps.to_vec(), vec![self.keep_times()]].concat();
        }
        self.mark.set(&mut steps, None, Kind::Opens);
        let mut off: Vec<Cmd> = self.holders_ro(false).into_iter().collect();
        self.mark.set(&mut off, None, Kind::Other);
        [steps.to_vec(), off].concat()
    }

    /// The step that keeps the top level's times, which the temporary names change.  (In
    /// the snapshots stage it comes once the list has given back those from before a
    /// stop.)
    fn keep_times(&self) -> Cmd {
        let mut step = [Cmd::new(&["touch", "-r", self.top, &self.times()])];
        if self.is_late {
            self.mark.set(&mut step, None, Kind::Other);
        }
        let [step] = step;
        step
    }

    fn closing(&self) -> Vec<Cmd> {
        let mut steps = vec![Cmd::new(&["touch", "-r", &self.times(), self.top])];
        if self.is_late {
            steps.extend(self.holders_ro(true));
        }
        steps.push(Cmd::new(&["umount", self.top]));
        self.mark.set(&mut steps, None, Kind::Other);
        steps
    }

    /// The step that makes sure of a subvolume wherever the system's start
    /// needs one, whatever the backup had of them.  (A subvolume in one of
    /// them can be made only while that isn't read-only.)
    fn ensure(&self) -> Option<Cmd> {
        // autorewritten
        let nested = self.plan.shared.iter().flat_map(|x| &x.children);
        let nested = nested.map(|c| (c.path.as_str(), c.new_id));
        let all = self.all.iter().map(|x| (x.path, x.new_id)).chain(nested);
        let needed: Vec<String> = all
            .filter_map(|(path, id)| {
                let line = self.plan.needed.get(path)?;
                Some([path.to_string(), id.to_string(), line.clone()])
            })
            .flatten()
            .collect();
        if needed.is_empty() {
            return None;
        }
        let mut args = Making::helper("ensure", self.top);
        args.extend(needed);
        Some(Cmd::new(&args).why("fstab mounts these without nofail or noauto: a subvolume is there, an empty one if the backup hasn't got it, or the system wouldn't start"))
    }

    /// The steps that make X read-only, if it was, and what is nested in it: a child (a
    /// slot's /etc) is made and filled in its slot first, and a child that is read-only
    /// itself comes before its slot.
    fn read_only(&self, x: &Making<'_>) -> Vec<Cmd> {
        // autorewritten
        let children = self.plan.get(x.path).into_iter().flat_map(|s| &s.children);
        let nested = children.rev().filter(|c| c.readonly).map(|c| &*c.path);
        let mut steps: Vec<Cmd> = nested
            .chain(x.readonly.then_some(x.path))
            .map(|path| {
                let at = format!("{}/{path}", self.top);
                let c = Cmd::new(&["btrfs", "property", "set", "-ts", &at, "ro", "true"]);
                if self.is_late {
                    x.if_whole(self.top, c)
                } else {
                    c
                }
            })
            .collect();
        self.mark
            .set(&mut steps, Some((x.path, None)), Kind::ReadOnly);
        steps
    }

    /// The steps that make the rest's subvolumes read-only again that were, whatever became
    /// of it, but only what is load's.  (A snapshot may have its place in one.)
    fn rest_read_only(&self) -> Vec<Cmd> {
        let subs = self.of.fs.arr_at(&["subvolumes"]);
        let is_read_only = |p: &&String| {
            let its = |v: &&Value| {
                v.get_str("path")
                    .map(|v| v.trim_start_matches("<FS_TREE>/"))
                    == Some(p.as_str())
            };
            subs.iter().find(its).and_then(|v| v.get_bool("readonly")) == Some(true)
        };
        let mut paths: Vec<&String> = self.plan.rest.iter().filter(is_read_only).collect();
        paths.sort_unstable();
        let mut out = Vec::new();
        for path in paths.into_iter().rev() {
            let at = format!("{}/{path}", self.top);
            let mut args = Making::helper("if-ours", self.top);
            args.extend([path, RUN].map(String::from));
            let set = ["btrfs", "property", "set", "-ts", &at, "ro", "true"];
            args.extend(set.map(String::from));
            let mut step = [Cmd::new(&args)];
            self.mark.set(&mut step, Some((path, None)), Kind::ReadOnly);
            out.extend(step);
        }
        out
    }

    /// The step that gives the files beside the Ith their names; a date of Timeshift's
    /// has one for all its parts, after the last.
    fn beside(&self, i: usize) -> Option<Cmd> {
        let x = &self.all[i];
        let names: Vec<&str> = beside(x.path).split_whitespace().collect();
        let is_same_date = |y: &&Making<'_>| x.date.is_some() && y.date == x.date;
        if names.is_empty() || self.all[i + 1..].iter().any(|y| is_same_date(&y)) {
            return None;
        }
        let mut args = x.step("beside", self.top);
        args.extend(self.all.iter().filter(is_same_date).flat_map(Making::part));
        args.extend(
            names
                .iter()
                .flat_map(|n| ["--beside", *n])
                .map(String::from),
        );
        let (why, of) = match x.date {
            // (Also where the last part failed: the backup may not have that.)
            Some(date) => (
                format!(
                    "Timeshift's {date}: once all of it is there, Timeshift lists it, and may delete it"
                ),
                None,
            ),
            None => (
                format!(
                    "{}: what is beside it has its name again, if an earlier try failed",
                    x.path
                ),
                Some((x.path, None)),
            ),
        };
        let mut step = [Cmd::new(&args).why(why)];
        self.mark.set(&mut step, of, Kind::Other);
        step.into_iter().next()
    }

    /// The steps C for the quota of the subvolume PATH, in the snapshot OF if it is one's,
    /// as the stage needs them.
    pub(super) fn quota_steps(&self, c: &mut [Cmd], of: Option<&str>, path: Option<&str>) {
        let late = of.and_then(|of| self.its().find(|(_, x)| self.is_late && x.path == of));
        for c in c.iter_mut().filter(|_| self.is_late) {
            *c = match (late, path) {
                (Some((_, x)), _) => x.if_whole(self.top, c.clone()),
                (None, Some(path)) => {
                    let mut args = vec![format!("{}/{path}", self.top), RUN.to_string()];
                    args.extend(c.argv.iter().cloned());
                    let why = c.why.take();
                    Cmd {
                        why,
                        ..Cmd::script(IF_THERE, &args)
                    }
                }
                (None, None) => continue,
            };
        }
        if self.is_late || of.is_some() {
            self.mark.set(c, of.map(|of| (of, None)), Kind::Quota);
        }
    }

    /// The step that makes one of them the default subvolume, if it was.
    fn set_default(&self) -> Option<Cmd> {
        let default = Some(default_subvolume(self.of.fs));
        let x = self.plan.shared.iter().find(|x| x.id == default)?;
        let at = format!("{}/{}", self.top, x.path);
        Some(Cmd::new(&["btrfs", "subvolume", "set-default", &at]))
    }

    /// The steps that see whether those that something goes by the ID of have
    /// it.  FSTAB: the restored one.
    fn id_checks(&self, fstab: &str) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for (_, x) in self.its().filter(|(_, x)| !x.in_place) {
            let Some((line, stops)) = self.plan.by_id.get(x.path) else {
                continue;
            };
            let mut args = Making::helper("id", self.top);
            args.extend([x.path.to_string(), x.id.to_string(), line.clone()]);
            args.extend(x.how());
            if *stops {
                args.extend(["--fstab".to_string(), fstab.to_string()]);
            }
            let mut step = [Cmd::new(&args).why(format!(
                "{}: whether it has the ID that {line} goes by",
                x.path
            ))];
            self.mark.set(&mut step, Some((x.path, None)), Kind::Id);
            out.extend(step);
        }
        out
    }
}

impl<'a> Builder<'a> {
    /// The read-only flags an earlier run set on the shared snapshots (and
    /// their children) it made, or on a part of a Timeshift snapshot that lacks
    /// another (`Snap::show_date`), taken off before the main restore: that sets
    /// the owner, mode and times of each snapshot's own directory (only what is
    /// in it is left out), which a read-only subvolume refuses (EROFS), and the
    /// snapshot's exact restore writes in it.  They are set again once each is
    /// made.  Nothing is there on a first run; this is for Try again and Go on after a reboot (audit
    /// meta-3).  The top level is mounted for it, and unmounted again
    /// whatever happens.
    pub(super) fn shared_ro_off(&mut self) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        let layout = self.layout;
        for fs in layout.arr(&["storage", "btrfs"]) {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            let Some(plan) = self.late_plan(uuid) else {
                continue;
            };
            let live = self.live_shared(fs, &plan);
            let is_held = |path: &String| {
                let has_record = plan.beside.get(path).is_some_and(|b| !b.is_empty());
                timeshift_name(path).is_some() && has_record && !live.contains(path)
            };
            // (The main restore writes nothing of what no mount showed.)
            let shared = plan.shared.iter().filter(|x| !x.in_row);
            let shared = shared.flat_map(|x| {
                let nested = x.children.iter().filter(|c| c.readonly);
                let may_be = x.readonly || is_held(&x.path);
                nested.map(|c| &c.path).chain(may_be.then_some(&x.path))
            });
            // (The boot stage sets those of the filled ones.)
            let filled = plan.filled.iter();
            let filled = filled.filter(|f| f.readonly || is_held(&f.path));
            let top = btrfs_top(uuid);
            let read_only: Vec<String> = shared
                .chain(filled.map(|f| &f.path))
                .map(|path| shell_quote(&format!("{top}/{path}")))
                .collect();
            if read_only.is_empty() {
                continue;
            }
            let Some(dev) = self.btrfs_dev(uuid, Some(fs)) else {
                continue;
            };
            let qt = shell_quote(&top);
            let script = format!(
                "mkdir -p {qt} && mount -t btrfs -o subvolid=5,noatime {} {qt} || exit; s=0; for d in {}; do if [ -d \"$d\" ] && [ \"$(stat -c %i \"$d\")\" = 256 ]; then btrfs property set -ts \"$d\" ro false || s=1; fi; done; umount {qt} || exit; exit $s",
                shell_quote(&dev),
                read_only.join(" ")
            );
            let script = Cmd::sh(&script, &mut out);
            out.push(
                script.why(format!(
                    "btrfs {uuid}: the read-only shared snapshots an earlier run made, writable for the restore again (none on a first run)"
                )),
            );
        }
        out
    }

    /// The plan of the btrfs UUID, if load makes or fills snapshots of it, or the backup has
    /// more of it than its mounts showed.
    fn late_plan(&self, uuid: &str) -> Option<Plan> {
        let plan = self.btrfs.get(uuid)?;
        let has_snapshots = !plan.shared.is_empty() || !plan.filled.is_empty();
        (has_snapshots || plan.rest_at.is_some()).then(|| plan.clone())
    }

    /// Those btrfs's.
    fn sharing(&self) -> Vec<Sharing<'a>> {
        let layout = self.layout;
        let all = layout.arr(&["storage", "btrfs"]).iter();
        all.filter_map(|fs| {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            let plan = self.late_plan(uuid)?;
            Some(Sharing {
                fs,
                uuid,
                dev: self.known_btrfs_dev(uuid, Some(fs))?,
                top: btrfs_top(uuid),
                live: self.live_shared(fs, &plan),
                plan,
            })
        })
        .collect()
    }

    /// Those of them that have something for the snapshots stage.
    fn sharing_late(&self) -> Vec<Sharing<'a>> {
        let mut all = self.sharing();
        all.retain(|of| of.plan.rest_at.is_some() || !of.late().is_empty());
        all
    }

    /// Whether some snapshots, or what no mount showed, only come back after boot.  (Also where this run has no --repo:
    /// boot needs none, and may be run by itself.)
    pub(super) fn has_late_snapshots(&self) -> bool {
        !self.sharing_late().is_empty()
    }

    /// What the system starts without, in the order in which it is restored: the rest of
    /// each btrfs, then each one's snapshots, with its UUID, their paths and their places in
    /// the backup.
    pub(super) fn late_snapshots(&self) -> Vec<Late> {
        let all = self.sharing_late();
        let mut out: Vec<Late> = all.iter().flat_map(Sharing::rest).collect();
        for of in all {
            out.extend(of.late().iter().map(|x| Late {
                fs: of.uuid.to_string(),
                name: Some(x.path.to_string()),
                at: Some(x.at.to_string()),
                ..Late::default()
            }));
        }
        out
    }

    /// The subvolumes of the btrfs UUID that the snapshots stage still fills in their
    /// places, so that the boot stage leaves them writable.
    pub(super) fn filled_late(&self, uuid: &str) -> Vec<String> {
        let mut all = self.sharing_late();
        all.retain(|of| of.uuid == uuid && self.opts.repo.is_some());
        let late = all.iter().flat_map(Sharing::late);
        let late = late.filter(|x| x.in_place).map(|x| x.path.to_string());
        late.chain(all.iter().flat_map(|of| of.plan.rest.clone()))
            .collect()
    }

    /// Where the restored tree shows the lists (load/state.rs).
    pub(super) fn list_files(&self) -> Vec<String> {
        let all = self.sharing_late().into_iter();
        let tops = all.filter_map(|of| of.plan.top_at);
        tops.flat_map(|top| [state::NAME, state::NEW].map(|name| format!("{top}{name}")))
            .collect()
    }

    /// The restore's exclusions for the lists: a backup of a system that wasn't finished
    /// has its own.
    pub(super) fn list_globs(&self) -> Vec<String> {
        let all = self.list_files().into_iter();
        all.map(|f| format!("!{}", glob_literal(&f))).collect()
    }

    /// The steps before the main restore that begin a list on each btrfs: from here on
    /// the live system there isn't complete.
    pub(super) fn lists_begin(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        for of in self.sharing_late() {
            let mut args = Making::helper("list-begin", &of.top);
            let records = of.records().into_iter();
            args.extend(records.flat_map(|file| ["--record".to_string(), file]));
            args.extend(of.plan.rest_at.iter().map(|_| "--rest".to_string()));
            let subs = of.plan.rest.iter().cloned();
            args.extend(subs.flat_map(|sub| ["--sub".to_string(), sub]));
            args.push(self.opts.snapshot.clone());
            args.extend(of.late().iter().map(|x| x.path.to_string()));
            out.extend(
                of.with_list(
                    Cmd::new(&args)
                        .why(format!(
                            "btrfs {}: a list of {} after boot, with what is in their places now",
                            of.uuid,
                            of.either(
                                "the snapshots that are made",
                                "the subvolumes and snapshots that are restored"
                            )
                        ))
                        .warns(),
                ),
            );
        }
        out
    }

    /// The steps that take its word back that the live system is complete, as boot begins.
    pub(super) fn lists_boot(&self) -> Vec<Cmd> {
        let all = self.sharing_late().into_iter();
        all.flat_map(|of| {
            let c = Cmd::new(&Making::helper("list-boot", &of.top));
            of.with_list(
                c.why("the list there: the system isn't complete until this stage has ended"),
            )
        })
        .collect()
    }

    /// Close's steps that delete the lists, once no snapshot is missing.
    pub(super) fn lists_end(&self) -> Vec<Cmd> {
        let step = |of: Sharing<'_>| {
            let ro = if of.is_top_read_only() { "ro" } else { "" };
            let mut args = [&*of.dev, &of.top, ro, RUN].map(String::from).to_vec();
            args.extend(Making::helper("list-end", &of.top));
            let mut c = Cmd::script(LIST_END, &args).why(of.either(
                "every snapshot is made, so the list of them goes (not run while one is missing)",
                "all subvolumes and snapshots are there, so the list of them goes (not run while one is missing)",
            ));
            c.late = Some(Late {
                fs: of.uuid.to_string(),
                ..Late::default()
            });
            c
        };
        self.sharing_late().into_iter().map(step).collect()
    }

    /// The step that makes the contents of the snapshot X exact from the backup.
    fn fill(&mut self, prefix: &[String], of: &Snapshots<'_>, x: &Making<'_>) -> Cmd {
        // autorewritten
        let restore = ["restore", "--numeric-id", "--exact"];
        self.note_restore_options(&restore.map(str::to_string));
        let (id, src) = snapshot_path(&self.opts.snapshot, x.at);
        let mut args = x.step("fill", of.top);
        if let Some(keep) = of.keep_free {
            args.extend(["--keep-free".to_string(), keep.to_string()]);
        }
        args.extend(["--from".into(), format!("{id}:{src}")]);
        let mut how = String::new();
        if let Some((at, sub)) = x.live {
            self.note_restore_options(&["--clone-from".to_string()]);
            let (_, at) = snapshot_path(&self.opts.snapshot, at);
            args.extend(["--clone-at".into(), at, "--clone-from".into(), sub.clone()]);
            how = format!(
                ", cloning the files that {sub} has, then read back, unless the archiver compares them itself"
            );
            // (A wrong source could be cloned: load/snapshots.rs `compares`.)
            // (And after boot, one that was changed since the restore.)
            args.push("--read-back".into());
        }
        args.extend(x.in_place.then(|| "--in-place".to_string()));
        let why = format!("{}: made exact from the backup's {}{how}", x.path, x.at);
        Self::by_archiver(args, prefix, why)
    }

    /// The step that restores the files beside X, one of SNAPSHOTS, under other names, but
    /// for those that are there.  (`beside` gives them theirs.)  The main restore left
    /// them out, if no mount showed them.  Or else, after a part of their Timeshift snapshot
    /// failed, Timeshift may have deleted them (`Snap::hide`).
    fn fetch(&self, prefix: &[String], of: &Snapshots<'_>, x: &Making<'_>) -> Option<Cmd> {
        let (top, files) = (of.top, of.plan.beside.get(x.path)?);
        if x.date.is_none() && !files.iter().any(|f| f.starts_with(toprow::DIR)) {
            return None;
        }
        let files = files.iter().filter_map(|f| f.rsplit_once('/'));
        let (dirs, names): (Vec<&str>, Vec<&str>) = files.unzip();
        let (id, dir) = snapshot_path(&self.opts.snapshot, dirs.first()?);
        let mut args = x.step("fetch", top);
        args.extend(["--from".into(), format!("{id}:{dir}")]);
        let names = names.iter().flat_map(|n| ["--beside", *n]);
        args.extend(names.map(String::from));
        let why = format!(
            "{}: the files beside it, under other names until it is there",
            x.path
        );
        Some(Self::by_archiver(args, prefix, why))
    }

    /// The steps that restore the files beside the Ith of SNAPSHOTS, which the system may
    /// start from, if the main restore left them out.  It starts without them, so a failure
    /// ends no stage.
    fn live_record(&self, prefix: &[String], of: &Snapshots<'_>, i: usize) -> Vec<Cmd> {
        let x = &of.all[i];
        let Some(fetch) = self.fetch(prefix, of, x) else {
            return Vec::new();
        };
        let mut steps: Vec<Cmd> = [fetch].into_iter().chain(of.beside(i)).collect();
        of.mark.set(&mut steps, Some((x.path, None)), Kind::Beside);
        steps
    }

    /// The step ARGS, which runs the archiver that PREFIX starts.
    fn by_archiver(mut args: Vec<String>, prefix: &[String], why: String) -> Cmd {
        args.push(RUN.to_string());
        let password = prefix.iter().rposition(|a| a == "--password-file");
        let password_at = password.map(|at| args.len() + at + 1);
        args.extend(prefix.iter().cloned());
        let mut step = Cmd::new(&args).why(why).archiver().warns();
        let strict = ("RUSTIC_STRICT_EXIT".to_string(), "true".to_string());
        step.env.push(strict);
        step.password_at = password_at;
        step
    }

    /// Each btrfs's snapshots that the live system needs, once the main restore is done.
    /// A shared one is made as a snapshot of
    /// its base in the top level, under a temporary name, with what is nested in
    /// it, then made exact from the backup (rustic-bko restore --exact), and only
    /// then put in its place, so that nothing takes one that isn't whole for a
    /// snapshot (load/snapshots.rs).  Then the read-only flags, the default
    /// subvolume if it's one, and quotas; and the mounts of those that have one.
    pub(super) fn shared_snapshots(&mut self, prefix: &[String], out: &mut Vec<Cmd>) {
        // autorewritten
        let layout = self.layout;
        for fs in layout.arr(&["storage", "btrfs"]) {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            let plan = self.late_plan(uuid);
            if plan.is_some_and(|p| !p.shared.is_empty() || !p.filled.is_empty()) {
                // (A problem where it has no device here.)
                self.btrfs_dev(uuid, Some(fs));
            }
        }
        for of in self.sharing() {
            let snapshots = Snapshots::of(&of, false);
            if snapshots.its().next().is_none() {
                continue;
            }
            out.extend(snapshots.opening());
            out.extend(self.fill_snapshots(prefix, &snapshots));
            out.extend(snapshots.closing());
            out.extend(self.late_mounts(&snapshots));
        }
    }

    /// The snapshots stage: what the system starts without, when that can start
    /// (docs/design/live-first.md, 3.2).  First what no mount of each btrfs showed
    /// (docs/design/unreached-subvolumes.md, 3.4), then its snapshots, made as in
    /// `shared_snapshots`.
    /// It may run alone, in a later session, and none of its steps ends it.  FORMAT: that
    /// stage's commands.
    pub(super) fn snapshots_stage(&mut self, format: &[Cmd]) -> Vec<Cmd> {
        let all = self.sharing_late();
        let has_rest = all.iter().any(|of| of.plan.rest_at.is_some());
        let opts = self.opts;
        let Some(repo) = opts.repo.as_ref().filter(|_| !all.is_empty()) else {
            return Vec::new();
        };
        if !opts.json && opts.password_file.is_none() {
            let what = if has_rest {
                "subvolumes and snapshots that are restored"
            } else {
                "snapshots that are made"
            };
            self.notes.push(format!("no --password-file: unless a variable gives it the repository's password, the archiver asks for it again after the boot stage, for the btrfs {what} then"));
        }
        let (archiver, repo_env) = self.archiver_args(repo);
        let prefix = self.restore_prefix(&archiver);
        let all: Vec<_> = { all.iter() }
            .map(|of| Snapshots {
                keep_free: self.keeps_free(of.fs, format),
                ..Snapshots::of(of, true)
            })
            .collect();
        let mut out: Vec<Cmd> = all.iter().flat_map(Snapshots::opening).collect();
        let mut args = Making::helper("list-booted", all[0].top);
        args.extend(all[1..].iter().map(|s| s.top.to_string()));
        let mut ready = self.profile_steps();
        self.check_archiver(&mut ready);
        ready.insert(0, Cmd::new(&args).why(if has_rest {
            "the system can start: the lists say so, also after a restart; only what the steps below bring back is still to come"
        } else {
            "the system can start: the lists say so, also after a restart; only the snapshots are still to be made"
        }));
        for_all(&mut ready);
        out.extend(ready);
        out.extend(all.iter().map(Snapshots::keep_times));
        for snapshots in &all {
            out.extend(self.restore_rest(&prefix, snapshots));
        }
        for snapshots in &all {
            out.extend(self.fill_snapshots(&prefix, snapshots));
            out.extend(snapshots.closing());
        }
        with_repo_env(out, &repo_env, repo)
    }

    /// The step that restores what no mount showed of the btrfs of SNAPSHOTS, in one run, and
    /// the one that keeps the top level's times after that.
    fn restore_rest(&mut self, prefix: &[String], snapshots: &Snapshots<'_>) -> Vec<Cmd> {
        let Snapshots { of, top, plan, .. } = snapshots;
        let Some(at) = &plan.rest_at else {
            return Vec::new();
        };
        // DECISION(rest-after-boot): a subvolume that no mount showed when the backup was made and
        // that isn't restored as a snapshot comes back after boot, also if fstab names it; until
        // then it is empty. Alternative: restore it before boot, where its failure stops the
        // restore. User, 2027-01-01.
        let restore = [
            "restore",
            "--numeric-id",
            "--target-metadata",
            "--verify-existing",
            "--glob-file",
        ];
        self.note_restore_options(&restore.map(str::to_string));
        let mut args = Making::helper("rest", top);
        args.extend(
            plan.rest
                .iter()
                .flat_map(|p| ["--sub".to_string(), p.clone()]),
        );
        // (Also those that aren't made: the archiver would make a directory of each.)
        let all = of.fs.arr_at(&["subvolumes"]).iter();
        let all = all.filter_map(|v| v.get_str("path"));
        let all = all.map(|p| p.trim_start_matches("<FS_TREE>/"));
        let others = all.filter(|p| !plan.rest.iter().any(|r| r == p));
        args.extend(others.flat_map(|p| ["--leave", p]).map(String::from));
        if let Some(keep) = snapshots.keep_free {
            args.extend(["--keep-free".to_string(), keep.to_string()]);
        }
        let (id, src) = snapshot_path(&self.opts.snapshot, at);
        args.extend(["--from".into(), format!("{id}:{src}")]);
        let and = if plan.rest.is_empty() {
            String::new()
        } else {
            format!(" and the subvolumes {}", plan.rest.join(", "))
        };
        let why = format!(
            "btrfs {}: what no mount showed when the backup was made: the top level's own files{and}, restored over what is there, and never with --exact or --delete",
            of.uuid
        );
        let mut steps = vec![Self::by_archiver(args, prefix, why)];
        snapshots.mark.set(&mut steps, None, Kind::Rest);
        for late in steps.iter_mut().filter_map(|c| c.late.as_mut()) {
            late.rest = of.rest();
        }
        // (If it failed, it has put the old ones back itself.)
        steps.push(snapshots.keep_times());
        steps
    }

    /// The steps that make and fill SNAPSHOTS, with their top level mounted.
    fn fill_snapshots(&mut self, prefix: &[String], snapshots: &Snapshots<'_>) -> Vec<Cmd> {
        // autorewritten
        let Snapshots {
            of,
            top,
            plan,
            is_late,
            all,
            mark,
            ..
        } = snapshots;
        let mut out = Vec::new();
        if *is_late {
            // (Again, if they failed in the restore stage.)
            let live = all.iter().enumerate().filter(|(_, x)| x.is_live);
            out.extend(live.flat_map(|(i, _)| self.live_record(prefix, snapshots, i)));
        }
        for (i, x) in snapshots.its() {
            let mut steps = Vec::new();
            if let Some(shared) = plan.get(x.path) {
                self.shared_snapshot(top, plan, x, shared, &mut steps);
            }
            steps.push(self.fill(prefix, snapshots, x));
            if *is_late {
                steps.extend(self.fetch(prefix, snapshots, x));
            }
            // (A part of a Timeshift snapshot is read-only from then on.)
            if !x.in_place || x.date.is_some() {
                steps.push(x.place(top));
            }
            mark.makes(&mut steps, x, &x.aside(top, all, i));
            out.extend(steps);
            if *is_late {
                // Each at once: the system may be used before the next is made.  But one
                // that another is put in waits for that.
                let waits = |y: &Making<'_>| all[i + 1..].iter().any(|z| is_in(z.path, y.path));
                let held = all[..=i]
                    .iter()
                    .filter(|y| is_in(x.path, y.path) && !y.is_live);
                out.extend(
                    held.filter(|y| !waits(y))
                        .flat_map(|y| snapshots.read_only(y)),
                );
                out.extend(snapshots.beside(i));
            } else {
                out.extend(self.live_record(prefix, snapshots, i));
            }
        }
        if *is_late {
            out.extend(snapshots.rest_read_only());
        } else {
            out.extend(snapshots.ensure());
        }
        let quota = snapshots.has_quota();
        if quota {
            let mut sync = [Cmd::new(&["btrfs", "subvolume", "sync", top])
                .why("what was deleted is gone before quotas are on (no qgroups for it)")];
            mark.set(&mut sync, None, Kind::Other);
            out.extend(sync);
        }
        if !is_late {
            out.extend(snapshots.its().flat_map(|(_, x)| snapshots.read_only(x)));
            out.extend(snapshots.set_default());
        }
        if quota {
            self.btrfs_quota(of.fs, top, plan, Some(snapshots), &mut out);
        }
        out.extend(snapshots.id_checks(&self.fstab()));
        out
    }

    /// The steps that mount those of SNAPSHOTS that the source had mounted,
    /// now that they are made.
    fn late_mounts(&self, snapshots: &Snapshots<'_>) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        let plan = snapshots.plan;
        for (_, x) in snapshots.its().filter(|(_, x)| x.is_mounted) {
            let Some(x) = plan.get(x.path) else { continue };
            let dir = format!("{}{}", self.opts.target, x.backup);
            let mut later = self.mounted_later.iter();
            let Some((_, mount)) = later.find(|(d, _)| *d == dir) else {
                continue;
            };
            let mut args = vec![dir, RUN.to_string()];
            args.extend(mount.argv.iter().cloned());
            let mut step = [Cmd::script(MOUNT_ONCE, &args).why(format!(
                "{}: mounted where the source had it, now that it is made",
                x.path
            ))];
            let its = Some((x.path.as_str(), Some(x.backup.as_str())));
            snapshots.mark.set(&mut step, its, Kind::Mounts);
            out.extend(step);
        }
        out
    }

    /// The steps that make the snapshot X, SHARED of PLAN, under its temporary
    /// name, and what is nested in it.
    fn shared_snapshot(
        &self,
        top: &str,
        plan: &Plan,
        x: &Making<'_>,
        shared: &Shared,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let ids = |src: Option<u64>, id: u64| match src {
            Some(src) if src == id => format!("ID {id}, as on the source"),
            Some(src) => format!("ID {id}; {src} on the source"),
            None => format!("ID {id}"),
        };
        let new_id = |id: u64| ["--new-id".to_string(), id.to_string()];
        let base = |path: String| ["--base".to_string(), path];
        let bases = plan.bases(shared);
        let mut args = x.step("make", top);
        args.extend(new_id(x.new_id));
        args.extend(x.is_by_id.then(|| "--by-id".to_string()));
        args.extend(bases.iter().cloned().flat_map(base));
        out.push(Cmd::new(&args).why(format!(
            "{}: a snapshot of {} ({}), under a temporary name until it is made exact",
            x.path,
            shared.base,
            ids(shared.id, x.new_id)
        )));
        // Its children (each slot's /etc on transactional-update): made in it
        // before its restore, which fills them too.
        for c in &shared.children {
            let mut args = Making::helper("nest", top);
            args.extend([x.path.to_string(), x.id.to_string(), c.rest.clone()]);
            args.extend(x.how());
            args.extend(new_id(c.new_id));
            let mut how = "made empty".to_string();
            if let Some(b) = &c.base {
                let nested = bases.iter().map(|b| format!("{b}/{}", c.rest));
                args.extend(nested.skip_while(|n| n != b).flat_map(base));
                how = format!("a snapshot of {b}");
            }
            let why = format!(
                "{}: nested in it before the restore ({how}, {})",
                c.path,
                ids(c.id, c.new_id)
            );
            out.push(Cmd::new(&args).why(why).warns());
        }
    }

    /// The subvolumes of the btrfs FS that the system may start next or go back to
    /// (`transactional::started_slots`), its default subvolume among them, and those
    /// that it can't start without: NEEDED (`Plan::needed`).
    pub(super) fn started(
        &self,
        fs: &Value,
        needed: &BTreeMap<String, String>,
    ) -> BTreeSet<String> {
        let mut started = crate::load::transactional::started_slots(&self.layout.v);
        let default = Some(default_subvolume(fs));
        let mut subs = fs.arr_at(&["subvolumes"]).iter();
        let path = subs.find(|v| v.get_u64("id") == default);
        let path = path.and_then(|v| v.get_str("path"));
        started.extend(path.map(|p| p.trim_start_matches("<FS_TREE>/").to_string()));
        // DECISION(fstab-snapshot-is-live): a snapshot that fstab mounts without nofail or noauto
        // is part of the live system wherever that is, below /mnt too. Alternative: not below /mnt
        // or /media. User, 2026-12-26.
        started.extend(needed.keys().cloned());
        started
    }

    /// Of PLAN's snapshots, of the btrfs FS, those that are the live system's
    /// (docs/design/btrfs-snapshots.md, "What is live, and what may fail"): the
    /// default subvolume and what the boot loader's default entry starts; a
    /// transactional system's slots, but for old ones; one that fstab mounts without
    /// `nofail` or `noauto`, or that has such a one nested in it; one that may be
    /// mounted as a part of the system; and a writable copy that no tool for
    /// snapshots made.
    pub(crate) fn live_shared(&self, fs: &Value, plan: &Plan) -> BTreeSet<String> {
        // autorewritten
        let started = self.started(fs, &plan.needed);
        let shared = plan.shared.iter();
        let shared = shared.filter(|x| is_live(&started, &x.path, x.readonly || x.in_row));
        let filled = plan.filled.iter();
        let filled = filled.filter(|f| f.is_part || started.contains(&f.path));
        shared
            .map(|x| x.path.clone())
            .chain(filled.map(|f| f.path.clone()))
            .collect()
    }
}
