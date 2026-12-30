//! btrfs snapshots that share data with their origin, filled one from the
//! other so that they share it again.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::Cmd;
use super::names::s;
use crate::json::Value;
use crate::load::late::{EXIT_NOT_THERE, Kind, Late, NOT_THERE, STATE};
use crate::load::shtools::RUN;
use crate::load::{RUN_DIR, shell_quote, snapshots};
use std::collections::BTreeSet;

/// Whether the subvolume PATH, which isn't mounted, is the live system's: what it
/// may start, STARTED, or has something of that nested in it; or a writable copy
/// that no tool for snapshots made.
fn is_live(started: &BTreeSet<String>, path: &str, readonly: bool) -> bool {
    use crate::load::shared::{is_snappers, timeshift_name};
    let is_old = readonly || is_snappers(path) || timeshift_name(path).is_some();
    !is_old || started.iter().any(|s| is_in(s, path))
}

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

    fn of_shared(x: &'a crate::load::shared::Shared) -> Self {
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
        let mut args = self.step("aside", top);
        args.extend(["--new-id".to_string(), self.new_id.to_string()]);
        args.extend(self.is_by_id.then(|| "--by-id".to_string()));
        let stays = self.is_mounted || self.is_live || self.is_by_id;
        args.extend(stays.then(|| "--stays".to_string()));
        args.extend(self.readonly.then(|| "--ro".to_string()));
        for f in beside(self.path).split_whitespace() {
            args.extend(["--beside".to_string(), f.to_string()]);
        }
        let dir = |p: &'a str| p.rsplit_once('/').map(|(d, _)| d);
        let has_name = crate::load::shared::timeshift_name(self.path).is_some();
        for (j, x) in all.iter().enumerate().filter(|(j, _)| has_name && *j != i) {
            if dir(x.path) == dir(self.path) {
                let when = if j > i { "--later" } else { "--sibling" };
                args.extend([when.to_string(), x.path.to_string()]);
            }
        }
        Cmd::new(&args)
    }
}

/// The files beside the snapshot PATH that tell the tool that made it that it is
/// there.
pub(super) fn beside(path: &str) -> &'static str {
    if crate::load::shared::is_snappers(path) {
        "info.xml grub-snapshot.cfg"
    } else if crate::load::shared::timeshift_name(path).is_some() {
        "info.json"
    } else {
        ""
    }
}

/// The ID of the default subvolume of FS, an entry of `storage.btrfs`.
pub(super) fn default_subvolume(fs: &Value) -> u64 {
    fs.at(&["default_subvolume", "id"])
        .and_then(Value::as_u64)
        .unwrap_or(5)
}

/// Marks the steps of a btrfs's snapshots (`Cmd::late`), those of PLAN; LIVE
/// (`Builder::live_shared`) are the live system's.
pub(super) struct LateMarks<'a> {
    fs: &'a str,
    live: BTreeSet<String>,
    plan: &'a crate::load::shared::Plan,
}

impl LateMarks<'_> {
    /// CMDS, which do KIND, are OF's: a snapshot's path and its place in the
    /// restored tree, or all the snapshots'.
    pub(super) fn set(&self, cmds: &mut [Cmd], of: Option<(&str, Option<&str>)>, kind: Kind) {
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
    fn makes(&self, cmds: &mut [Cmd], x: &Making<'_>, undo: Cmd) {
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
        let undo = Some(Box::new(undo));
        for l in cmds.iter_mut().filter_map(|c| c.late.as_mut()) {
            l.mounted = x.is_mounted;
            l.ids = (x.id, x.new_id);
            l.is_by_id = x.is_by_id;
            l.bases = self
                .plan
                .get(x.path)
                .map_or(Vec::new(), |s| self.plan.bases(s));
            l.clones = x.live.map(|(_, sub)| sub.clone());
            l.beside = self.plan.beside.get(x.path).cloned().unwrap_or_default();
            let top_at = self.plan.top_at.iter();
            let its = top_at.map(|t| format!("{t}{}", snapshots::unfinished(x.prefix, x.id)));
            l.kept_at = { its }.next();
            l.undo.clone_from(&undo);
        }
    }
}

/// A mount, but where something is mounted already (an earlier attempt's).
const MOUNT_ONCE: &str = r#"dir=$1; shift 2; mountpoint -q "$dir" || "$@""#;

/// The snapshot `--snapshot` names, and `path` (a path of the restored
/// tree) as a path in it: below its own `ID:PATH`'s PATH, if it has one
/// (a backup of a source mounted elsewhere, /mnt/src).
pub(super) fn snapshot_path(snapshot: &str, path: &str) -> (String, String) {
    match snapshot.split_once(':') {
        Some((id, sub)) if !sub.trim_end_matches('/').is_empty() => {
            let sub = sub.trim_end_matches('/');
            (
                id.to_string(),
                if path == "/" {
                    sub.to_string()
                } else {
                    format!("{sub}{path}")
                },
            )
        }
        Some((id, _)) => (id.to_string(), path.to_string()),
        None => (snapshot.to_string(), path.to_string()),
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
        let mut out = Vec::new();
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let Some(plan) = self
                .btrfs
                .get(&uuid)
                .cloned()
                .filter(|p| !p.shared.is_empty() || !p.filled.is_empty())
            else {
                continue;
            };
            let top = btrfs_top(&uuid);
            // (The boot stage sets those of the filled ones.)
            let filled = plan.filled.iter().filter(|f| f.readonly);
            let ro: Vec<String> = plan
                .shared
                .iter()
                .flat_map(|x| {
                    x.children
                        .iter()
                        .filter(|c| c.readonly)
                        .map(|c| c.path.clone())
                        .chain(x.readonly.then(|| x.path.clone()))
                })
                .chain(filled.map(|f| f.path.clone()))
                .map(|p| shell_quote(&format!("{top}/{p}")))
                .collect();
            if ro.is_empty() {
                continue;
            }
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let qt = shell_quote(&top);
            let script = format!(
                "mkdir -p {qt} && mount -t btrfs -o subvolid=5,noatime {} {qt} || exit; s=0; for d in {}; do if [ -d \"$d\" ] && [ \"$(stat -c %i \"$d\")\" = 256 ]; then btrfs property set -ts \"$d\" ro false || s=1; fi; done; umount {qt} || exit; exit $s",
                shell_quote(&dev),
                ro.join(" ")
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

    /// The step that makes the contents of the snapshot X exact from the backup.
    fn fill(&mut self, prefix: &[String], top: &str, x: &Making<'_>) -> Cmd {
        let restore = ["restore", "--numeric-id", "--exact"];
        self.note_restore_options(&restore.map(str::to_string));
        let (id, src) = snapshot_path(&self.opts.snapshot, x.at);
        let mut args = x.step("fill", top);
        args.extend(["--from".into(), format!("{id}:{src}")]);
        let mut from = String::new();
        if let Some((at, sub)) = x.live {
            self.note_restore_options(&["--clone-from".to_string()]);
            let at = snapshot_path(&self.opts.snapshot, at).1;
            args.extend(["--clone-at".into(), at, "--clone-from".into(), sub.clone()]);
            from = format!(", cloning the files that {sub} has");
            // (A wrong source could be cloned: load/snapshots.rs `compares`.)
            if x.is_mounted || x.is_live {
                args.push("--read-back".into());
                from += ", then read back, unless the archiver compares them itself";
            }
        }
        args.extend(x.in_place.then(|| "--in-place".to_string()));
        args.push(RUN.to_string());
        args.extend(prefix.iter().cloned());
        let mut c = Cmd::new(&args)
            .why(format!(
                "{}: made exact from the backup's {}{from}",
                x.path, x.at
            ))
            .archiver()
            .warns();
        let strict = ("RUSTIC_STRICT_EXIT".to_string(), "true".to_string());
        c.env.push(strict);
        c
    }

    /// Each btrfs's snapshots, once the main restore is done: the mounted ones that
    /// keep their place (`Plan::filled`), which others may be made from, then the
    /// shared ones, in the source's order.  A shared one is made as a snapshot of
    /// its base in the top level, under a temporary name, with what is nested in
    /// it, then made exact from the backup (rustic-bko restore --exact), and only
    /// then put in its place, so that nothing takes one that isn't whole for a
    /// snapshot (load/snapshots.rs).  Then the read-only flags, the default
    /// subvolume if it's one, and quotas; and the mounts of those that have one.
    pub(super) fn shared_snapshots(&mut self, prefix: &[String], out: &mut Vec<Cmd>) {
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let Some(plan) = self
                .btrfs
                .get(&uuid)
                .cloned()
                .filter(|p| !p.shared.is_empty() || !p.filled.is_empty())
            else {
                continue;
            };
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let top = btrfs_top(&uuid);
            let mark = LateMarks {
                fs: &uuid,
                live: self.live_shared(&fs, &plan),
                plan: &plan,
            };
            let first = out.len();
            out.push(Cmd::new(&["mkdir", "-p", &top]));
            out.push(
                Cmd::new(&[
                    "mount",
                    "-t",
                    "btrfs",
                    "-o",
                    "subvolid=5,noatime",
                    &dev,
                    &top,
                ])
                .why(format!(
                    "btrfs {uuid}: its shared snapshots (noatime: reading them changes nothing)"
                )),
            );
            // (The temporary names change its times.)
            let times = format!("{RUN_DIR}/times.top");
            out.push(Cmd::new(&["touch", "-r", &top, &times]));
            let opening = first..out.len();
            let all = plan.filled.iter().map(Making::of_filled);
            let all = all.chain(plan.shared.iter().map(Making::of_shared));
            let all: Vec<Making<'_>> = all
                .map(|x| Making {
                    is_live: mark.live.contains(x.path),
                    is_by_id: plan.by_id.contains_key(x.path),
                    prefix: &plan.unfinished,
                    ..x
                })
                .collect();
            for (i, x) in all.iter().enumerate() {
                let from = out.len();
                if let Some(shared) = plan.get(x.path) {
                    self.shared_snapshot(&top, &plan, x, shared, out);
                }
                out.push(self.fill(prefix, &top, x));
                if !x.in_place {
                    out.push(
                        Cmd::new(&x.step("place", &top))
                            .why(format!("{}: whole, so in its place", x.path)),
                    );
                }
                let undo = x.aside(&top, &all, i);
                mark.makes(&mut out[from..], x, undo);
            }
            // Whatever the backup had of them, the system starts.  (A subvolume in one
            // of them can be made only while that isn't read-only.)
            let kids = plan.shared.iter().flat_map(|x| &x.children);
            let its = all.iter().map(|x| (x.path, x.new_id));
            let its = its.chain(kids.map(|c| (c.path.as_str(), c.new_id)));
            let its = its.filter_map(|(p, id)| {
                let line = plan.needed.get(p)?;
                Some([p.to_string(), id.to_string(), line.clone()])
            });
            let its: Vec<String> = its.flatten().collect();
            if !its.is_empty() {
                let mut args = Making::helper("ensure", &top);
                args.extend(its);
                out.push(
                    Cmd::new(&args)
                        .why("fstab mounts these without nofail or noauto: a subvolume is there, an empty one if the backup hasn't got it, or the system wouldn't start"),
                );
            }
            let quota = fs.get("quota_enabled").and_then(Value::as_bool) == Some(true);
            if quota && !plan.shared.is_empty() {
                let from = out.len();
                out.push(
                    Cmd::new(&["btrfs", "subvolume", "sync", &top])
                        .why("what was deleted is gone before quotas are on (no qgroups for it)"),
                );
                mark.set(&mut out[from..], None, Kind::Other);
            }
            // Read-only last: a child (a slot's /etc) is made and filled in
            // its slot first, and a child that is read-only itself comes
            // before its slot.
            for x in &plan.shared {
                let from = out.len();
                let kids = x.children.iter().rev().filter(|c| c.readonly);
                let its = kids.map(|c| &c.path).chain(x.readonly.then_some(&x.path));
                for p in its {
                    let d = format!("{top}/{p}");
                    out.push(Cmd::new(&[
                        "btrfs", "property", "set", "-ts", &d, "ro", "true",
                    ]));
                }
                mark.set(&mut out[from..], Some((&x.path, None)), Kind::ReadOnly);
            }
            if let Some(x) = plan
                .shared
                .iter()
                .find(|x| x.id == Some(default_subvolume(&fs)))
            {
                out.push(Cmd::new(&[
                    "btrfs",
                    "subvolume",
                    "set-default",
                    &format!("{top}/{}", x.path),
                ]));
            }
            // (With none of these, format's are on.)
            if quota && !plan.shared.is_empty() {
                self.btrfs_quota(&fs, &top, &plan, Some(&mark), out);
            }
            for x in all.iter().filter(|x| !x.in_place) {
                let Some((line, stops)) = plan.by_id.get(x.path) else {
                    continue;
                };
                let from = out.len();
                let mut args = Making::helper("id", &top);
                args.extend([x.path.to_string(), x.id.to_string(), line.clone()]);
                args.extend(
                    stops
                        .then(|| ["--fstab".to_string(), self.fstab()])
                        .into_iter()
                        .flatten(),
                );
                out.push(Cmd::new(&args).why(format!(
                    "{}: whether it has the ID that {line} goes by",
                    x.path
                )));
                mark.set(&mut out[from..], Some((x.path, None)), Kind::Id);
            }
            let from = out.len();
            out.push(Cmd::new(&["touch", "-r", &times, &top]));
            out.push(Cmd::new(&["umount", &top]));
            mark.set(&mut out[from..], None, Kind::Other);
            // Only where nothing the system needs waits for it does the stage
            // go on without the top level.
            if out[opening.end..].iter().all(Cmd::is_late) {
                mark.set(&mut out[opening], None, Kind::Opens);
            }
            for x in plan.shared.iter().filter(|x| x.mounted) {
                let dir = format!("{}{}", self.opts.target, x.backup);
                let mut later = self.mounted_later.iter();
                let Some((_, c)) = later.find(|(d, _)| *d == dir) else {
                    continue;
                };
                let mut args = vec![dir, RUN.to_string()];
                args.extend(c.argv.iter().cloned());
                let from = out.len();
                out.push(Cmd::script(MOUNT_ONCE, &args).why(format!(
                    "{}: mounted where the source had it, now that it is made",
                    x.path
                )));
                let its = Some((x.path.as_str(), Some(x.backup.as_str())));
                mark.set(&mut out[from..], its, Kind::Mounts);
            }
        }
    }

    /// The steps that make the snapshot X, SHARED of PLAN, under its temporary
    /// name, and what is nested in it.
    fn shared_snapshot(
        &self,
        top: &str,
        plan: &crate::load::shared::Plan,
        x: &Making<'_>,
        shared: &crate::load::shared::Shared,
        out: &mut Vec<Cmd>,
    ) {
        let ids = |src: Option<u64>, id: u64| match src {
            Some(src) if src == id => format!("ID {id}, as on the source"),
            Some(src) => format!("ID {id}; {src} on the source"),
            None => format!("ID {id}"),
        };
        let bases = plan.bases(shared);
        let from = |args: &mut Vec<String>, all: &mut dyn Iterator<Item = String>| {
            args.extend(all.flat_map(|b| ["--base".to_string(), b]));
        };
        let new_id = |id: u64| ["--new-id".to_string(), id.to_string()];
        let mut args = x.step("make", top);
        args.extend(new_id(x.new_id));
        args.extend(x.is_by_id.then(|| "--by-id".to_string()));
        from(&mut args, &mut bases.iter().cloned());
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
            let of = bases.iter().filter(|_| c.base.is_some());
            from(&mut args, &mut of.map(|b| format!("{b}/{}", c.rest)));
            let how = c.base.as_ref().map_or_else(
                || "made empty".to_string(),
                |b| format!("a snapshot of {b}"),
            );
            out.push(
                Cmd::new(&args)
                    .why(format!(
                        "{}: nested in it before the restore ({how}, {})",
                        c.path,
                        ids(c.id, c.new_id)
                    ))
                    .warns(),
            );
        }
    }

    /// The subvolumes of the btrfs FS that the system may start next or go back to
    /// (`transactional::started_slots`), its default subvolume among them.
    fn started(&self, fs: &Value) -> BTreeSet<String> {
        let mut started = crate::load::transactional::started_slots(&self.layout.v);
        let default = Some(default_subvolume(fs));
        let subs = fs.get("subvolumes").and_then(Value::as_array);
        let is_default = |v: &&Value| v.get("id").and_then(Value::as_u64) == default;
        let path = subs
            .and_then(|v| v.iter().find(is_default))
            .and_then(|v| s(v, "path"));
        started.extend(path.map(|p| p.trim_start_matches("<FS_TREE>/").to_string()));
        started
    }

    /// Of PLAN's snapshots, of the btrfs FS, those that are the live system's
    /// (docs/design/btrfs-snapshots.md, "What is live, and what may fail"): the
    /// default subvolume and what the boot loader's default entry starts; a
    /// transactional system's slots, but for old ones; one that fstab mounts without
    /// `nofail` or `noauto`, or that has such a one nested in it; one that may be
    /// mounted as a part of the system; and a writable copy that no tool for
    /// snapshots made.
    pub(crate) fn live_shared(
        &self,
        fs: &Value,
        plan: &crate::load::shared::Plan,
    ) -> BTreeSet<String> {
        let mut started = self.started(fs);
        // DECISION(fstab-snapshot-is-live): a snapshot that fstab mounts without nofail or noauto
        // is part of the live system wherever that is, below /mnt too. Alternative: not below /mnt
        // or /media. User, 2026-12-26.
        started.extend(plan.needed.keys().cloned());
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
