//! btrfs snapshots that share data with their origin, filled one from the
//! other so that they share it again.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::Cmd;
use crate::json::Value;
use crate::load::late::{EXIT_NOT_THERE, Kind, Late, NOT_THERE, STATE};
use crate::load::shared::{Plan, Shared, beside, is_live};
use crate::load::shtools::RUN;
use crate::load::{RUN_DIR, shell_quote, snapshots};
use std::collections::{BTreeMap, BTreeSet};

/// Whether the subvolume P is the subvolume PATH, or below it.
fn is_in(p: &str, path: &str) -> bool {
    let rest = p.strip_prefix(path);
    rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// A snapshot that the restore stage makes, or fills in its place.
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
            readonly: false, // (The boot stage's.)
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
        args.extend(self.temporary());
        args
    }

    /// What the step has to know of the temporary name.
    fn temporary(&self) -> Vec<String> {
        if self.prefix == snapshots::UNFINISHED {
            return Vec::new();
        }
        ["--unfinished", self.prefix].map(String::from).to_vec()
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
        if crate::load::shared::timeshift_name(self.path).is_some() {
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
                is_live: path.is_some_and(|p| self.live.contains(p)),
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

/// The snapshots of a btrfs that the restore stage fills, or makes too.
struct Snapshots<'a> {
    /// Its entry in the dump's storage.btrfs, and its UUID.
    fs: &'a Value,
    uuid: &'a str,
    /// Where its top level is mounted.
    top: &'a str,
    plan: &'a Plan,
    /// In the order they are filled: the live system's, then the others.  Of each
    /// group first the mounted ones that keep their place (`Plan::filled`), which
    /// others may be made from, then the shared ones, in the plan's order.
    all: Vec<Making<'a>>,
    mark: LateMarks<'a>,
}

impl<'a> Snapshots<'a> {
    fn of(
        fs: &'a Value,
        uuid: &'a str,
        top: &'a str,
        plan: &'a Plan,
        live: BTreeSet<String>,
    ) -> Self {
        // autorewritten
        let filled = plan.filled.iter().map(Making::of_filled);
        let all = filled.chain(plan.shared.iter().map(Making::of_shared));
        let all = all.map(|x| Making {
            is_live: live.contains(x.path),
            is_by_id: plan.by_id.contains_key(x.path),
            prefix: &plan.unfinished,
            ..x
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|x| !x.is_live);
        Self {
            fs,
            uuid,
            top,
            plan,
            all,
            mark: LateMarks {
                fs: uuid,
                live,
                plan,
            },
        }
    }

    /// The steps that mount the top level, from DEV.
    fn opening(&self, dev: &str, times: &str) -> Vec<Cmd> {
        // autorewritten
        let (uuid, top) = (self.uuid, self.top);
        let mount = ["mount", "-t", "btrfs", "-o", "subvolid=5,noatime", dev, top];
        vec![
            Cmd::new(&["mkdir", "-p", top]),
            Cmd::new(&mount).why(format!(
                "btrfs {uuid}: its shared snapshots (noatime: reading them changes nothing)"
            )),
            // (The temporary names change its times.)
            Cmd::new(&["touch", "-r", top, times]),
        ]
    }

    fn closing(&self, times: &str) -> Vec<Cmd> {
        let mut steps = [
            Cmd::new(&["touch", "-r", times, self.top]),
            Cmd::new(&["umount", self.top]),
        ];
        self.mark.set(&mut steps, None, Kind::Other);
        steps.to_vec()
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

    /// The steps that make read-only what was, last: a child (a slot's /etc) is
    /// made and filled in its slot first, and a child that is read-only
    /// itself comes before its slot.
    fn read_only(&self) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for x in &self.plan.shared {
            let nested = x.children.iter().rev().filter(|c| c.readonly);
            let its = nested.map(|c| &c.path).chain(x.readonly.then_some(&x.path));
            let mut steps: Vec<Cmd> = its
                .map(|path| {
                    let at = format!("{}/{path}", self.top);
                    Cmd::new(&["btrfs", "property", "set", "-ts", &at, "ro", "true"])
                })
                .collect();
            let of = Some((x.path.as_str(), None));
            self.mark.set(&mut steps, of, Kind::ReadOnly);
            out.extend(steps);
        }
        out
    }

    /// The step that makes one of them the default subvolume, if it was.
    fn set_default(&self) -> Option<Cmd> {
        let default = Some(default_subvolume(self.fs));
        let x = self.plan.shared.iter().find(|x| x.id == default)?;
        let at = format!("{}/{}", self.top, x.path);
        Some(Cmd::new(&["btrfs", "subvolume", "set-default", &at]))
    }

    /// The steps that see whether those that something goes by the ID of have
    /// it.  FSTAB: the restored one.
    fn id_checks(&self, fstab: &str) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for x in self.all.iter().filter(|x| !x.in_place) {
            let Some((line, stops)) = self.plan.by_id.get(x.path) else {
                continue;
            };
            let mut args = Making::helper("id", self.top);
            args.extend([x.path.to_string(), x.id.to_string(), line.clone()]);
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

impl Builder<'_> {
    /// The read-only flags an earlier attempt of this stage set on the
    /// shared snapshots (and their children) it made, taken off before the
    /// main restore: that sets the owner, mode and times of each snapshot's
    /// own directory (only what is in it is left out), which a read-only
    /// subvolume refuses (EROFS), and the snapshot's exact restore writes in
    /// it.  The stage sets them again at its end.  Nothing is there on a
    /// first run; this is for Try again and Go on after a reboot (audit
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
            let shared = plan.shared.iter().flat_map(|x| {
                let nested = x.children.iter().filter(|c| c.readonly);
                nested.map(|c| &c.path).chain(x.readonly.then_some(&x.path))
            });
            // (The boot stage sets those of the filled ones.)
            let filled = plan.filled.iter().filter(|f| f.readonly);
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
                    "btrfs {uuid}: the read-only shared snapshots an earlier attempt of this stage made, writable for the restore again (none on a first run)"
                )),
            );
        }
        out
    }

    /// The plan of the btrfs UUID, if the restore stage makes or fills
    /// snapshots of it.
    fn late_plan(&self, uuid: &str) -> Option<Plan> {
        let plan = self.btrfs.get(uuid)?;
        (!plan.shared.is_empty() || !plan.filled.is_empty()).then(|| plan.clone())
    }

    /// Each btrfs's snapshots that the system starts without: its UUID, their paths and
    /// their places in the restored tree.
    pub(super) fn late_snapshots(&mut self) -> Vec<Late> {
        let layout = self.layout;
        let mut out = Vec::new();
        for fs in layout.arr(&["storage", "btrfs"]) {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            let Some(plan) = self.late_plan(uuid) else {
                continue;
            };
            if self.btrfs_dev(uuid, Some(fs)).is_none() {
                continue;
            }
            let all = Snapshots::of(fs, uuid, "", &plan, self.live_shared(fs, &plan)).all;
            let late = all.iter().filter(|x| !x.is_live).map(|x| Late {
                fs: uuid.to_string(),
                name: Some(x.path.to_string()),
                at: Some(x.at.to_string()),
                ..Late::default()
            });
            out.extend(late);
        }
        out
    }

    /// The step that makes the contents of the snapshot X exact from the backup.
    fn fill(&mut self, prefix: &[String], top: &str, x: &Making<'_>) -> Cmd {
        // autorewritten
        let restore = ["restore", "--numeric-id", "--exact"];
        self.note_restore_options(&restore.map(str::to_string));
        let (id, src) = snapshot_path(&self.opts.snapshot, x.at);
        let mut args = x.step("fill", top);
        args.extend(["--from".into(), format!("{id}:{src}")]);
        let mut how = String::new();
        if let Some((at, sub)) = x.live {
            self.note_restore_options(&["--clone-from".to_string()]);
            let (_, at) = snapshot_path(&self.opts.snapshot, at);
            args.extend(["--clone-at".into(), at, "--clone-from".into(), sub.clone()]);
            how = format!(", cloning the files that {sub} has");
            // (A wrong source could be cloned: load/snapshots.rs `compares`.)
            if x.is_mounted || x.is_live {
                args.push("--read-back".into());
                how += ", then read back, unless the archiver compares them itself";
            }
        }
        args.extend(x.in_place.then(|| "--in-place".to_string()));
        args.push(RUN.to_string());
        let password = prefix.iter().rposition(|a| a == "--password-file");
        let password_at = password.map(|at| args.len() + at + 1);
        args.extend(prefix.iter().cloned());
        let why = format!("{}: made exact from the backup's {}{how}", x.path, x.at);
        let mut step = Cmd::new(&args).why(why).archiver().warns();
        let strict = ("RUSTIC_STRICT_EXIT".to_string(), "true".to_string());
        step.env.push(strict);
        step.password_at = password_at;
        step
    }

    /// Each btrfs's snapshots, once the main restore is done, the live system's first
    /// (`Snapshots::all`).  A shared one is made as a snapshot of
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
            let Some(plan) = self.late_plan(uuid) else {
                continue;
            };
            let Some(dev) = self.btrfs_dev(uuid, Some(fs)) else {
                continue;
            };
            let top = btrfs_top(uuid);
            let snapshots = Snapshots::of(fs, uuid, &top, &plan, self.live_shared(fs, &plan));
            let times = format!("{RUN_DIR}/times.top");
            let mut opening = snapshots.opening(&dev, &times);
            let mut steps = self.fill_snapshots(prefix, &snapshots);
            steps.extend(snapshots.closing(&times));
            // Only where nothing the system needs waits for it does the stage
            // go on without the top level.
            if steps.iter().all(Cmd::is_late) {
                snapshots.mark.set(&mut opening, None, Kind::Opens);
            }
            out.extend(opening);
            out.extend(steps);
            out.extend(self.late_mounts(&snapshots));
        }
    }

    /// The steps that make and fill SNAPSHOTS, with their top level mounted.
    fn fill_snapshots(&mut self, prefix: &[String], snapshots: &Snapshots<'_>) -> Vec<Cmd> {
        // autorewritten
        let Snapshots {
            fs,
            top,
            plan,
            all,
            mark,
            ..
        } = snapshots;
        let mut out = Vec::new();
        for (i, x) in all.iter().enumerate() {
            let mut steps = Vec::new();
            if let Some(shared) = plan.get(x.path) {
                self.shared_snapshot(top, plan, x, shared, &mut steps);
            }
            steps.push(self.fill(prefix, top, x));
            if !x.in_place {
                let why = format!("{}: whole, so in its place", x.path);
                steps.push(Cmd::new(&x.step("place", top)).why(why));
            }
            mark.makes(&mut steps, x, &x.aside(top, all, i));
            out.extend(steps);
        }
        out.extend(snapshots.ensure());
        // (With no shared one, format's quotas are on.)
        let quota = fs.get_bool("quota_enabled") == Some(true) && !plan.shared.is_empty();
        if quota {
            let mut sync = [Cmd::new(&["btrfs", "subvolume", "sync", top])
                .why("what was deleted is gone before quotas are on (no qgroups for it)")];
            mark.set(&mut sync, None, Kind::Other);
            out.extend(sync);
        }
        out.extend(snapshots.read_only());
        out.extend(snapshots.set_default());
        if quota {
            self.btrfs_quota(fs, top, plan, Some(mark), &mut out);
        }
        out.extend(snapshots.id_checks(&self.fstab()));
        out
    }

    /// The steps that mount those of SNAPSHOTS that the source had mounted,
    /// now that they are made.
    fn late_mounts(&self, snapshots: &Snapshots<'_>) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for x in snapshots.plan.shared.iter().filter(|x| x.mounted) {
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
            args.extend(x.temporary());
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
        let shared = shared.filter(|x| is_live(&started, &x.path, x.readonly));
        let filled = plan.filled.iter();
        let filled = filled.filter(|f| f.is_part || started.contains(&f.path));
        shared
            .map(|x| x.path.clone())
            .chain(filled.map(|f| f.path.clone()))
            .collect()
    }
}
