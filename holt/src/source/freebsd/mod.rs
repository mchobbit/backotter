//! `source open` on the FreeBSD rescue stick: the PC's own FreeBSD, `GhostBSD`
//! or `HardenedBSD`, on UFS or ZFS without encryption, found on the internal
//! disks and mounted read-only under the altroot as it would mount itself
//! (docs/design/freebsd-stick-backup.md, section 4).  `dump --altroot`
//! (`crate::other::tree`) and the backup then read it there.
//!
//! Nothing is written to the PC's disks.  FreeBSD has no `blockdev --setro`;
//! what keeps the disks as they are is that every device is opened for
//! reading only: UFS and FAT by `mount -o ro`, a pool by `zpool import -N -o
//! readonly=on -o cachefile=none`.  No other tool is given one of them, and
//! none that loads a GEOM module (`gmirror`, `graid`): those write to the
//! disks they find.
//!
//! What the PC opens at a normal start is opened, or the open is refused,
//! naming what it was.  Each step is in the state file before it is taken,
//! and is undone by the same `close` as on Linux.

mod disks;
#[cfg(test)]
mod tests;

use super::close;
use super::host::{Host, Out};
use super::open::{Opts, R, refuse, refuse_dev};
use super::state::{State, Step};
use crate::bytes::{FileSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::load::jsonout;
use crate::mounts::{self, FstabEntry};
use crate::other::freebsd::{ReadDisk, disks as list_disks, geom_disks, part_name, resolve_all};
use crate::other::{
    Found, RawDisk, glabel, loaderconf, parse_diskinfo_v, read_disk, tree, try_open,
};
use crate::probe::Content;
use crate::sys::Sys;
use disks::{Holds, Listed, Member, Place, failed, look, place};

/// Our files: the rescue system has no /run, and its /var is in memory.
pub const RUN_DIR: &str = "/var/run/bko-holt";
pub const STATE: &str = "/var/run/bko-holt/source.json";
pub const WORK: &str = "/var/run/bko-holt/source";
pub const LOG: &str = "/var/run/bko-holt/source.log";

pub const USAGE: &str = "Usage: bko-holt source open [--altroot DIR] [--json]
       bko-holt source close [--json]

open: finds the PC's internal disks and the one FreeBSD, GhostBSD or
HardenedBSD installed on them, and mounts it read-only at the altroot, with
everything it mounts itself at a normal start, for a backup or `bko-holt dump
--altroot` to read.  Nothing is written to the PC's disks.  USB disks and
memory cards are left out, and listed.  What this version doesn't take is
refused by name, and everything opened is closed again: encryption (GELI, ZFS),
RAID (gmirror and the like, the firmware's), a ZFS pool that lacks a disk it
needs, a disk without a GPT, a file system that wasn't shut down properly or
that the system doesn't mount, Linux, Windows, or two systems.  A ZFS mirror
or raidz with a missing disk is opened as it is, with a warning.

close: closes what open opened, last first.  It can be run again at any time,
also after an open that was stopped half-way.

  --altroot DIR    where the installed system is mounted (default
                   /mnt/bko-src): an empty directory, not a mount point,
                   given by its real path
  --json           one bko-holt-source document on standard output
                   (docs/design/holt-json.md)
  -h, --help       show this help

What is open is recorded in /var/run/bko-holt/source.json, each command in
/var/run/bko-holt/source.log.  Run it as root, on the rescue stick.

Exit status: 0 opened (or closed, or nothing was open), 1 refused (with
everything opened closed again) or a step couldn't be undone (the state
file keeps it for another close), 2 bad arguments or not root.
";

/// The file systems the kernel makes in memory, or shows other files by:
/// nothing of theirs is on a disk.
const PSEUDO: &[&str] = &[
    "autofs",
    "devfs",
    "fdescfs",
    "linprocfs",
    "linsysfs",
    "mfs",
    "mqueuefs",
    "nullfs",
    "procfs",
    "tmpfs",
    "unionfs",
];
const NETWORK: &[&str] = &["nfs", "oldnfs", "newnfs", "nfsv4", "smbfs", "p9fs"];

/// A dataset of an open pool.
#[derive(Debug, Clone, Default)]
struct Dataset {
    name: String,
    /// `on`, `off`, `noauto`.
    canmount: String,
    /// As the PC has it, the altroot taken off; `none`, `legacy`.
    mountpoint: String,
    jailed: bool,
    size: u64,
}

impl Dataset {
    fn pool(&self) -> &str {
        self.name.split('/').next().unwrap_or("")
    }
    fn has_path(&self) -> bool {
        self.mountpoint.starts_with('/')
    }
}

/// Where the installed system's `/` is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Root {
    Ufs(String),
    Zfs(String),
}

impl Root {
    fn says(&self) -> String {
        match self {
            Self::Ufs(p) => format!("/dev/{p}"),
            Self::Zfs(d) => format!("the ZFS dataset {d}"),
        }
    }
}

/// A file system mounted in the tree.
#[derive(Debug, Clone)]
struct Mounted {
    /// As the PC names it.
    at: String,
    source: String,
    /// The partition, for one that is on one.
    part: Option<String>,
}

/// The systems the opener reads files of: the rescue system itself (""), or
/// the one mounted at a directory (`Sys::with_tree`).
pub type SysAt<'a> = &'a dyn Fn(&str) -> Sys;

struct Opener<'a> {
    h: &'a dyn Host,
    o: &'a Opts,
    sys_at: SysAt<'a>,
    /// The rescue system.
    here: Sys,
    /// The installed one, at the altroot.
    tree: Sys,
    state: State,
    /// Whether the state file is this open's.
    created: bool,
    conftxt: String,
    /// The internal disks' names.
    internal: Vec<String>,
    /// Every disk with a medium, the stick too, and what is on each one
    /// without a table: as `dump --altroot` has them.
    seen: Vec<ReadDisk>,
    whole: Vec<Vec<Content>>,
    stick: Vec<String>,
    left_out: Vec<String>,
    /// What each device on the internal disks holds.
    holds: Vec<(String, Holds)>,
    members: Vec<Member>,
    pools: Vec<String>,
    datasets: Vec<Dataset>,
    fstab: Vec<FstabEntry>,
    /// Its fstab's own line for `/`, read while `/` was looked for.
    root_line: Option<FstabEntry>,
    mounted: Vec<Mounted>,
    // The document's.
    disk_info: Vec<Value>,
    left_info: Vec<Value>,
    opened: Vec<Value>,
    degraded: Vec<Value>,
    root: Value,
    mounts: Vec<Value>,
    unmounted: Vec<Value>,
    notes: Vec<String>,
}

/// `source open` on `FreeBSD`: the exit status and the document.
#[allow(clippy::many_single_char_names)]
pub fn open(h: &dyn Host, o: &Opts, sys_at: SysAt<'_>) -> (u8, Value) {
    let mut op = Opener::new(h, o, sys_at);
    let lock = h.lock(&super::lock_path(&o.state_path));
    let r = match &lock {
        Ok(Some(_)) => op.run(),
        Ok(None) => refuse("busy", "another bko-holt source open or close is running"),
        Err(e) => refuse("state_unwritable", format!("the lock can't be taken: {e}")),
    };
    let (code, refused, closed) = match r {
        Ok(()) => (0u8, Vec::new(), close::Closed::default()),
        Err(f) => {
            h.log(&format!("refused ({}): {}", f.code, f.text));
            let c = if op.created {
                close::close_steps(h, &mut op.state, false)
            } else {
                close::Closed::default()
            };
            let r = Obj::new()
                .set("code", f.code)
                .set("text", f.text.as_str())
                .set("dev", f.dev.clone())
                .build();
            (1, vec![r], c)
        }
    };
    let doc = jsonout::header(super::DOC)
        .set("action", "open")
        .set("ok", code == 0)
        .set("altroot", o.altroot.as_str())
        .set("state_file", o.state_path.as_str())
        .set("disks", op.disk_info.clone())
        .set("left_out", op.left_info.clone())
        .set("dump_exclude", op.left_out.clone())
        .set("opened", op.opened.clone())
        .set("root", op.root.clone())
        .set("mounts", op.mounts.clone())
        .set("extra", Vec::<Value>::new())
        .set("degraded", op.degraded.clone())
        .set("unmounted", op.unmounted.clone())
        .set("notes", op.notes.clone())
        .set("refused", refused)
        .set("closed", closed.undone.clone())
        .set("close_problems", super::problems_json(&closed.problems))
        .build();
    drop(lock);
    (code, doc)
}

impl<'a> Opener<'a> {
    fn new(h: &'a dyn Host, o: &'a Opts, sys_at: SysAt<'a>) -> Self {
        Self {
            h,
            o,
            sys_at,
            here: sys_at(""),
            tree: sys_at(&o.altroot),
            state: State {
                path: o.state_path.clone(),
                altroot: o.altroot.clone(),
                etc_upper: None,
                tree_esps: Vec::new(),
                tree_bes: Vec::new(),
                view: Vec::new(),
                opening: true,
                steps: Vec::new(),
            },
            created: false,
            conftxt: String::new(),
            internal: Vec::new(),
            seen: Vec::new(),
            whole: Vec::new(),
            stick: Vec::new(),
            left_out: Vec::new(),
            holds: Vec::new(),
            members: Vec::new(),
            pools: Vec::new(),
            datasets: Vec::new(),
            fstab: Vec::new(),
            root_line: None,
            mounted: Vec::new(),
            disk_info: Vec::new(),
            left_info: Vec::new(),
            opened: Vec::new(),
            degraded: Vec::new(),
            root: Value::Null,
            mounts: Vec::new(),
            unmounted: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn run(&mut self) -> R<()> {
        self.start()?;
        self.find_disks()?;
        self.not_in_use()?;
        self.read_disks()?;
        self.import_pools()?;
        self.list_datasets()?;
        let root = self.find_root()?;
        self.mount_root(&root)?;
        self.which_system()?;
        self.mount_fstab(false)?;
        self.mount_datasets(&root)?;
        self.mount_fstab(true)?;
        self.is_the_one_started(&root)?;
        self.covered()?;
        self.not_saved(&root)?;
        self.as_dump_sees()?;
        self.not_stopped()?;
        self.state.opening = false;
        self.save()
    }

    // ---- steps and commands ---------------------------------------------------

    fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.h.log(&format!("note: {s}"));
        self.notes.push(s);
    }

    fn save(&self) -> R<()> {
        self.state
            .save(self.h, false)
            .map_err(|e| failed("state_unwritable", "the state file can't be written", &e))
    }

    /// Refuses to go on once a stop signal has come.
    fn not_stopped(&self) -> R<()> {
        match self.h.stopped() {
            None => Ok(()),
            Some(sig) => refuse("stopped", format!("stopped by {sig}")),
        }
    }

    /// STEP recorded, then taken by ARGV.  A command that fails has its step
    /// undone at once; one that can't be stays recorded, for the close.
    fn act(&mut self, step: &Step, argv: &[&str]) -> R<Result<(), Out>> {
        self.not_stopped()?;
        self.state.steps.push(step.clone());
        self.save()?;
        let out = self.h.run(argv);
        if out.ok() {
            return Ok(Ok(()));
        }
        self.undo_last(step)?;
        Ok(Err(out))
    }

    /// SOURCE mounted at TARGET by ARGV, as `act`, and the record then says
    /// which file system that is.
    fn act_mount(&mut self, source: &str, target: &str, argv: &[&str]) -> R<Result<(), Out>> {
        let step = |fsid: &str| Step::MountOf {
            target: target.to_string(),
            source: source.to_string(),
            fsid: fsid.to_string(),
        };
        if let Err(o) = self.act(&step(""), argv)? {
            return Ok(Err(o));
        }
        let all = self
            .h
            .mount_table()
            .map_err(|e| failed("command_failed", "the mount table can't be read", &e))?;
        // (`zfs mount` finds the place by itself.)
        let top = all.iter().rev().find(|m| m.target == target);
        let Some(m) = top.filter(|m| m.source == source) else {
            return refuse_dev(
                "mount_failed",
                source,
                format!("{source} was mounted, but not at {target}"),
            );
        };
        if let Some(last) = self.state.steps.last_mut() {
            *last = step(&m.fsid);
        }
        self.save()?;
        Ok(Ok(()))
    }

    /// STEP, the last one recorded, undone and its record dropped.
    fn undo_last(&mut self, step: &Step) -> R<()> {
        if let Err(e) = close::undo(self.h, step) {
            return refuse(
                "close_failed",
                format!("`{}` failed: {e}", step.undo_words()),
            );
        }
        self.state.steps.pop();
        self.save()
    }

    fn must(&self, code: &'static str, argv: &[&str]) -> R<String> {
        let o = self.h.run(argv);
        if o.ok() {
            return Ok(o.stdout);
        }
        refuse(
            code,
            format!("{} failed: {}", super::shell_words(argv), o.why()),
        )
    }

    // ---- before anything is opened ----------------------------------------------

    fn start(&mut self) -> R<()> {
        self.leftovers()?;
        for dir in [&self.o.work, &self.o.altroot] {
            self.h
                .mkdir(dir)
                .map_err(|e| failed("state_unwritable", "a folder can't be made", &e))?;
        }
        let alt = &self.o.altroot;
        let real = self.h.realpath(alt);
        let why = if real.as_deref() != Some(alt.as_str()) {
            Some("isn't given by its real path")
        } else if !plain(alt) {
            Some("has a character in its name other than plain letters, digits and signs")
        } else if self.is_mounted(alt)? {
            Some("is a mount point already")
        } else if self.h.empty(alt) != Some(true) {
            Some("isn't an empty folder")
        } else {
            None
        };
        if let Some(why) = why {
            return refuse("altroot_unsafe", format!("--altroot {alt} {why}"));
        }
        self.state
            .save(self.h, true)
            .map_err(|e| failed("state_unwritable", "the state file can't be written", &e))?;
        self.created = true;
        Ok(())
    }

    /// What another open left: one that finished is still open; one that was
    /// killed half-way (nobody holds the lock) is closed first.
    fn leftovers(&mut self) -> R<()> {
        let found = State::load(self.h, &self.o.state_path).map_err(|e| {
            failed(
                "already_open",
                "the state file of an earlier open is damaged",
                &e,
            )
        })?;
        let Some(mut st) = found else { return Ok(()) };
        if !st.opening {
            return refuse(
                "already_open",
                format!(
                    "the installed system is open already, at {}: run `bko-holt source close` first",
                    st.altroot
                ),
            );
        }
        let c = close::close_steps(self.h, &mut st, false);
        if let Some((step, why)) = c.problems.first() {
            return refuse(
                "close_failed",
                format!("an earlier open was stopped half-way, and `{step}` failed: {why}"),
            );
        }
        self.note("an earlier open was stopped half-way: what it had opened is closed");
        Ok(())
    }

    fn is_mounted(&self, target: &str) -> R<bool> {
        self.h
            .mounted(target)
            .map_err(|e| failed("command_failed", "the mount table can't be read", &e))
    }

    // ---- the disks ----------------------------------------------------------------

    fn find_disks(&mut self) -> R<()> {
        self.conftxt = self.must("command_failed", &["sysctl", "-n", "kern.geom.conftxt"])?;
        let geom = geom_disks(&self.conftxt);
        let table = mounts::parse_fstab(&self.must("command_failed", &["mount", "-p"])?);
        // (`dump --altroot` finds the stick by the same rule.)
        self.stick = table
            .iter()
            .find(|m| m.file == "/")
            .map(|m| under(&geom, &m.spec))
            .unwrap_or_default();
        if self.stick.is_empty() {
            return refuse(
                "stick_unknown",
                "it can't be told which disk this rescue system runs from, so which disks are the PC's: no disk is under its own /",
            );
        }
        let names = self.must("command_failed", &["sysctl", "-n", "kern.disks"])?;
        let mut names: Vec<&str> = names
            .split_whitespace()
            .filter(|n| !n.starts_with("cd") && !n.starts_with("md"))
            .collect();
        names.sort_by(|a, b| crate::sys::natural_cmp(a, b));
        let all = list_disks(&self.here);
        for name in names {
            if self.stick.iter().any(|s| s == name) {
                continue;
            }
            self.sort_disk(name, all.iter().find(|d| d.name == name))?;
        }
        if self.internal.is_empty() {
            return refuse(
                "no_disk",
                "no internal disk was found in this PC (USB disks and memory cards don't count)",
            );
        }
        Ok(())
    }

    /// Disk NAME among the PC's own or among those left out; D: what
    /// `diskinfo` says of it.
    fn sort_disk(&mut self, name: &str, d: Option<&RawDisk>) -> R<()> {
        let dev = format!("/dev/{name}");
        let info = self.h.run(&["diskinfo", "-v", name]);
        let (Some(d), true) = (d, info.ok()) else {
            // A card reader without a card.
            let reader = name.starts_with("da") || name.starts_with("mmcsd");
            if reader && info.stderr.contains("not configured") {
                self.left_info.push(
                    Obj::new()
                        .set("name", name)
                        .set("dev", dev.as_str())
                        .set("why", "nothing is in it")
                        .build(),
                );
                return Ok(());
            }
            return refuse_dev(
                "disk_unreadable",
                &dev,
                format!("the disk {dev} can't be read: {}", info.why()),
            );
        };
        let attachment = parse_diskinfo_v(&info.stdout)
            .into_iter()
            .find(|(k, _)| k == "Attachment")
            .map(|(_, v)| v);
        let j = Obj::new()
            .set("name", name)
            .set("dev", dev.as_str())
            .set("serial", d.serial.clone())
            .set("model", d.model.clone())
            .set("size_bytes", d.size);
        let at = place(name, attachment.as_deref(), d.model.as_deref());
        if at == Place::Internal {
            self.internal.push(name.to_string());
            self.disk_info.push(j.build());
        } else {
            self.left_out.push(name.to_string());
            self.left_info.push(j.set("why", at.why()).build());
        }
        Ok(())
    }

    /// Refuses a disk that this rescue system uses, and pools that are
    /// imported here: only the stick itself may be.
    fn not_in_use(&self) -> R<()> {
        let geom = geom_disks(&self.conftxt);
        let table = mounts::parse_fstab(&self.must("command_failed", &["mount", "-p"])?);
        let swap = self.must("command_failed", &["swapctl", "-l"])?;
        let uses = table
            .iter()
            .map(|m| (m.spec.as_str(), format!("mounted at {}", m.file)))
            .chain(
                swap.lines()
                    .filter_map(|l| l.split_whitespace().next())
                    .filter(|w| w.starts_with("/dev/"))
                    .map(|w| (w, "swap".to_string())),
            );
        for (spec, what) in uses {
            let other = under(&geom, spec)
                .into_iter()
                .find(|d| !self.stick.contains(d));
            if let Some(d) = other {
                return refuse_dev(
                    "in_use",
                    &format!("/dev/{d}"),
                    format!("{spec} is in use on this rescue system ({what}): stop using it first"),
                );
            }
        }
        let pools = self.must("zfs_failed", &["zpool", "list", "-H", "-o", "name"])?;
        if let Some(p) = pools.lines().find(|l| !l.is_empty()) {
            return refuse_dev(
                "pool_imported",
                p,
                format!(
                    "the ZFS pool {p} is imported on this rescue system already: export it first (zpool export {p})"
                ),
            );
        }
        if let Some((class, name, disk)) = disks::strange_class(&self.conftxt, &self.internal) {
            return refuse_dev(
                "geom_class",
                &format!("/dev/{disk}"),
                format!(
                    "/dev/{disk} is in use here as {name} (GEOM {class}): this version doesn't back up such disks"
                ),
            );
        }
        Ok(())
    }

    /// Reads what is on every disk, and refuses what this version doesn't
    /// take of the internal ones.
    fn read_disks(&mut self) -> R<()> {
        for d in list_disks(&self.here) {
            let inside = self.internal.contains(&d.name);
            self.not_stopped()?;
            let src = match try_open(&self.here, &d) {
                Some(Ok(s)) => s,
                r if inside => {
                    let why = r.and_then(Result::err).map(|e| e.to_string());
                    return unreadable(&d.path, &why.unwrap_or_default());
                }
                _ => {
                    self.whole.push(Vec::new());
                    self.seen.push((d, Vec::new(), Vec::new()));
                    continue;
                }
            };
            let (table, found) = read_disk(&src, &d, &|n, t| part_name(&d.name, n, t));
            let labels = found
                .iter()
                .filter_map(|f| Some((f.name.clone(), glabel(&part_of(&src, f))?)))
                .collect();
            let whole = if table.is_none() {
                crate::probe::probe_all(&src)
            } else {
                Vec::new()
            };
            if inside {
                let on = look(&d, &src, table.as_ref(), &found, &whole);
                // (A bad sector may be why something isn't recognised.)
                if let Some(why) = src.read_error() {
                    return unreadable(&d.path, &why);
                }
                let on = on?;
                self.snapshots_of_ufs(&src, &found, &on);
                let contents = found
                    .iter()
                    .flat_map(|f| f.contents.iter().map(|c| (f.name.as_str(), c)))
                    .chain(whole.iter().map(|c| (d.name.as_str(), c)));
                for (part, c) in contents {
                    let used = on.iter().any(|(n, h)| n == part && *h == Holds::Zfs);
                    if used && c.kind == "zfs_member" {
                        self.members.push(Member::of(part, c));
                    }
                }
                self.holds.extend(on);
            }
            self.whole.push(whole);
            self.seen.push((d, found, labels));
        }
        Ok(())
    }

    fn snapshots_of_ufs(&mut self, src: &FileSource, found: &[Found], on: &[(String, Holds)]) {
        for f in found {
            if !on.iter().any(|(n, h)| *n == f.name && *h == Holds::Ufs) {
                continue;
            }
            let c = f.contents.iter().find(|c| c.kind == "ufs");
            let n = c.map_or(0, |c| {
                disks::ufs_snapshots(&part_of(src, f), disks::superblock(c))
            });
            if n > 0 {
                self.snapshots(&format!("/dev/{}", f.name), n);
            }
        }
    }

    /// N snapshots of OF, which the backup doesn't have as such.
    fn snapshots(&mut self, of: &str, n: usize) {
        self.unmounted.push(
            Obj::new()
                .set("kind", "snapshots")
                .set("name", of)
                .set("count", n as u64)
                .set(
                    "why",
                    format!(
                        "{n} snapshot{}: only the files as they are now are saved",
                        if n == 1 { "" } else { "s" }
                    ),
                )
                .set("partial", false)
                .build(),
        );
    }

    // ---- ZFS pools ------------------------------------------------------------------

    fn import_pools(&mut self) -> R<()> {
        for m in self
            .members
            .clone()
            .iter()
            .filter(|m| m.state == "destroyed")
        {
            self.note(format!(
                "/dev/{} is of a ZFS pool that was destroyed ({}): nothing of it is saved",
                m.part,
                m.pool.as_deref().unwrap_or("?")
            ));
        }
        self.members.retain(|m| m.state != "destroyed");
        for (i, m) in self.members.iter().enumerate() {
            let twin = self.members[..i]
                .iter()
                .find(|o| o.vdev_id.is_some() && o.vdev_id == m.vdev_id);
            if let Some(o) = twin {
                return refuse_dev(
                    "disk_copies",
                    &format!("/dev/{}", m.part),
                    format!(
                        "/dev/{} and /dev/{} are the same ZFS device twice (one is a copy of the other): disconnect the one that isn't this PC's",
                        o.part, m.part
                    ),
                );
            }
        }
        if self.members.is_empty() {
            return Ok(());
        }
        let from: Vec<String> = self.members.iter().map(|m| self.vdev_path(m)).collect();
        let dirs: Vec<&str> = from.iter().flat_map(|p| ["-d", p.as_str()]).collect();
        let scan = self.h.run(&[&["zpool", "import"], &dirs[..]].concat());
        let list = disks::listed(&scan.stdout);
        // (Without any pool it fails, saying so.)
        if !scan.ok() && list.is_empty() && !scan.stderr.contains("no pools available") {
            return refuse(
                "zfs_failed",
                format!("zpool import can't list the ZFS pools: {}", scan.why()),
            );
        }
        for m in &self.members {
            let Some(id) = &m.pool_id else { continue };
            if !list.iter().any(|p| p.id == *id) {
                return refuse_dev(
                    "pool_unreadable",
                    &format!("/dev/{}", m.part),
                    format!(
                        "/dev/{} is of the ZFS pool {}, which ZFS doesn't find on this PC's disks",
                        m.part,
                        m.pool.as_deref().unwrap_or("?")
                    ),
                );
            }
        }
        for (i, p) in list.iter().enumerate() {
            if list[..i].iter().any(|o| o.name == p.name) {
                return refuse_dev(
                    "pool_names",
                    &p.name,
                    format!(
                        "two ZFS pools on this PC's disks have the name {}: only one of them can be open",
                        p.name
                    ),
                );
            }
        }
        for p in &list {
            let usb = || self.left_out_member(&p.id);
            if let Some((dev, disk)) =
                usb().filter(|_| !["ONLINE", "DEGRADED"].contains(&&p.state[..]))
            {
                return refuse_dev(
                    "not_internal",
                    &dev,
                    format!(
                        "the ZFS pool {} can't be opened without {dev}, which is on {disk}, a USB disk or a memory card: this version backs up internal disks only",
                        p.name
                    ),
                );
            }
            p.check()?;
        }
        for p in &list {
            self.import(p, &dirs)?;
        }
        self.every_member_used()
    }

    /// A device of the pool with the ID, and its disk, on one of the disks
    /// that are left out.
    fn left_out_member(&self, id: &str) -> Option<(String, String)> {
        let of = |c: &Content| Member::of("", c).pool_id.as_deref() == Some(id);
        let zfs = |l: &[Content]| l.iter().any(|c| c.kind == "zfs_member" && of(c));
        let left = self.seen.iter().zip(&self.whole);
        left.filter(|((d, _, _), _)| self.left_out.contains(&d.name))
            .find_map(|((d, f, _), w)| {
                let part = f.iter().find(|p| zfs(&p.contents)).map(|p| &p.name);
                let name = part.or_else(|| zfs(w).then_some(&d.name))?;
                Some((format!("/dev/{name}"), d.path.clone()))
            })
    }

    /// The path to open the ZFS device M by: the pool's own, where that is
    /// this very partition (so that the dump names it as the PC does), else
    /// the partition's.
    fn vdev_path(&self, m: &Member) -> String {
        m.path
            .clone()
            .filter(|p| matches!(&self.named(p)[..], [one] if *one == m.part) && self.h.lexists(p))
            .unwrap_or_else(|| format!("/dev/{}", m.part))
    }

    fn import(&mut self, p: &Listed, dirs: &[&str]) -> R<()> {
        let name = p.name.as_str();
        let step = Step::Pool {
            pool: name.to_string(),
            id: p.id.clone(),
        };
        let argv = |force: &'static [&'static str]| -> Vec<&str> {
            let mut v = vec!["zpool", "import"];
            v.extend(force);
            v.extend([
                "-N",
                "-o",
                "readonly=on",
                "-o",
                "cachefile=none",
                "-R",
                &self.o.altroot,
            ]);
            v.extend(dirs);
            v.push(&p.id);
            v
        };
        let (plain, forced) = (argv(&[]), argv(&["-f"]));
        let mut r = self.act(&step, &plain)?;
        let other = |o: &Out| {
            o.stderr.contains("previously in use from another system")
                || o.stderr.contains("last accessed by another system")
        };
        // The PC's own ID (/etc/hostid) isn't the stick's: ZFS then wants -f.
        // Read-only, that writes nothing either.
        if r.as_ref().is_err_and(other) {
            r = self.act(&step, &forced)?;
        }
        if let Err(o) = r {
            return refuse_dev(
                "pool_import_failed",
                name,
                format!("the ZFS pool {name} can't be opened read-only: {}", o.why()),
            );
        }
        self.pools.push(name.to_string());
        let ro = self.must(
            "zfs_failed",
            &["zpool", "get", "-H", "-o", "value", "readonly", name],
        )?;
        if ro.trim() != "on" {
            return refuse_dev(
                "not_read_only",
                name,
                format!("the ZFS pool {name} isn't open read-only"),
            );
        }
        self.how_whole(p)
    }

    /// Refuses the open pool NAME when one of its devices, by STATUS (`zpool
    /// status -P`), isn't on an internal disk: the kernel finds a mirror's
    /// other half by its ID on any disk, a USB one too.
    fn on_internal_disks(&self, name: &str, status: &str) -> R<()> {
        let conftxt = self.must("command_failed", &["sysctl", "-n", "kern.geom.conftxt"])?;
        let geom = geom_disks(&conftxt);
        for l in status.lines() {
            let mut w = l.split_whitespace();
            let (Some(dev), Some(state)) = (w.next(), w.next()) else {
                continue;
            };
            let gone = ["UNAVAIL", "REMOVED", "FAULTED", "OFFLINE"].contains(&state);
            if !dev.starts_with("/dev/") || gone {
                continue;
            }
            let mut on = under(&geom, dev);
            if on.is_empty() {
                // (/dev/nvd0p4, a link.)
                on = under(&geom, &self.h.realpath(dev).unwrap_or_default());
            }
            let other = on.iter().find(|d| !self.internal.contains(d));
            if on.is_empty() || other.is_some() {
                let disk = other.map_or_else(
                    || "a disk that can't be told".to_string(),
                    |d| format!("/dev/{d}, a USB disk or a memory card"),
                );
                return refuse_dev(
                    "not_internal",
                    dev,
                    format!(
                        "the ZFS pool {name} also uses {dev}, which is on {disk}: this version backs up internal disks only.  Disconnect it, and try again"
                    ),
                );
            }
        }
        Ok(())
    }

    /// Whether the open pool P has all its devices, for the document.  One
    /// that lacks some is read as it is: nothing of it is repaired.
    fn how_whole(&mut self, p: &Listed) -> R<()> {
        let name = p.name.as_str();
        let status = self.must("zfs_failed", &["zpool", "status", "-P", name])?;
        let health = status
            .lines()
            .find_map(|l| l.trim_start().strip_prefix("state:"))
            .map_or("", str::trim);
        self.on_internal_disks(name, &status)?;
        let bad = super::parse::status_not_online(&status, name);
        let list: Vec<String> = bad.iter().map(|(v, s)| format!("{v} {s}")).collect();
        if health != "ONLINE" {
            let vdevs: Vec<Value> = bad
                .iter()
                .map(|(v, s)| {
                    Obj::new()
                        .set("vdev", v.as_str())
                        .set("state", s.as_str())
                        .build()
                })
                .collect();
            self.degraded.push(
                Obj::new()
                    .set("kind", "zfs")
                    .set("name", name)
                    .set("health", health)
                    .set("vdevs", vdevs)
                    .build(),
            );
            self.note(format!(
                "WARNING: the ZFS pool {name} is {health} ({}): a disk of it is missing or damaged.  It is read as it is, and nothing of it is repaired",
                list.join(", ")
            ));
        } else if !bad.is_empty() {
            self.note(format!(
                "the ZFS pool {name} has all its data, but not every device: {}",
                list.join(", ")
            ));
        }
        self.opened.push(
            Obj::new()
                .set("kind", "pool")
                .set("pool", name)
                .set("id", p.id.as_str())
                .set("health", health)
                .build(),
        );
        Ok(())
    }

    /// Names every ZFS device on the internal disks that no open pool uses: a
    /// stale one, which would be left out in silence.
    fn every_member_used(&mut self) -> R<()> {
        let mut used: Vec<String> = Vec::new();
        for p in &self.pools {
            let status = self.must("zfs_failed", &["zpool", "status", "-P", p])?;
            // (A missing one's line ends with "was /dev/NAME".)
            let devs = status.lines().filter_map(|l| l.split_whitespace().next());
            let devs = devs.filter(|w| w.starts_with("/dev/"));
            used.extend(devs.flat_map(|w| self.named(w)));
        }
        for m in self.members.iter().filter(|m| !used.contains(&m.part)) {
            self.unmounted.push(
                Obj::new()
                    .set("kind", "partition")
                    .set("name", format!("/dev/{}", m.part))
                    .set(
                        "why",
                        format!(
                            "it was once in the ZFS pool {}, and isn't any more: this PC doesn't use it",
                            m.pool.as_deref().unwrap_or("?")
                        ),
                    )
                    .set("partial", false)
                    .build(),
            );
        }
        Ok(())
    }

    fn list_datasets(&mut self) -> R<()> {
        for p in self.pools.clone() {
            let list = |of: &str, cols: &str| {
                self.must(
                    "zfs_failed",
                    &["zfs", "list", "-H", "-p", "-r", "-t", of, "-o", cols, &p],
                )
            };
            let locked = list("filesystem,volume", "name,encryption")?;
            for r in super::parse::tab_rows(&locked) {
                if r.len() != 2 || r[1] != "off" && r[1] != "-" {
                    return refuse_dev(
                        "encrypted",
                        &r[0],
                        format!(
                            "the ZFS dataset {} is encrypted: this version doesn't back up encrypted disks",
                            r[0]
                        ),
                    );
                }
            }
            let rows = super::parse::tab_rows(&list("filesystem", "name,canmount,jailed,refer")?);
            let names: Vec<String> = rows.iter().map(|r| r[0].clone()).collect();
            let text = list("filesystem", "name,mountpoint")?;
            let points = crate::zfs_text::records(&text, &names, 1);
            for (r, mp) in rows.iter().zip(points) {
                let ([name, canmount, jailed, size], true) =
                    (&r[..], crate::sys::safe_dataset_name(&r[0]))
                else {
                    return refuse(
                        "name_unsafe",
                        format!(
                            "the ZFS pool {p} has a dataset whose name ZFS wouldn't give: {:?}",
                            r[0]
                        ),
                    );
                };
                let Some(mp) = mp else {
                    return refuse_dev(
                        "target_unsafe",
                        name,
                        format!(
                            "the mount point of the ZFS dataset {name} can't be told: it has a tab or a line break in it"
                        ),
                    );
                };
                self.datasets.push(Dataset {
                    name: name.clone(),
                    canmount: canmount.clone(),
                    mountpoint: self.own_path(mp),
                    jailed: jailed == "on",
                    size: size.parse().unwrap_or(0),
                });
            }
        }
        Ok(())
    }

    /// PATH without the altroot, which the pool's import puts before it.
    fn own_path(&self, path: &str) -> String {
        match path.strip_prefix(self.o.altroot.as_str()) {
            Some("") => "/".into(),
            Some(r) if r.starts_with('/') => mounts::mount_point(r),
            _ => path.to_string(),
        }
    }

    // ---- the installed system ---------------------------------------------------------

    /// The partitions here that SPEC may name: more than one when disks share
    /// a label.  The stick's aren't the PC's.
    fn named(&self, spec: &str) -> Vec<String> {
        let sticks = |p: &String| {
            self.seen
                .iter()
                .filter(|(d, _, _)| self.stick.contains(&d.name))
                .any(|(d, f, _)| d.name == *p || f.iter().any(|x| x.name == *p))
        };
        let mut all = resolve_all(spec, &self.seen);
        all.retain(|p| !sticks(p));
        all
    }

    /// SPEC's partition, as `named`, and by the name an `NVMe` disk had
    /// before FreeBSD 14: /dev/nvd0p4 is a link to nda0p4 on the stick.  Only
    /// with one such disk: with two, the numbers may be the other way round.
    fn dev_of(&self, spec: &str) -> Option<String> {
        if let Some(d) = self.named(spec).into_iter().next() {
            return Some(d);
        }
        spec.strip_prefix("/dev/nvd")
            .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))?;
        let nvme = |n: &str| n.starts_with("nda") || n.starts_with("nvd");
        if self.seen.iter().filter(|(d, _, _)| nvme(&d.name)).count() != 1 {
            return None;
        }
        let to = self.h.readlink(spec)?;
        let to = to.strip_prefix("/dev/").unwrap_or(&to);
        self.named(&format!("/dev/{to}")).into_iter().next()
    }

    /// Our own mount point, to look into a file system.
    fn look_dir(&self) -> String {
        format!("{}/look", self.o.work)
    }

    /// ARGV mounts SOURCE at `look_dir`: what LOOK finds there, and it is
    /// unmounted again; Err: why it won't mount.
    fn peek<T>(
        &mut self,
        source: &str,
        argv: &[&str],
        look: impl FnOnce(&Self, &str) -> T,
    ) -> R<Result<T, String>> {
        let dir = self.look_dir();
        self.h
            .mkdir(&dir)
            .map_err(|e| failed("state_unwritable", "a folder can't be made", &e))?;
        if let Err(o) = self.act_mount(source, &dir, argv)? {
            return Ok(Err(o.why()));
        }
        let found = look(self, &dir);
        if let Some(step) = self.state.steps.last().cloned() {
            self.undo_last(&step)?;
        }
        Ok(Ok(found))
    }

    /// Whether a FreeBSD's `/` is in directory DIR, and its fstab.
    fn system_in(&self, dir: &str) -> Option<Vec<FstabEntry>> {
        let sys = (self.sys_at)(dir);
        (sys.is_file("/sbin/init") && sys.is_file("/etc/rc"))
            .then(|| mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default()))
    }

    /// The one installed system's `/`.
    fn find_root(&mut self) -> R<Root> {
        let look = self.look_dir();
        let mut roots: Vec<Root> = Vec::new();
        for part in self.parts(&Holds::Ufs) {
            let dev = format!("/dev/{part}");
            let argv = ["mount", "-t", "ufs", "-o", "ro,noatime", &dev, &look];
            let r = self.peek(&dev, &argv, Self::system_in)?;
            let found = r.or_else(|why| {
                refuse_dev(
                    "mount_failed",
                    &dev,
                    format!("{dev} can't be mounted read-only: {why}"),
                )
            })?;
            let Some(fstab) = found else { continue };
            // One whose own fstab has / elsewhere is a copy, or a /boot.
            let line = fstab
                .into_iter()
                .find(|e| e.file == "/" && e.vfstype == "ufs");
            let elsewhere = line
                .as_ref()
                .and_then(|e| self.dev_of(&e.spec))
                .is_some_and(|d| d != part);
            if !elsewhere {
                self.root_line = line;
                roots.push(Root::Ufs(part));
            }
        }
        for pool in self.pools.clone() {
            let set = self.must(
                "zfs_failed",
                &["zpool", "get", "-H", "-o", "value", "bootfs", &pool],
            )?;
            let ds = match set.trim() {
                "" | "-" => pool.clone(),
                d => d.to_string(),
            };
            if !self.datasets.iter().any(|d| d.name == ds) {
                return refuse_dev(
                    "zfs_failed",
                    &pool,
                    format!("the ZFS pool {pool} starts from {ds}, which isn't in it"),
                );
            }
            let argv = ["mount", "-t", "zfs", "-o", "ro,noatime", &ds, &look];
            let r = self.peek(&ds, &argv, Self::system_in)?;
            let found = r.or_else(|why| {
                refuse_dev(
                    "mount_failed",
                    &ds,
                    format!("the ZFS dataset {ds} can't be mounted read-only: {why}"),
                )
            })?;
            if found.is_some() {
                roots.push(Root::Zfs(ds));
            }
        }
        match roots.len() {
            1 => Ok(roots.remove(0)),
            0 => refuse(
                "no_root",
                "no installed FreeBSD, GhostBSD or HardenedBSD was found on this PC's internal disks",
            ),
            _ => refuse(
                "two_roots",
                format!(
                    "more than one installed system was found on this PC's internal disks ({}): this version backs up a PC with one",
                    roots.iter().map(Root::says).collect::<Vec<_>>().join(", ")
                ),
            ),
        }
    }

    /// The internal disks' devices that hold WHAT.
    fn parts(&self, what: &Holds) -> Vec<String> {
        let of = self.holds.iter().filter(|(_, h)| h == what);
        of.map(|(n, _)| n.clone()).collect()
    }

    /// SOURCE mounted at AT (the PC's name of the place) by ARGV, whose last
    /// word is left to this: the place in the tree.
    fn mount(
        &mut self,
        argv: &[&str],
        source: &str,
        part: Option<String>,
        at: &str,
        fstype: &str,
        options: &str,
    ) -> R<()> {
        // (/home may be a link to /usr/home: followed in the tree.)
        let at = &self.tree.real_in_tree(at)[..];
        if let Some(m) = self.mounted.iter().find(|m| m.at == at) {
            return refuse_dev(
                "target_unsafe",
                source,
                format!(
                    "{source} and {} are both mounted at {at} on this PC: one hides the other",
                    m.source
                ),
            );
        }
        let below = format!("{}/", at.trim_end_matches('/'));
        if let Some(m) = self.mounted.iter().find(|m| m.at.starts_with(&below)) {
            return refuse_dev(
                "target_unsafe",
                source,
                format!(
                    "{source} is mounted at {at} on this PC, after {} at {}: it hides that one",
                    m.source, m.at
                ),
            );
        }
        let target = self.place(source, at)?;
        let argv: Vec<&str> = argv
            .iter()
            .copied()
            .map(|a| if a.is_empty() { target.as_str() } else { a })
            .collect();
        if let Err(o) = self.act_mount(source, &target, &argv)? {
            return refuse_dev(
                "mount_failed",
                source,
                format!(
                    "{source} can't be mounted read-only at {target}: {}",
                    o.why()
                ),
            );
        }
        self.mounted.push(Mounted {
            at: at.to_string(),
            source: source.to_string(),
            part,
        });
        self.mounts.push(
            Obj::new()
                .set("target", at)
                .set("source", source)
                .set("fstype", fstype)
                .set("options", options)
                .build(),
        );
        Ok(())
    }

    /// AT's place in the tree (its links followed already): folders all the
    /// way.
    fn place(&self, source: &str, at: &str) -> R<String> {
        let unsafe_at = |why: &str| {
            refuse_dev(
                "target_unsafe",
                source,
                format!("{source} belongs at {at}, {why}"),
            )
        };
        if !at.starts_with('/') || at.split('/').any(|c| c == "..") {
            return unsafe_at("which isn't a path of its own");
        }
        if at.contains(|c: char| c.is_control() || c == '\u{fffd}') {
            return unsafe_at(
                "a name with a character that can't be shown (a tab, a line break, or a letter that isn't in UTF-8).  Give it another mount point on this PC, and try again",
            );
        }
        let mut path = self.o.altroot.clone();
        for c in at.split('/').filter(|c| !c.is_empty()) {
            path = format!("{path}/{c}");
            if !self.h.is_real_dir(&path) {
                return unsafe_at(
                    "a folder that isn't there.  Start this PC normally once, shut it down, and try again",
                );
            }
        }
        Ok(path)
    }

    fn mount_root(&mut self, root: &Root) -> R<()> {
        let (json, dev);
        match root {
            Root::Ufs(part) => {
                dev = format!("/dev/{part}");
                json = Obj::new()
                    .set("kind", "dev")
                    .set("dev", dev.as_str())
                    .set("fstype", "ufs");
                let options = self
                    .root_line
                    .as_ref()
                    .map_or_else(|| "ro,noatime".to_string(), line_options);
                let argv = ["mount", "-t", "ufs", "-o", &options, &dev, ""];
                self.mount(&argv, &dev, Some(part.clone()), "/", "ufs", &options)?;
            }
            Root::Zfs(ds) => {
                json = Obj::new()
                    .set("kind", "zfs")
                    .set("dataset", ds.as_str())
                    .set("fstype", "zfs");
                let own = self
                    .datasets
                    .iter()
                    .any(|d| d.name == *ds && d.mountpoint == "/" && d.canmount != "off");
                if own {
                    self.mount(&["zfs", "mount", ds], ds, None, "/", "zfs", "ro")?;
                } else {
                    self.mount(
                        &["mount", "-t", "zfs", "-o", "ro", ds, ""],
                        ds,
                        None,
                        "/",
                        "zfs",
                        "ro",
                    )?;
                }
            }
        }
        self.root = json.build();
        let fstab = self.tree.read("/etc/fstab");
        if fstab.is_none() && self.tree.exists("/etc/fstab") {
            return refuse("config_unreadable", "this PC's /etc/fstab can't be read");
        }
        let fstab = fstab.unwrap_or_default();
        if let Some(l) = other_escape(&fstab) {
            return refuse(
                "fstab_unsure",
                format!(
                    "this PC's /etc/fstab writes a name in a way this version doesn't read: {l}.  Write a space as \\040 there, and a letter with an accent as it is"
                ),
            );
        }
        self.fstab = mounts::parse_fstab(&fstab);
        Ok(())
    }

    /// Refuses a PC whose loader is told to start another system than the
    /// one at ROOT, and says so when it starts another boot environment just
    /// once.  With everything mounted: /boot may be a file system of its own.
    fn is_the_one_started(&mut self, root: &Root) -> R<()> {
        let unsure = |why: &str| {
            refuse(
                "root_elsewhere",
                format!("it can't be told which system this PC starts: {why}"),
            )
        };
        if let Some((f, w)) = boot_config(&self.tree) {
            return unsure(&format!(
                "its first boot program reads {f}, which names something to start ({w})"
            ));
        }
        if let Some(text) = self.tree.read("/.mount.conf") {
            match self.mount_conf(root, &text) {
                Ok(None) => {}
                Ok(Some(l)) => {
                    return refuse(
                        "root_elsewhere",
                        format!(
                            "this PC's kernel goes on from {} to another root ({l} in its /.mount.conf): this version backs up only a PC that stays with the first",
                            root.says()
                        ),
                    );
                }
                Err(why) => return unsure(&why),
            }
        }
        // What the loader has set before it reads its files: the device it
        // came from, what the root pool's label has, and what `LOADER_ENV`
        // sets on one of the PC's EFI partitions.
        let own = match root {
            Root::Zfs(ds) => format!("zfs:{ds}:"),
            Root::Ufs(p) => format!("ufs:/dev/{p}"),
        };
        let mut first: Vars = vec![("currdev".into(), own.clone()), ("loaddev".into(), own)];
        first.extend(self.loader_store(root));
        let mut before = vec![(String::new(), Vec::new())];
        for (dev, env) in self.loader_envs()? {
            before.push((format!(", or {LOADER_ENV} on {dev}"), env));
        }
        let mut next = None;
        for (by, env) in before {
            let all: Vars = first.iter().chain(&env).cloned().collect();
            let loader = loaderconf::read(&self.tree, &all);
            if let Some(why) = loader.unsure.first() {
                return unsure(why);
            }
            let other = match self
                .other_boot(root, &env)
                .and_then(|o| o.map_or_else(|| self.elsewhere(root, &loader), |o| Ok(Some(o))))
            {
                Ok(o) => o,
                Err(why) => return unsure(&why),
            };
            if let Some((k, v)) = other {
                return refuse(
                    "root_elsewhere",
                    format!(
                        "this PC's loader starts the system from {v} ({k} in its /boot/loader.conf, or in another file that the loader reads{by}), but {} is what it would start without that: this version backs up only a PC that starts the usual one",
                        root.says()
                    ),
                );
            }
            next = next.or_else(|| loader.next(&self.tree));
        }
        if let Some(n) = next {
            let other = match self.elsewhere(root, &n) {
                Ok(None) => n.unsure.first().cloned(),
                Ok(Some((_, v))) => Some(v),
                Err(why) => Some(why),
            };
            if let Some(v) = other {
                self.note(format!(
                    "WARNING: this PC is set to start another system the next time, and only then (nextboot: {v}).  What is saved is {}, which it starts after that",
                    root.says()
                ));
            }
        }
        if self.tree.is_file("/boot/lua/local.lua") {
            self.note("this PC's loader runs a program of its own (/boot/lua/local.lua), which isn't read here: if that chooses the system to start, make sure that it is the one in this backup");
        }
        let Root::Zfs(ds) = root else { return Ok(()) };
        let Some((all, name)) = ds.rsplit_once('/').filter(|(p, _)| p.contains('/')) else {
            return Ok(());
        };
        let list = self.h.run(&["bectl", "-r", all, "list", "-H"]);
        if !list.ok() {
            self.note(format!(
                "whether this PC starts another boot environment the next time only (bectl activate -t) can't be told: {}",
                list.why()
            ));
            return Ok(());
        }
        let once = super::parse::tab_rows(&list.stdout)
            .into_iter()
            .find(|r| r[0] != name && r.get(1).is_some_and(|a| a.contains('T')));
        if let Some(r) = once {
            self.note(format!(
                "WARNING: this PC is set to start the boot environment {} the next time, and only then (bectl activate -t).  What is saved is {name}, which it starts after that",
                r[0]
            ));
        }
        Ok(())
    }

    /// The variable by which LOADER starts another system than the one at
    /// ROOT, and its value: `vfs.root.mountfrom`; without that, the loader
    /// takes the root from its own `rootdev` or `currdev`.  (`uefi_rootdev`
    /// counts only before its files are read: `other_boot`.)
    fn elsewhere(
        &self,
        root: &Root,
        loader: &loaderconf::Loader,
    ) -> Result<Option<(&'static str, String)>, String> {
        let from = "vfs.root.mountfrom";
        if let Some(v) = loader.get(from)? {
            return Ok((!self.names_root(root, &v)).then_some((from, v)));
        }
        for k in ["rootdev", "currdev"] {
            if let Some(v) = loader.get(k)?
                && !self.is_device(root, k, &v)?
            {
                return Ok(Some((k, v)));
            }
        }
        Ok(None)
    }

    /// The variable of `LOADER_ENV`'s ENV that makes the loader read its files
    /// from another place than ROOT, and its value.
    fn other_boot(
        &self,
        root: &Root,
        env: &[(String, String)],
    ) -> Result<Option<(&'static str, String)>, String> {
        for k in ["rootdev", "currdev", "uefi_rootdev"] {
            if let Some((_, v)) = env.iter().rfind(|(n, _)| n == k)
                && !self.is_device(root, k, v)?
            {
                return Ok(Some((k, v.clone())));
            }
        }
        Ok(None)
    }

    /// Whether V, as `vfs.root.mountfrom` has it, is ROOT.
    fn names_root(&self, root: &Root, v: &str) -> bool {
        match (root, v.split_once(':')) {
            (Root::Zfs(ds), Some(("zfs", d))) => d.trim_end_matches(':') == ds,
            (Root::Ufs(p), Some(("ufs", d))) => self.dev_of(d).as_ref() == Some(p),
            _ => false,
        }
    }

    /// Whether V, the loader's variable K, is the device that ROOT is on, in
    /// the loader's words: `zfs:DATASET:`, or `disk0p2:`.  Err: that can't be
    /// told.  The loader numbers the disks itself, so that only a PC with one
    /// disk says which one is meant.
    fn is_device(&self, root: &Root, k: &str, v: &str) -> Result<bool, String> {
        if k == "uefi_rootdev" {
            return Err(format!("its loader is told to start {v} ({k})"));
        }
        let (Root::Ufs(p), Some(d)) = (root, v.strip_prefix("disk")) else {
            return Ok(self.names_root(root, v));
        };
        let d = d.trim_end_matches(':');
        let (n, part) = d.split_at(d.find(|c: char| !c.is_ascii_digit()).unwrap_or(d.len()));
        let unsure = Err(format!(
            "its loader is told to start {v} ({k}), and which disk or partition that is can't be told here"
        ));
        let [disk] = &self.internal[..] else {
            return unsure;
        };
        match p.strip_prefix(disk.as_str()) {
            _ if part.is_empty() => unsure,
            Some(own) if own == part => {
                if n == "0" {
                    Ok(true)
                } else {
                    unsure
                }
            }
            _ => Ok(false),
        }
    }

    /// The line of /.mount.conf's TEXT that names another root than ROOT.  The
    /// kernel reads that file in the root it has mounted, and goes on to the
    /// first of its lines that it can mount (vfs_mountroot.c).
    fn mount_conf(&self, root: &Root, text: &str) -> Result<Option<String>, String> {
        for l in text.lines().map(str::trim) {
            let word = l.split_whitespace().next().unwrap_or("#");
            if word == ".ask" {
                return Err("its /.mount.conf has the kernel ask for the root (.ask)".into());
            }
            if !word.starts_with(['#', '.']) && !self.names_root(root, word) {
                return Ok(Some(l.to_string()));
            }
        }
        Ok(None)
    }

    /// The loader's variables that the label of ROOT's pool has: nextboot(8)
    /// puts its switch there, as the loader can't write to ZFS.
    fn loader_store(&self, root: &Root) -> Vars {
        let Root::Zfs(ds) = root else {
            return Vec::new();
        };
        let pool = ds.split('/').next().unwrap_or(ds);
        let o = self
            .h
            .run(&["zfsbootcfg", "-z", pool, "-n", "freebsd:nvstore", "-p"]);
        // (It fails where there is none.)
        let lines = o.stdout.lines().filter_map(|l| l.trim().split_once(" = "));
        lines.map(|(k, v)| (k.into(), v.into())).collect()
    }

    /// What `LOADER_ENV` sets, for each EFI partition of the PC with one.
    fn loader_envs(&mut self) -> R<Vec<(String, Vars)>> {
        let fat = |p: &&Found| p.contents.iter().any(|c| c.kind == "vfat");
        let efi = |p: &&Found| {
            p.field("type")
                .is_some_and(|t| t.eq_ignore_ascii_case(crate::parttable::ESP))
        };
        let internal = self
            .seen
            .iter()
            .filter(|(d, _, _)| self.internal.contains(&d.name));
        let parts: Vec<String> = internal
            .flat_map(|(_, f, _)| f.iter().filter(efi).filter(fat).map(|p| p.name.clone()))
            .collect();
        let mut out = Vec::new();
        for name in parts {
            let dev = format!("/dev/{name}");
            let here = self.mounted.iter().find(|m| m.part.as_ref() == Some(&name));
            let text = if let Some(m) = here {
                self.tree.read(&format!("{}{LOADER_ENV}", m.at))
            } else {
                let at = self.look_dir();
                let argv = ["mount", "-t", "msdosfs", "-o", "ro", &dev, &at];
                let r = self.peek(&dev, &argv, |s, dir| {
                    s.h.read(&format!("{dir}{LOADER_ENV}"))
                })?;
                match r {
                    Ok(t) => t,
                    Err(why) => {
                        self.note(format!(
                            "whether {LOADER_ENV} on {dev} makes this PC start another system can't be told: {why}"
                        ));
                        None
                    }
                }
            };
            let Some(text) = text else { continue };
            let words = text.split_whitespace().filter_map(|w| w.split_once('='));
            let env = words.map(|(k, v)| (k.to_string(), v.trim_matches('"').to_string()));
            out.push((dev, env.collect()));
        }
        Ok(out)
    }

    /// Which system it is, and whether bko-holt takes it.
    fn which_system(&mut self) -> R<()> {
        let os = tree::os_release(&self.tree).or_else(|e| refuse("system_unknown", e))?;
        let get = |k: &str| os.get(k).unwrap_or("").to_string();
        let (id, version, name) = (get("ID"), get("VERSION_ID"), get("PRETTY_NAME"));
        // (`supported` says which versions count.  It has MidnightBSD too, which
        // bko-holt dumps when it runs there; dumping it from the stick wasn't
        // built or tried, so it is refused by its name here:
        // docs/design/freebsd-stick-backup.md, section 5.)
        let known = ["freebsd", "ghostbsd", "hardenedbsd"].contains(&id.as_str());
        if !known || !crate::osrel::supported(&id, &version) {
            return refuse(
                "unsupported_system",
                format!(
                    "this PC's system is {} (ID={id}, VERSION_ID={version}): the rescue stick doesn't back up this one",
                    if name.is_empty() {
                        "of an unknown name"
                    } else {
                        &name
                    }
                ),
            );
        }
        let os = Obj::new()
            .set("id", id)
            .set("version_id", version)
            .set("pretty_name", name)
            .build();
        self.root.put("os", os);
        Ok(())
    }

    // ---- what it mounts itself -----------------------------------------------------------

    /// fstab's lines, as rc.d/mountcritlocal mounts them, or with LATE those
    /// that rc.d/mountlate does.
    fn mount_fstab(&mut self, late: bool) -> R<()> {
        for e in self.fstab.clone() {
            let has = |o: &str| e.options.split(',').any(|x| x == o);
            if has("late") != late
                || has("noauto")
                || e.file == "/"
                || e.vfstype == "swap"
                || !e.file.starts_with('/')
            {
                continue;
            }
            let ty = e.vfstype.as_str();
            if PSEUDO.contains(&ty) || e.spec.starts_with("md") {
                continue;
            }
            if NETWORK.contains(&ty) {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "network")
                        .set("name", e.spec.as_str())
                        .set(
                            "why",
                            format!("on another computer (mounted at {})", e.file),
                        )
                        .set("partial", false)
                        .build(),
                );
                continue;
            }
            let failok = has("failok");
            match ty {
                "zfs" => {
                    if !self.datasets.iter().any(|d| d.name == e.spec) {
                        if failok {
                            self.not_there(&e);
                            continue;
                        }
                        return refuse_dev(
                            "fstab_device_missing",
                            &e.spec,
                            format!(
                                "this PC's fstab mounts the ZFS dataset {} at {}, which isn't on its internal disks",
                                e.spec, e.file
                            ),
                        );
                    }
                    self.mount(
                        &["mount", "-t", "zfs", "-o", "ro", &e.spec, ""],
                        &e.spec,
                        None,
                        &e.file,
                        "zfs",
                        "ro",
                    )?;
                }
                "ufs" | "msdosfs" => self.mount_line(&e, failok)?,
                _ => {
                    return refuse_dev(
                        "fs_unhandled",
                        &e.spec,
                        format!(
                            "this PC's fstab mounts {} at {}, a file system of the type {ty}: this version doesn't back up that type",
                            e.spec, e.file
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    /// fstab's line E is `failok`, and what it names isn't here.
    fn not_there(&mut self, e: &FstabEntry) {
        self.note(format!(
            "this PC's fstab mounts {} at {} when it is there, and it isn't",
            e.spec, e.file
        ));
    }

    /// The UFS or FAT of fstab's line E.
    fn mount_line(&mut self, e: &FstabEntry, failok: bool) -> R<()> {
        let Some(part) = self.dev_of(&e.spec) else {
            if failok {
                self.not_there(e);
                return Ok(());
            }
            return refuse_dev(
                "fstab_device_missing",
                &e.spec,
                format!(
                    "this PC's fstab mounts {} at {}, and no disk here is known by that name",
                    e.spec, e.file
                ),
            );
        };
        let on = self
            .seen
            .iter()
            .find(|(d, f, _)| d.name == part || f.iter().any(|p| p.name == part));
        if let Some((d, _, _)) = on.filter(|(d, _, _)| !self.internal.contains(&d.name)) {
            return refuse_dev(
                "not_internal",
                &e.spec,
                format!(
                    "this PC's fstab mounts {} at {}, which is on {}, a USB disk or a memory card: this version backs up internal disks only.  Disconnect it if it isn't part of the system",
                    e.spec, e.file, d.path
                ),
            );
        }
        let dev = format!("/dev/{part}");
        let options = line_options(e);
        let argv = ["mount", "-t", &e.vfstype, "-o", &options, &dev, ""];
        self.mount(&argv, &dev, Some(part), &e.file, &e.vfstype, &options)
    }

    /// The datasets the system mounts at its start: the running boot
    /// environment's own (rc.d/zfsbe), then `zfs mount -a`'s.
    fn mount_datasets(&mut self, root: &Root) -> R<()> {
        let mut all = self.datasets.clone();
        all.sort_by(|a, b| a.mountpoint.cmp(&b.mountpoint));
        let mut own: Vec<(Dataset, String, bool)> = Vec::new();
        if let Root::Zfs(be) = root {
            let below = format!("/{be}/");
            for d in &all {
                let child = d
                    .name
                    .strip_prefix(be.as_str())
                    .is_some_and(|r| r.starts_with('/'));
                if !child
                    || d.canmount == "off"
                    || !d.has_path()
                    || d.mountpoint == "/"
                    || d.mountpoint == format!("/{be}")
                {
                    continue;
                }
                match d.mountpoint.strip_prefix(&below) {
                    // (Inherited from the pool: its place is below the BE.)
                    Some(rel) => own.push((d.clone(), format!("/{rel}"), true)),
                    None => own.push((d.clone(), d.mountpoint.clone(), false)),
                }
            }
        }
        for d in &all {
            let known = own.iter().any(|(o, _, _)| o.name == d.name) || self.is_root(d);
            if d.canmount == "on" && d.has_path() && !d.jailed && !known {
                own.push((d.clone(), d.mountpoint.clone(), false));
            }
        }
        own.retain(|(d, _, _)| !self.mounted.iter().any(|m| m.source == d.name));
        let Some((first, _, _)) = own.first() else {
            return Ok(());
        };
        if !tree::zfs_enabled(&self.tree) {
            return refuse_dev(
                "uncovered",
                &first.name,
                format!(
                    "this PC doesn't mount its ZFS datasets at its start (zfs_enable isn't YES in its /etc/rc.conf), {} for one: this version backs up only what the system mounts itself",
                    first.name
                ),
            );
        }
        let cached = self.pools_at_start(root);
        for (d, at, legacy) in own {
            if !cached.iter().any(|p| p == d.pool()) {
                return refuse_dev(
                    "uncovered",
                    d.pool(),
                    format!(
                        "the ZFS pool {} is on this PC's disks, but the system doesn't open it at its start (it isn't in its zpool.cache): this version backs up only what the system mounts itself",
                        d.pool()
                    ),
                );
            }
            // (`zfs mount` would follow a link out of the tree.)
            if legacy || self.tree.real_in_tree(&at) != at {
                self.mount(
                    &["mount", "-t", "zfs", "-o", "ro", &d.name, ""],
                    &d.name,
                    None,
                    &at,
                    "zfs",
                    "ro",
                )?;
            } else {
                self.mount(&["zfs", "mount", &d.name], &d.name, None, &at, "zfs", "ro")?;
            }
        }
        Ok(())
    }

    fn is_root(&self, d: &Dataset) -> bool {
        self.mounted
            .iter()
            .any(|m| m.at == "/" && m.source == d.name)
    }

    /// The pools the system opens at its start: its root's, and those of the
    /// zpool.cache that rc.d/zpool takes (the first it can read).
    fn pools_at_start(&self, root: &Root) -> Vec<String> {
        let mut out = Vec::new();
        if let Root::Zfs(ds) = root {
            out.extend(ds.split('/').next().map(str::to_string));
        }
        let cache = ["/etc/zfs/zpool.cache", "/boot/zfs/zpool.cache"]
            .iter()
            .find_map(|f| self.tree.read_bytes(f));
        out.extend(disks::cached_pools(&cache.unwrap_or_default()));
        out
    }

    // ---- what is left over -------------------------------------------------------------------

    /// Refuses a file system on the internal disks that the system doesn't
    /// mount; names it, with `allow_uncovered`.
    fn covered(&mut self) -> R<()> {
        for (name, holds) in self.holds.clone() {
            if self.mounted.iter().any(|m| m.part.as_ref() == Some(&name)) {
                continue;
            }
            let dev = format!("/dev/{name}");
            let kind = match &holds {
                Holds::Ufs => "ufs",
                Holds::Other(k) => k.as_str(),
                Holds::Unknown => {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "partition")
                            .set("name", dev.as_str())
                            .set("why", "it holds data of a kind bko-holt doesn't know")
                            .set("partial", true)
                            .build(),
                    );
                    continue;
                }
                _ => continue,
            };
            if self.o.allow_uncovered {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "partition")
                        .set("name", dev.as_str())
                        .set(
                            "why",
                            format!("it has a file system ({kind}) that this PC's system doesn't mount at its start: its files aren't saved"),
                        )
                        .set("partial", true)
                        .build(),
                );
                continue;
            }
            return refuse_dev(
                "uncovered",
                &dev,
                format!(
                    "{dev} has a file system ({kind}) that this PC's system doesn't mount at its start: this version backs up only what the system mounts itself"
                ),
            );
        }
        Ok(())
    }

    /// The datasets, volumes, boot environments and snapshots that aren't in
    /// the tree, named (docs/design/freebsd-stick-backup.md, D6).
    fn not_saved(&mut self, root: &Root) -> R<()> {
        let bes = match root {
            Root::Zfs(ds) => self.other_bes(ds),
            Root::Ufs(_) => Vec::new(),
        };
        let within =
            |d: &str, be: &str| d == be || d.strip_prefix(be).is_some_and(|r| r.starts_with('/'));
        for be in &bes {
            let sets: Vec<&Dataset> = self
                .datasets
                .iter()
                .filter(|d| within(&d.name, be))
                .collect();
            let size: u64 = sets.iter().map(|d| d.size).sum();
            let names: Vec<String> = sets.iter().map(|d| d.name.clone()).collect();
            self.unmounted.push(
                Obj::new()
                    .set("kind", "boot_environment")
                    .set("name", be.as_str())
                    .set("datasets", names)
                    .set("size_bytes", size)
                    .set(
                        "why",
                        "another boot environment: only the one the PC starts is saved",
                    )
                    .set("partial", true)
                    .build(),
            );
        }
        for d in self.datasets.clone() {
            if self.mounted.iter().any(|m| m.source == d.name)
                || bes.iter().any(|b| within(&d.name, b))
            {
                continue;
            }
            self.look_into(&d)?;
        }
        for p in self.pools.clone() {
            let list = |of: &str, cols: &str| {
                self.must(
                    "zfs_failed",
                    &["zfs", "list", "-H", "-p", "-r", "-t", of, "-o", cols, &p],
                )
            };
            let volumes = list("volume", "name,volsize,org.freebsd:swap")?;
            let snaps = super::parse::tab_rows(&list("snapshot", "name,userrefs")?);
            let held = snaps
                .iter()
                .filter(|r| !matches!(r.get(1).map(String::as_str), None | Some("0" | "-")));
            let held = held.count();
            let marks = list("bookmark", "name")?.lines().count();
            let origins = super::parse::tab_rows(&list("filesystem,volume", "name,origin")?);
            let clones = origins
                .iter()
                .filter(|r| r.get(1).is_some_and(|o| o != "-"));
            let clones = clones.count();
            for r in super::parse::tab_rows(&volumes) {
                let swap = r.get(2).is_some_and(|s| s == "on");
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "volume")
                        .set("name", r[0].as_str())
                        .set("size_bytes", r.get(1).and_then(|s| s.parse::<u64>().ok()))
                        .set("why", if swap { "a ZFS volume for swap: nothing to back up" } else { "a ZFS volume (a virtual machine's disk, say): its content isn't saved" })
                        .set("partial", !swap)
                        .build(),
                );
            }
            if !snaps.is_empty() {
                self.snapshots(&p, snaps.len());
            }
            for (kind, n, why) in [
                ("holds", held, "snapshots with a hold: neither is saved"),
                ("bookmarks", marks, "bookmarks: not saved"),
                (
                    "clones",
                    clones,
                    "clones: saved, if at all, as datasets of their own that share nothing with a snapshot",
                ),
            ] {
                if n > 0 {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", kind)
                            .set("name", p.as_str())
                            .set("count", n as u64)
                            .set("why", format!("{n} {why}"))
                            .set("partial", false)
                            .build(),
                    );
                }
            }
        }
        if tree::zfs_enabled(&self.tree) {
            // (The PC starts without them too.)
            let gone = self.pools_at_start(root);
            for p in gone.iter().filter(|p| !self.pools.contains(p)) {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "pool")
                        .set("name", p.as_str())
                        .set(
                            "why",
                            "a ZFS pool that this PC opens at its start (its zpool.cache lists it), and that isn't on its internal disks: it isn't saved",
                        )
                        .set("partial", true)
                        .build(),
                );
            }
        }
        for e in self.fstab.iter().filter(|e| e.vfstype == "swap") {
            self.unmounted.push(
                Obj::new()
                    .set("kind", "swap")
                    .set("name", e.spec.as_str())
                    .set("why", "swap: nothing to back up")
                    .set("partial", false)
                    .build(),
            );
        }
        Ok(())
    }

    /// The boot environments beside ROOT: the datasets beside it (bectl's
    /// layout, POOL/ROOT/NAME), and any other whose place is `/`.
    fn other_bes(&self, root: &str) -> Vec<String> {
        let parent = root
            .rsplit_once('/')
            .map(|(p, _)| p)
            .filter(|p| p.contains('/'));
        let mut out: Vec<String> = Vec::new();
        for d in &self.datasets {
            let beside = parent.is_some() && d.name.rsplit_once('/').map(|(p, _)| p) == parent;
            if d.name != root
                && (beside || d.mountpoint == "/")
                && !out.iter().any(|b| d.name.starts_with(&format!("{b}/")))
            {
                out.push(d.name.clone());
            }
        }
        out
    }

    /// The dataset D, which the system doesn't mount: its name, size, and
    /// whether it holds files.  (Folders alone are none: the places where
    /// others are mounted stay behind in it.)
    fn look_into(&mut self, d: &Dataset) -> R<()> {
        let look = self.look_dir();
        let argv = ["mount", "-t", "zfs", "-o", "ro,noatime", &d.name, &look];
        let no_files = self.peek(&d.name, &argv, |s, dir| s.h.only_dirs(dir))?;
        let set = if d.jailed {
            "jailed=on".to_string()
        } else if d.canmount != "on" {
            format!("canmount={}", d.canmount)
        } else {
            format!("mountpoint={}", d.mountpoint)
        };
        let (files, says) = match no_files {
            Ok(Some(true)) => (Some(false), "it holds no files".to_string()),
            Ok(Some(false)) => (Some(true), "its files aren't saved".to_string()),
            Ok(None) => (
                None,
                "its files can't be listed, and aren't saved".to_string(),
            ),
            Err(why) => (
                None,
                format!("it can't be opened to look into ({why}), and isn't saved"),
            ),
        };
        self.unmounted.push(
            Obj::new()
                .set("kind", "dataset")
                .set("name", d.name.as_str())
                .set("size_bytes", d.size)
                .set("holds_files", files)
                .set(
                    "why",
                    format!("this PC doesn't mount it at its start ({set}): {says}"),
                )
                .set("partial", files != Some(false))
                .build(),
        );
        Ok(())
    }

    /// What `dump --altroot` asks of the tree, asked here first, so that it
    /// doesn't refuse what was opened.
    fn as_dump_sees(&mut self) -> R<()> {
        let table = self.must("command_failed", &["mount", "-p"])?;
        let own = tree::own_mounts(&self.tree, mounts::parse_fstab(&table));
        let (seen, whole) = (&self.seen, &self.whole);
        if let Some(why) = tree::geli_refusal(seen, whole, &self.internal, &self.fstab) {
            return refuse("encrypted", why);
        }
        if let Err(why) = tree::names(&self.tree, &self.fstab, &own, seen, whole, &self.internal) {
            return refuse("fstab_unsure", why);
        }
        // What the dump will warn of is said here already.
        for w in self.tree.warnings() {
            self.note(w);
        }
        Ok(())
    }
}

/// Variables of the loader: names and values.
type Vars = Vec<(String, String)>;

/// Where loader.efi finds variables of its own, on the EFI partition.
const LOADER_ENV: &str = "/efi/freebsd/loader.env";

/// The file for the first boot programs of a BIOS start (gptboot,
/// gptzfsboot) that names what to start, and that word: they take options,
/// and the path of another loader or disk.
fn boot_config(sys: &Sys) -> Option<(&'static str, String)> {
    ["/boot.config", "/boot/config"].into_iter().find_map(|f| {
        let text = sys.read(f)?;
        let usual = ["/boot/loader", "/boot/zfsloader"];
        let mut words = text.split_whitespace();
        let w = words.find(|w| !w.starts_with('-') && !usual.contains(w))?;
        Some((f, w.to_string()))
    })
}

/// The line of fstab's TEXT with a name in another of vis(3)'s ways than
/// `\040`, which are all that `parse_fstab` undoes: FreeBSD takes `\s` too.
fn other_escape(text: &str) -> Option<&str> {
    let odd = |name: &str| {
        name.split('\\').skip(1).any(|r| {
            let code = r.get(..3).filter(|c| !c.starts_with('+'));
            let code = code.and_then(|c| u32::from_str_radix(c, 8).ok());
            !code.is_some_and(|c| c <= 0xff)
        })
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .find(|l| l.split_whitespace().take(2).any(odd))
}

/// What keeps the file system at TARGET busy: other mounts in it or of its
/// files (nullfs), by `mount -p`'s TABLE, and the programs with something of
/// it open, by OPEN, `fstat -m -f TARGET`'s (USER CMD PID FD MOUNT INUM ..,
/// a line a file; the current directory is `wd`).
pub(super) fn holders(table: &str, open: &str, target: &str) -> Option<String> {
    let within = |p: &str| {
        p.strip_prefix(target)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let mut by: Vec<String> = mounts::parse_fstab(table)
        .iter()
        .filter(|m| m.file != target && (within(&m.file) || within(&m.spec)))
        .map(|m| format!("{} is mounted at {}", m.spec, m.file))
        .collect();
    for l in open.lines().skip(1) {
        let w: Vec<&str> = l.split_whitespace().collect();
        // (A command's name may have spaces: the PID is the number before the
        // descriptor and the mount point.)
        let pid = (2..w.len()).find(|i| w[*i].bytes().all(|b| b.is_ascii_digit()));
        let Some(i) = pid else { continue };
        let s = format!("in use by {} (process {})", w[1..i].join(" "), w[i]);
        if !by.contains(&s) {
            by.push(s);
        }
    }
    let more = by.len().saturating_sub(5);
    by.truncate(5);
    if more > 0 {
        by.push(format!("and {more} more"));
    }
    (!by.is_empty()).then(|| by.join(", "))
}

/// The programs that have a ZFS volume below VOLUMES (zvol/POOL) open, by
/// ALL, `fstat`'s list, whose lines have a device's name.
pub(super) fn volume_holders(all: &str, volumes: &str) -> Option<String> {
    let below = format!("{volumes}/");
    let is = |l: &&str| l.split_whitespace().any(|w| w.starts_with(&below));
    let of: Vec<&str> = std::iter::once("").chain(all.lines().filter(is)).collect();
    holders("", &of.join("\n"), volumes)
}

/// The whole disks under SPEC, by the GEOM tree.
fn under(geom: &[(String, Vec<String>)], spec: &str) -> Vec<String> {
    let name = spec.strip_prefix("/dev/").unwrap_or(spec);
    let found = geom.iter().find(|(n, _)| n == name);
    found.map(|(_, d)| d.clone()).unwrap_or_default()
}

fn part_of<'s>(src: &'s FileSource, f: &Found) -> OffsetSource<'s> {
    OffsetSource {
        inner: src,
        start: f.start,
        len: f.size,
    }
}

fn unreadable<T>(dev: &str, why: &str) -> R<T> {
    refuse_dev(
        "disk_unreadable",
        dev,
        format!("the disk {dev} can't be read: {why}"),
    )
}

/// Whether PATH, the altroot, has none but plain characters: printable ASCII
/// without a space.
fn plain(path: &str) -> bool {
    path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

/// The options to mount fstab's line E with: read-only, and of its own those
/// that change what is read (ACLs and labels of UFS, the character set of
/// FAT's names).
fn line_options(e: &FstabEntry) -> String {
    let keep = |o: &&str| match e.vfstype.as_str() {
        "ufs" => ["acls", "nfsv4acls", "multilabel"].contains(o),
        _ => *o == "longnames" || ["-L=", "-D=", "-W="].iter().any(|p| o.starts_with(p)),
    };
    let mut out = vec!["ro", "noatime"];
    out.extend(e.options.split(',').filter(keep));
    out.join(",")
}
