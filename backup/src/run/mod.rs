//! `bko-backup run` (docs/design/bko-backup.md, "Run sequence", build step
//! BB6): steps 0 to 16 over the code of BB1 to BB5, each step said on
//! standard error and in the run's log.
//!
//! The sequence is written once, here, over a `Host`: what it asks of the
//! running system (the lock, the namespace, the target's mount, the dump,
//! the tree, the busy checks).  `live::System` is the machine's; a test
//! gives its own, so the whole sequence runs against a real rustic-bko and
//! a local repository without root (`tests/run_whole.rs`).
//!
//! Built here: the lock and namespace (0); preflight (1: config and state,
//! the bundle's sums, the sweep, the target mounted, the repository opened
//! and its ID, the install-ID check and open question 11's, the damage
//! mark, the busy checks); holding sleep off (2); the dump with every LUKS2
//! header kept and decision 11's keyslot rule (3); coverage (4); the tree
//! (8); the backup, partial when files couldn't be read (9); its release
//! (10); the read-back, an owed read first (11); the tag changes (12);
//! damage (13); the store's files and the logs (15).
//!
//! The snapshots (6, 10: BB8's first part, snap/): listed before anything
//! is made, the boot file systems' and small ones' listings, the locks
//! checked right before and after, btrfs snapshots, the second dump
//! compared; after the backup the snapshots removed, the listings again,
//! a third dump for what was read live, the package databases; a check
//! failed after the save tags the snapshot `inconsistent:WHAT` (open
//! question 14).
//!
//! The hooks (5, 7: BB9, hook/): the `post`s a killed run left run first
//! of all (before the sweep and the state are read); the `pre`s after
//! coverage, the `post`s right after the snapshots when nothing but a
//! boot file system is read live, else after the backup, and on every way
//! out of the run (`run`'s end, before the tree and the snapshots are
//! released); the databases found running said when their data is read
//! live and no hook covers them.
//!
//! The stick (16, BB10, stick/): after a pass, the system.json just
//! backed up written to the one rescue stick that passes stick-config.md's
//! checks (none plugged in: one line; anything else wrong: said, the
//! run's result unchanged); before the backup (8), each passing stick's
//! copy of this machine's system.json read for `layouts_since` and
//! `sequence`; a dry run says which stick it would write.  `--no-stick`
//! skips all three.
//!
//! Forget and prune (14, BB11, forget.rs): after a pass, the keep policy
//! over the group's checked snapshots, forgotten by ID, and its
//! `bko-damaged` ones once the run's own is checked; a prune when one
//! is due and no read is owed, inside step 14's items 1-6 (owed.rs), each
//! of their points asked of the `Host` (`Host::step14`).  It comes only
//! after a pass, so a full target needs `bko-backup prune` (prune.rs): a
//! backup that fails for want of room says so (`target_full`).

pub mod bundle;
pub mod busy;
pub mod check;
pub mod decide;
pub mod forget;
pub mod owed;
pub mod place;
pub mod prune;
pub mod report;

#[cfg(target_os = "linux")]
pub mod live;

use crate::config::Target;
use crate::exit::{Exit, Stop};
use crate::installid::{self, InstallId};
use crate::program::Program;
use crate::rustic::local::{Drive, LocalDrive};
use crate::rustic::{AddFile, Backup, Cache, Dumped, Glob, Repo, Rustic, Snapshot, TagChange};
use crate::snap;
use crate::state::{self, State};
use crate::store::{self, Machine, Store};
use crate::system;
use crate::tree::{self, Plan, Setup};
use bko_holt::json::Value;
use bundle::Programs;
use decide::{NewestSystem, Verdict};
use report::Report;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// rustic-bko's cache (Targets): its contents left out of the backup.
pub const CACHE: &str = "/var/cache/backotter/rustic";
/// The rescue images that backotter-get keeps, and its work folder
/// (docs/design/distribution.md, "The cache"): their contents too.
// DECISION(images-left-out): a backup holds the folder of downloaded rescue images, but not what
// is in it: a restored computer downloads them again. Alternative: back them up, over 1 GB each.
// User, 2026-12-28.
pub const IMAGES: &str = "/var/cache/backotter/images";
/// The post hooks a killed run left (Hooks; build step BB9).
pub const HOOKS_PENDING: &str = crate::hook::PENDING;
/// Where each snapshot holds its own system.json.
pub const SYSTEM_JSON_AT: &str = bko_holt::snaplayout::SYSTEM_PATH;
/// Where each snapshot holds its kept LUKS2 headers.
pub const HEADERS_AT: &str = "/.bko-holt/luks-headers";
/// The btrfs snapshots' folder, always left out (Consistency model).
pub const BTRFS_SNAP: &str = "/.bko-backup-snap";
/// The biggest kept LUKS2 header read back (bko-holt keeps 16 MiB ones).
pub const HEADER_MAX: u64 = 64 << 20;

/// Where a run keeps things.
#[derive(Debug, Clone)]
pub struct Paths {
    pub state: PathBuf,
    pub logs: PathBuf,
    /// The bundle's folder: the tarball's (place.rs), where setup installs
    /// it; a machine's command may be of the package's (`open_bundle`).
    pub bundle: PathBuf,
    pub cache: PathBuf,
    /// The run's private folder, in RAM (`/run/bko-backup/work`): the
    /// empty profile, system.json, the LUKS2 headers, the read-back's.
    pub work: PathBuf,
    /// Where the machine's folder on a local store is pinned for
    /// rustic-bko (`Machine::pin`).
    pub pin: PathBuf,
    /// The `post` hooks owed (`/run/backotter/hooks-pending`).
    pub hooks_pending: PathBuf,
}

impl Paths {
    /// The machine's own.
    pub fn system() -> Self {
        Paths {
            state: state::STATE_DIR.into(),
            logs: store::LOG_DIR.into(),
            bundle: place::LOCAL.into(),
            cache: CACHE.into(),
            work: Path::new(crate::ns::RUN_DIR).join("work"),
            pin: Path::new(crate::ns::RUN_DIR).join("machine"),
            hooks_pending: HOOKS_PENDING.into(),
        }
    }

    /// The bundle's rustic-bko, by its path.  A command starts neither
    /// program so, but its checked copy (`Host::open_bundle`).
    pub fn rustic(&self) -> PathBuf {
        self.bundle.join(bundle::RUSTIC)
    }
}

/// The command line's choices.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub dry_run: bool,
    pub no_stick: bool,
}

/// What a command starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// A run (its dry run: nothing that writes, no sweep).
    Run { dry_run: bool },
    /// `check` (`--repair` or not) and `prune`: the lock and the namespace
    /// only.
    Check,
    /// `setup`: the lock (no run while setup changes what runs follow) and
    /// the namespace (the target mounted, the machine's folder pinned).
    Setup,
    /// `status`: the namespace only, no lock, so a run going on is no
    /// reason not to tell.
    Status,
}

/// The size of the local target's file system and its free room, in
/// bytes (root's: ext4 keeps some for it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetRoom {
    pub size: u64,
    pub free: u64,
}

impl std::fmt::Display for TargetRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} free of {}",
            bko_holt::report::human(self.free),
            bko_holt::report::human(self.size)
        )
    }
}

/// What the sequence asks of the system it backs up.
pub trait Host {
    fn paths(&self) -> &Paths;
    /// Step 0 and the system's part of step 1: the lock (a second run:
    /// exit 4), automounts walked into, the namespace, the signal
    /// handlers, then for a run the sweep and Solus's ESP.
    ///
    /// # Errors
    ///
    /// Why it couldn't start.
    fn start(&mut self, how: Start, say: &mut dyn FnMut(&str)) -> Result<(), Stop>;
    /// Step 1, once the `post` hooks a killed run left have run: a killed
    /// run's snapshots swept (not in a dry run), Solus's ESP mounted.
    ///
    /// # Errors
    ///
    /// A leftover couldn't be removed.
    fn sweep(&mut self, dry: bool, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        let _ = (dry, say);
        Ok(())
    }
    /// The bundle checked, its programs copied for the whole command
    /// (`bundle::open`): the machine's is of the folder its own program is
    /// in (place.rs), and it keeps them for its mounts (`build_tree`,
    /// `take_views`), so this comes before those.
    ///
    /// # Errors
    ///
    /// Exit 1: the bundle isn't whole.  Exit 3: two are installed, and
    /// neither is this program's.  Exit 4: it was replaced since this
    /// command started.
    fn open_bundle(&mut self, say: &mut dyn FnMut(&str)) -> Result<Programs, Stop> {
        let _ = say;
        let p = self.paths();
        bundle::open(&p.bundle, &p.work)
    }
    /// Step 5: the databases running (Consistency model, Databases), for
    /// the warning of those no hook covers.
    fn databases(&mut self) -> Vec<crate::hook::db::Db> {
        Vec::new()
    }
    /// The flag SIGTERM, SIGINT and SIGHUP set (rustic-bko is stopped by
    /// it; the sequence stops at its next step).
    fn stop_flag(&self) -> Option<&'static AtomicBool>;
    /// Seconds since 1970.
    fn now(&self) -> i64;
    /// The local target's file system (UUID), mounted: where its top is;
    /// None when it isn't plugged in.  DRY: read-only.
    ///
    /// # Errors
    ///
    /// It is there but couldn't be mounted; put off (exit 4) when it stays in
    /// use, so that it can't be mounted for writing.
    fn mount_target(
        &mut self,
        uuid: &str,
        dry: bool,
        say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop>;
    /// What the machine says of the drive `mount_target` mounted (its file
    /// system UUID): its label, its disk's serial, its type and the LUKS
    /// container it is in, for system.json's `repository.drive` (the hints
    /// bko-rescue looks for the drive by when the UUID can't be looked up).
    /// A host that tells none: each null.
    fn drive_facts(&mut self, uuid: &str) -> system::DriveFacts {
        let _ = uuid;
        system::DriveFacts::default()
    }
    /// The repository's path for rustic-bko through the machine's folder M
    /// (`Machine::pin`).
    ///
    /// # Errors
    ///
    /// Why not.
    fn pin(&mut self, m: &Machine) -> Result<PathBuf, String>;
    /// The drive the local repository REPO (`pin`'s path) is on, as the
    /// checks ask it.
    fn drive(&self, repo: &Path) -> Box<dyn Drive> {
        Box::new(LocalDrive::new(repo))
    }
    /// Why the system is busy (Run step 1), one line each; none: it isn't.
    fn busy(&mut self) -> Vec<String>;
    /// Step 2: sleep, idle and the lid held off for the run.
    fn hold_awake(&mut self, say: &mut dyn FnMut(&str));
    /// Step 3: `bko_holt::dump_layout`.
    ///
    /// # Errors
    ///
    /// The dump's.
    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError>;
    fn special(&self) -> crate::special::Live;
    /// Whether the start of block device DEV is all zeros, so it holds
    /// nothing (`tree::blank::zeros`).  A host that can't tell: no.
    fn blank(&mut self, dev: &str) -> bool {
        let _ = dev;
        false
    }
    /// Step 4's check of the other disks: the lines said.
    ///
    /// # Errors
    ///
    /// Refused (exit 3): a file system on an unrecorded internal disk.
    fn others(&mut self, layout: &Value, setup: &Setup<'_>) -> Result<Vec<String>, Stop>;
    /// The live `/`'s own metadata (`snapshot_root`).
    ///
    /// # Errors
    ///
    /// Why it couldn't be read.
    fn root_meta(&self) -> Result<Value, String>;
    /// Step 8: the tree, where it is.
    ///
    /// # Errors
    ///
    /// `build::Tree::build`'s.
    fn build_tree(&mut self, plan: &Plan, say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop>;
    /// Step 10: the tree taken away; what is said.
    fn release_tree(&mut self) -> Vec<String>;
    /// Step 6's facts for the snapshot list of the tree TREE (each btrfs's
    /// room and the devices that carry its UUID, the active swap files;
    /// the room of each ZFS pool and dataset of the tree, and above one,
    /// and their keys).  A host that tells none: every btrfs and ZFS
    /// dataset is read live, said.
    fn snap_facts(&mut self, layout: &Value, tree: &Plan) -> snap::Facts {
        let _ = (layout, tree);
        snap::Facts::default()
    }
    /// Step 6: the snapshots of SP made for the run STAMP, one group after
    /// another, each said; what the tree binds from them (a host may give
    /// the views in `take_views` instead).
    ///
    /// # Errors
    ///
    /// A snapshot or a view couldn't be made (exit 1); what was made is
    /// taken away by `release_snapshots`.
    fn take_snapshots(
        &mut self,
        sp: &snap::SnapPlan,
        stamp: &str,
        say: &mut dyn FnMut(&str),
    ) -> Result<snap::Taken, Stop> {
        let _ = (stamp, say);
        if sp.groups.is_empty() {
            Ok(snap::Taken::default())
        } else {
            Err(failed("snapshot_failed", "this host makes no snapshots"))
        }
    }
    /// Step 6, once every snapshot is made and the system is checked not
    /// busy: their views (mounts and binds), what the tree binds from them
    /// (with `take_snapshots`').
    ///
    /// # Errors
    ///
    /// A view couldn't be made (exit 1); what was made is taken away by
    /// `release_snapshots`.
    fn take_views(
        &mut self,
        sp: &snap::SnapPlan,
        say: &mut dyn FnMut(&str),
    ) -> Result<snap::Taken, Stop> {
        let _ = (sp, say);
        Ok(snap::Taken::default())
    }
    /// Step 10 and every exit path: the snapshots and their views taken
    /// away (the tree first); what is said.  Again: nothing.
    fn release_snapshots(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// After `release_snapshots`: the LVM snapshots it couldn't remove
    /// (the next run's sweep does), each said.
    fn snapshots_left(&self) -> Vec<String> {
        Vec::new()
    }
    /// Whether the system's mount at FROM still has its superblock
    /// read-only (steps 6 and 10, for a `quiescent` entry).  A host that
    /// can't tell: yes.
    fn still_ro(&mut self, from: &str) -> bool {
        let _ = from;
        true
    }
    /// Step 9: the flag the watch of the run's LVM snapshots sets to stop
    /// rustic-bko (a thin pool at its ceiling, a classic snapshot
    /// overflowed); None: nothing watched.
    fn watch_flag(&self) -> Option<&'static AtomicBool> {
        None
    }
    /// Step 10, the tree released and before the snapshots are removed:
    /// the watch ended, what it found, and each classic LVM snapshot
    /// checked for its overflow.
    fn snapshot_faults(&mut self) -> snap::lvm::Faults {
        snap::lvm::Faults::default()
    }
    /// The listing (names, sizes, mtimes, ctimes) of the file system the
    /// system mounts at FROM, read live (steps 6 and 10).
    ///
    /// # Errors
    ///
    /// It can't be listed.
    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        Err(format!("{from}: this host lists nothing"))
    }
    /// The package databases' marks (`listing::package_marks` of the live
    /// `/`) for PATHS.
    fn package_marks(&mut self, paths: &[String]) -> std::collections::BTreeMap<String, String> {
        let _ = paths;
        std::collections::BTreeMap::new()
    }
    /// The local target's file system synced (`syncfs`), so a drive
    /// pulled once the run says it is done keeps what it wrote; why not,
    /// when that failed (told once: the next call may pass).  Nothing for
    /// a REST target or when no drive was found.
    fn sync_target(&self) -> Option<String> {
        None
    }
    /// The rescue sticks' machinery (stick/): none on a host that has no
    /// sticks to look for (a test's, unless it gives one).
    fn stick_media(&mut self) -> Option<&mut dyn crate::stick::Media> {
        None
    }
    /// The room on the drive `mount_target` mounted; None for a REST
    /// target, or when it can't be told.
    fn target_room(&self) -> Option<TargetRoom> {
        None
    }
    /// Of a dump's `host`, what `prune` goes by without one: `hostname`
    /// (its snapshots' group, `host_of`) and `dmi.product_uuid` (open
    /// question 11, `hardware_check`).
    fn host_facts(&self) -> Value {
        Value::Null
    }
    /// Step 14: asked at each point of items 1-6 (`owed::Point`), after
    /// the change it names is written; an error stops the run there, what
    /// was recorded left for the next run's step 11.  The machine's: a
    /// signal came (the stop flag).  A test's may stop the run at a point,
    /// as a power cut would.
    ///
    /// # Errors
    ///
    /// The run stops here.
    fn step14(&mut self, at: owed::Point) -> Result<(), Stop> {
        let _ = at;
        match self.stop_flag() {
            Some(f) if f.load(std::sync::atomic::Ordering::SeqCst) => Err(Stop::new(
                Exit::Failed,
                "interrupted",
                "stopped by a signal",
            )),
            _ => Ok(()),
        }
    }
}

/// What the run holds for its end: the machine's folder on a local store,
/// the run's log folder.
#[derive(Default)]
struct Ctx {
    machine: Option<Machine>,
    logs: Option<(store::Logs, String)>,
    /// `Host::start` returned: the run is in its own namespace, so the
    /// work folder is the run's own (none to clean up otherwise).
    started: bool,
    /// The hooks' `post`s owed, and what their `pre`s covered.
    hooks: Option<crate::hook::Session>,
    /// The databases found running (step 5), for their warning.
    dbs: Option<Dbs>,
}

/// What the databases' warning needs.
struct Dbs {
    found: Vec<crate::hook::db::Db>,
    excludes: Vec<String>,
    left_out: Vec<crate::config::LeftOut>,
    /// A dry run's: the units every hook would cover (none ran).
    would_cover: Option<Vec<String>>,
}

fn stopped(h: &dyn Host) -> Result<(), Stop> {
    match h.stop_flag() {
        Some(f) if f.load(std::sync::atomic::Ordering::SeqCst) => Err(Stop::new(
            Exit::Failed,
            "interrupted",
            "stopped by a signal",
        )),
        _ => Ok(()),
    }
}

/// The run put off: BUSY at work (`Host::busy`), and what that made fail,
/// if anything did.
fn too_busy(busy: &[String], failed: Option<&Stop>) -> Stop {
    let failed = failed.map_or_else(String::new, |e| format!(" ({})", e.text));
    Stop::new(
        Exit::Deferred,
        "busy",
        format!(
            "the system is busy: {}{failed}; the timer tries again",
            busy.join("; ")
        ),
    )
}

/// Step 1's bundle.  A package manager that is upgrading it leaves it
/// replaced in part for a moment, which fails its check: the run is then
/// put off, as for any package manager at work.  One found idle right after
/// has just ended, so the check is made once more, and that one counts.
fn run_bundle(h: &mut dyn Host, rep: &mut Report) -> Result<Programs, Stop> {
    let e = match h.open_bundle(&mut |l| rep.say(l)) {
        Err(e) if e.exit == Exit::Failed => e,
        done => return done,
    };
    let busy = h.busy();
    if !busy.is_empty() {
        return Err(too_busy(&busy, Some(&e)));
    }
    h.open_bundle(&mut |l| rep.say(l))
}

/// Why the dump gave no layout, E: a signal, or what it says.
fn dump_failed(h: &dyn Host, e: &bko_holt::DumpError) -> Stop {
    let stop = |()| decide::dump_stop(e.code, &e.message);
    stopped(h).map_or_else(|s| s, stop)
}

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// With less room than this left on the drive, a failure names it too when
/// rustic-bko gives another reason.  Not a small number: it writes some
/// packs at a time, and removes what it couldn't finish.
const HARDLY_ANY_ROOM: u64 = 256 << 20;

/// rustic-bko's failure E when the target has no room left, THEN what
/// comes of it: the cause and the way out in one line, since every later
/// run fails the same way (step 14 drops old backups only after one that
/// passed).  None: it failed for something else.
fn target_full(h: &dyn Host, o: &Opened, e: &crate::rustic::Failed, then: &str) -> Option<Stop> {
    if e.interrupted() || e.halted() {
        return None;
    }
    let room = h.target_room();
    let what = if e.no_room() {
        let full = if o.fs_uuid.is_some() {
            "the backup drive is full"
        } else {
            "the backup server is full"
        };
        room.map_or_else(
            || format!("{full}: {then}"),
            |r| format!("{full} ({r}): {then}"),
        )
    } else {
        let r = room.filter(|r| r.free < HARDLY_ANY_ROOM)?;
        format!("{e}: {then}; the backup drive has hardly any room left ({r})")
    };
    Some(failed(
        "target_full",
        format!(
            "{what}; `bko-backup prune` frees room, more with a smaller `keep` in {}",
            h.paths().state.join(state::CONFIG).display()
        ),
    ))
}

/// Linux's `O_NOFOLLOW` (store.rs's table); elsewhere nothing is run.
#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = if cfg!(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "powerpc",
    target_arch = "powerpc64"
)) {
    0o100_000
} else {
    0o400_000
};
#[cfg(not(target_os = "linux"))]
const O_NOFOLLOW: i32 = 0;

/// `bko-backup run` over H: Ok(N) when the snapshot was saved and read
/// back, N entries unreadable (exit 5 when N > 0).  REP gathers what the
/// result tells.
///
/// # Errors
///
/// Why the run stopped, its exit code with it.
pub fn run(h: &mut dyn Host, o: &Options, rep: &mut Report) -> Result<usize, Stop> {
    rep.dry_run = o.dry_run;
    let mut ctx = Ctx::default();
    // A panic in a step still takes the exit path: the secrets in RAM
    // zeroed, result.json written, the log copied.
    let done =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| steps(h, *o, rep, &mut ctx)))
            .unwrap_or_else(|p| {
                let why = p
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "?".into());
                Err(failed("panic", format!("bko-backup panicked: {why}")))
            });
    // Whatever step the run stopped at: the hooks' posts owed first (the
    // read is over, rustic-bko stopped), then the tree and the snapshots
    // taken away (none left: nothing said).
    if let Some(s) = ctx.hooks.as_mut() {
        if !s.owed.is_empty() {
            rep.say("the way out: the post hooks owed run now");
            // A panic among them stops them there; those still owed stay
            // in hooks-pending for the next run (each struck only once its
            // call ended).
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.posts(rep))).is_err() {
                let left: Vec<String> = s.owed.iter().map(|e| e.name.clone()).collect();
                rep.note(format!(
                    "bko-backup panicked running the post hooks owed: {} left in {} for the next run",
                    left.join(", "),
                    s.file.display()
                ));
            }
        }
    }
    db_warnings(&ctx, rep);
    if ctx.started {
        for l in h.release_tree() {
            rep.say(&format!("release: {l}"));
        }
        for l in h.release_snapshots() {
            rep.say(&format!("release: {l}"));
        }
    }
    finish(h, rep, &mut ctx, done)
}

/// The databases' warning (Consistency model, Databases), once the
/// capture table is known: each found running whose data was read live
/// and that no hook covers (a dry run: would cover).
fn db_warnings(ctx: &Ctx, rep: &mut Report) {
    let Some(d) = &ctx.dbs else { return };
    if rep.capture.is_empty() {
        return;
    }
    let (covered, failed) = match (&d.would_cover, &ctx.hooks) {
        (Some(c), _) => (c.clone(), Vec::new()),
        (None, Some(s)) => (s.covered.clone(), s.failed.clone()),
        (None, None) => (Vec::new(), Vec::new()),
    };
    let capture = rep.capture.clone();
    for w in crate::hook::warnings(
        &d.found,
        &capture,
        &covered,
        &failed,
        &d.excludes,
        &d.left_out,
    ) {
        rep.note(w);
    }
}

/// The run's hooks, made once: its `post`s recorded in the paths' file,
/// its stamp the log folder's name, what they write filtered of the
/// repository's password.
fn hook_session<'c>(h: &dyn Host, rep: &Report, ctx: &'c mut Ctx) -> &'c mut crate::hook::Session {
    let paths = h.paths();
    let stamp = ctx
        .logs
        .as_ref()
        .map_or_else(|| store::log_stamp(h.now()), |(_, n)| n.clone());
    ctx.hooks.get_or_insert_with(|| {
        crate::hook::Session::new(
            paths.hooks_pending.clone(),
            stamp,
            h.stop_flag(),
            crate::hook::redactor(&paths.state),
            rep.log_file(),
        )
    })
}

/// The repository as bko-holt's read-backs are given it.
pub(crate) enum HoltRepo {
    /// `--repo`.
    Arg(String),
    /// A REST login: `--repo-file`, a copy of the state's `rest-url`.
    RestUrl(PathBuf),
}

/// The repository opened, checked, and its snapshots.
pub(crate) struct Opened {
    pub r: Rustic,
    /// The bundle's programs, `r`'s among them.
    pub programs: Programs,
    pub repository_id: String,
    pub snaps: Vec<Snapshot>,
    /// The newest snapshot's own system.json, when it has one: the newest
    /// not tagged `bko-damaged` (`newest_doc_of`), whose system.json can
    /// still be read.
    pub newest_doc: Option<Value>,
    /// The snapshot `newest_doc` is of.
    pub newest_doc_of: Option<String>,
    /// The target's file system UUID (a local one).
    pub fs_uuid: Option<String>,
    /// The repository as bko-holt is given it.
    pub holt_repo: HoltRepo,
    /// The repository as system.json names it: a local one by its
    /// drive's file system and its path from the drive's top (never a
    /// path of this run's namespace, nor where a desktop mounted it).
    pub system_repo: system::Repository,
}

/// What `open_repository` opens it for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    /// A run, or `prune`: refused while the repository is marked damaged.
    Run { dry: bool },
    /// `check`: a snapshot whose system.json can't be read is passed over.
    Check,
    /// `status` and `stick`, which write nothing.
    Look,
}

/// Run step 1's target and repository: mounted (a local drive) or reached
/// (a REST server), opened with the password, its ID setup's, its newest
/// snapshot this machine's.  PROGRAMS are the bundle's, as checked.  M
/// receives the machine's folder.
#[allow(
    clippy::too_many_lines,
    reason = "Run step 1's target and repository, check by check"
)]
pub(crate) fn open_repository(
    h: &mut dyn Host,
    st: &State,
    programs: &Programs,
    opening: Opening,
    machine: &mut Option<Machine>,
    rustic_log: Option<std::fs::File>,
    say: &mut dyn FnMut(&str),
) -> Result<Opened, Stop> {
    let dry = matches!(opening, Opening::Run { dry: true } | Opening::Look);
    let paths = h.paths().clone();
    let (repo, rest, fs_uuid, system_repo) = match &st.config.target {
        Target::Local { uuid } => {
            let Some(top) = h.mount_target(uuid, dry, say)? else {
                return Err(Stop::new(
                    Exit::Deferred,
                    "target_absent",
                    format!(
                        "the backup drive (file system UUID {uuid}) isn't plugged in, or is locked; the timer tries again"
                    ),
                ));
            };
            let path = if dry {
                // Nothing made or written, but the machine's folder held
                // and checked as a run holds it, and rustic-bko given the
                // pinned path, never one a link on the drive could
                // redirect.
                let on_drive = top
                    .join(store::STORE)
                    .join(store::MACHINES)
                    .join(st.install_id.as_str())
                    .join(store::REPO);
                let none = || {
                    failed(
                        "no_repository",
                        format!(
                            "no repository at {}: run `bko-backup setup` again",
                            on_drive.display()
                        ),
                    )
                };
                let s = Store::open_existing(&top)
                    .map_err(|e| failed("store", e))?
                    .ok_or_else(none)?;
                let m = s
                    .machine_existing(&st.install_id)
                    .map_err(|e| failed("store", e))?
                    .ok_or_else(none)?;
                if m.repo().is_err() || !m.path().join(store::REPO).is_dir() {
                    return Err(none());
                }
                h.pin(&m).map_err(|e| failed("store", e))?
            } else {
                let now = bko_holt::report::rfc3339(u64::try_from(h.now()).unwrap_or(0));
                let s = Store::open(&top, &now).map_err(|e| failed("store", e))?;
                let m = s.machine(&st.install_id).map_err(|e| failed("store", e))?;
                if m.repo().is_err() || !m.path().join(store::REPO).is_dir() {
                    return Err(failed(
                        "no_repository",
                        format!(
                            "no repository at {}: run `bko-backup setup` again",
                            m.path().join(store::REPO).display()
                        ),
                    ));
                }
                let p = h.pin(&m).map_err(|e| failed("store", e))?;
                *machine = Some(m);
                p
            };
            // system.json names the drive, never the path it is mounted
            // at here (this run's namespace, or a desktop's mount).
            let drive = system::Drive::new(
                uuid,
                h.drive_facts(uuid),
                &store::repo_from_top(&st.install_id),
            );
            (
                Repo::local(path).map_err(|e| failed("store", e))?,
                false,
                Some(uuid.clone()),
                system::Repository::Drive(drive),
            )
        }
        Target::Rest { url } => (
            match st.rest_url_file() {
                Some(f) => Repo::rest_login(&f),
                None => Repo::rest(url),
            }
            .map_err(|e| failed("target", e))?,
            true,
            None,
            system::Repository::Rest { url: url.clone() },
        ),
    };
    let shown = repo.shown();
    let holt_repo = match &repo {
        Repo::Local(p) => HoltRepo::Arg(p.display().to_string()),
        Repo::Rest(u) => HoltRepo::Arg(u.clone()),
        Repo::RestLogin(_) => HoltRepo::RestUrl(st.dir.join(state::REST_URL)),
    };
    let cache = if dry || opening == Opening::Check {
        Cache::None
    } else {
        ensure_cache(&paths.cache).map_err(|e| failed("cache", e))?;
        Cache::Dir(paths.cache.clone())
    };
    state::ensure_dir(&paths.work).map_err(|e| failed("work", e))?;
    let drive = match &repo {
        Repo::Local(p) => Some(h.drive(p)),
        Repo::Rest(_) | Repo::RestLogin(_) => None,
    };
    let mut r = Rustic::new(
        programs.rustic.clone(),
        &paths.work,
        st.password_file(),
        repo,
        cache,
    )
    .map_err(|e| failed("rustic", e))?;
    if let Some(d) = drive {
        r.on_drive(d);
    }
    if let Some(f) = rustic_log {
        r.log_to(f);
    }
    if let Some(flag) = h.stop_flag() {
        r.stop_on(flag);
    }
    let version = r.gate().map_err(|e| failed("rustic_version", e))?;
    say(&format!("rustic-bko: {version}"));
    let cfg = decide::probe_result(r.probe(), &shown, rest)?;
    decide::repository_id_check(&cfg.id, &st.config.repository_id, &shown)?;
    say(&format!("repository {shown} ({})", cfg.id));
    // Before the reads below: they may need the damaged packs.
    if matches!(opening, Opening::Run { .. }) {
        // DECISION(damaged-repository-stops-runs): a repository marked damaged takes no backup
        // until `check --repair`. Alternative: go on, with a warning. User, 2026-12-14.
        if let Some(d) = owed::damage(&st.dir, &cfg.id).map_err(|e| failed("state", e))? {
            return Err(Stop::new(
                Exit::Damaged,
                "damaged",
                format!(
                    "the repository is marked damaged since {} (pack(s) {}): no run and no prune until `bko-backup check --repair`",
                    d.found,
                    d.packs.join(", ")
                ),
            ));
        }
    }
    if opening == Opening::Check {
        r.fresh().map_err(|e| failed("check_failed", e))?;
    }
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    // The newest snapshot's system.json: of the newest not tagged
    // bko-damaged (`check --repair`: its root tree may have gone with a
    // damaged pack, and its system.json with it), then older ones, then
    // the damaged ones.  One whose tree is no longer in the index (a
    // repair stopped before it tagged it) is passed over, said; so is a
    // bko-unchecked one whose system.json isn't there or doesn't parse
    // (`decide::passes_over`), unless every one read is such (then the
    // newest of them is judged); any other failure to read it stops the
    // run.  A check goes past it, said: it is there to find that damage.
    let order: Vec<&Snapshot> = snaps
        .iter()
        .rev()
        .filter(|s| !s.has_tag(decide::DAMAGED_TAG))
        .chain(
            snaps
                .iter()
                .rev()
                .filter(|s| s.has_tag(decide::DAMAGED_TAG)),
        )
        .collect();
    let mut newest = NewestSystem::NoSnapshot;
    let mut newest_doc = None;
    let mut newest_doc_of = None;
    let mut passed_over: Option<NewestSystem> = None;
    let mut unread: Option<Stop> = None;
    for s in order.iter().take(64) {
        let read = match r.dump(
            &s.id,
            SYSTEM_JSON_AT,
            bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
        ) {
            Ok(Dumped::NotInTree) => NewestSystem::Missing(s.id.clone()),
            Ok(Dumped::Bytes(b)) => {
                let parsed = String::from_utf8(b)
                    .map_err(|_| "not UTF-8".to_string())
                    .and_then(|t| bko_holt::json::parse(&t).map_err(|e| format!("{e:?}")));
                NewestSystem::Doc(s.id.clone(), parsed)
            }
            Err(e) if parse_lost_from_index(&e) => {
                say(&format!(
                    "snapshot {}'s tree is no longer in the index (a damaged pack was taken out): its system.json can't be read, an older snapshot's is",
                    s.id
                ));
                continue;
            }
            Err(e) if e.interrupted() => return Err(failed("snapshot_read", e)),
            Err(e) => {
                let e = format!("snapshot {}'s system.json can't be read ({e})", s.id);
                if opening != Opening::Check {
                    return Err(failed(
                        "snapshot_read",
                        format!("{e}: `bko-backup check --repair` looks for damage and repairs it"),
                    ));
                }
                say(&format!("{e}: an older snapshot's is read"));
                unread.get_or_insert(failed("snapshot_read", e));
                continue;
            }
        };
        if decide::passes_over(s, &read) {
            say(&format!(
                "snapshot {} is bko-unchecked and its system.json {}: an older snapshot's is read",
                s.id,
                match &read {
                    NewestSystem::Doc(_, Err(e)) => format!("can't be read ({e})"),
                    _ => "isn't there".to_string(),
                }
            ));
            passed_over.get_or_insert(read);
            continue;
        }
        if let NewestSystem::Doc(_, Ok(v)) = &read {
            newest_doc = Some(v.clone());
        }
        newest = read;
        newest_doc_of = Some(s.id.clone());
        break;
    }
    if newest_doc_of.is_none() {
        newest = decide::none_read(unread, passed_over, rest)?;
    }
    decide::install_id_check(&newest, &st.install_id)?;
    Ok(Opened {
        r,
        programs: programs.clone(),
        repository_id: cfg.id,
        snaps,
        newest_doc,
        newest_doc_of,
        fs_uuid,
        holt_repo,
        system_repo,
    })
}

/// Whether a failed `dump` says a tree or blob it needed is no longer in
/// the index (`... not found in index`): a damaged pack taken out.
pub(crate) fn parse_lost_from_index(e: &crate::rustic::Failed) -> bool {
    e.said.contains("not found in index") || e.tail.iter().any(|l| l.contains("not found in index"))
}

/// `/var/cache/backotter/rustic` and its parent, made 0700 when missing.
fn ensure_cache(cache: &Path) -> Result<(), String> {
    if let Some(parent) = cache.parent() {
        if !parent.is_dir() {
            state::ensure_dir(parent)?;
        }
    }
    if !cache.is_dir() {
        state::ensure_dir(cache)?;
    }
    Ok(())
}

/// The run's log folders: `/var/log/backotter/<stamp>/` with its
/// `run.log` and `rustic.log`.
fn open_logs(h: &dyn Host, rep: &mut Report, ctx: &mut Ctx) -> Result<std::fs::File, Stop> {
    let paths = h.paths();
    let logs = store::Logs::open(&paths.logs).map_err(|e| failed("logs", e))?;
    let name = logs
        .new_run(&store::log_stamp(h.now()))
        .map_err(|e| failed("logs", e))?;
    let dir = logs.run_path(&name);
    let open = |n: &str| {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create_new(true)
            .append(true)
            .mode(0o600)
            .open(dir.join(n))
            .map_err(|e| failed("logs", format!("{}: {e}", dir.join(n).display())))
    };
    rep.log_to(open("run.log")?, dir.clone());
    let rlog = open("rustic.log")?;
    ctx.logs = Some((logs, name));
    Ok(rlog)
}

#[allow(clippy::too_many_lines, reason = "the run sequence, step after step")]
fn steps(h: &mut dyn Host, o: Options, rep: &mut Report, ctx: &mut Ctx) -> Result<usize, Stop> {
    let dry = o.dry_run;
    // 0, and the system's part of 1.
    h.start(Start::Run { dry_run: dry }, &mut |l| rep.say(l))?;
    ctx.started = true;
    let paths = h.paths().clone();
    // 1. Preflight, first of all the post hooks a killed run left (its
    // log folder opened for them).
    let mut rlog = None;
    if paths.hooks_pending.symlink_metadata().is_ok() {
        if dry {
            rep.note(format!(
                "{} holds post hooks a killed run left: a dry run doesn't run them; the next run runs them first",
                paths.hooks_pending.display()
            ));
        } else {
            rlog = Some(open_logs(h, rep, ctx)?);
            hook_session(h, rep, ctx).run_pending(rep)?;
        }
    }
    h.sweep(dry, &mut |l| rep.say(l))?;
    let st = state::load(&paths.state)?;
    if !dry && rlog.is_none() {
        rlog = Some(open_logs(h, rep, ctx)?);
    }
    rep.say(&format!(
        "machine {}, {} recorded disk(s){}",
        st.install_id,
        st.config.disks.len(),
        if dry {
            "; dry run: nothing is written"
        } else {
            ""
        }
    ));
    if !st.config.asked_all {
        return Err(Stop::new(
            Exit::Refused,
            "old_setup",
            "this setup is from an earlier bko-backup: run `bko-backup setup` again",
        ));
    }
    st.excludes_ok()?;
    let programs = run_bundle(h, rep)?;
    let mut opened = open_repository(
        h,
        &st,
        &programs,
        Opening::Run { dry },
        &mut ctx.machine,
        rlog,
        &mut |l| rep.say(l),
    )?;
    // DECISION(busy-system-defers): while a package manager or updater works, the backup is put
    // off. Alternative: go on, or hold the package manager. User, 2026-12-14.
    let busy = h.busy();
    if !busy.is_empty() {
        return Err(too_busy(&busy, None));
    }
    stopped(h)?;
    // 2. Hold awake.
    if !dry {
        h.hold_awake(&mut |l| rep.say(l));
    }
    // 3. Dump, every LUKS2 header kept in D.
    let hdr_dir = paths.work.join("luks-headers");
    fresh_dir(&hdr_dir).map_err(|e| failed("work", e))?;
    let req = bko_holt::DumpRequest {
        compact: true,
        only: st.config.disks.clone(),
        luks: bko_holt::luksheader::Options {
            keep: vec![bko_holt::luksheader::ALL.to_string()],
            dir: Some(hdr_dir.display().to_string()),
        },
        keyboard_desktop: true,
        ..Default::default()
    };
    rep.say("reading the layout (bko-holt dump)");
    let text = h.dump(&req).map_err(|e| dump_failed(h, &e))?;
    let layout = bko_holt::json::parse(&text)
        .map_err(|e| failed("dump_failed", format!("the dump: {e:?}")))?;
    let snapshot_root = h
        .root_meta()
        .map_err(|e| failed("root_meta", format!("/: {e}")))?;
    crate::special::check(&layout, &h.special())?;
    let token_only = decide::token_only(&layout);
    if !token_only.is_empty() {
        return Err(decide::token_only_stop(&token_only));
    }
    let setup = Setup::of(&st.config);
    let judged = tree::blank::marked(layout.clone(), &mut |dev| h.blank(dev));
    // The layout the backup keeps.  It hasn't what is only open in something
    // left out: nothing would ask for the header of a volume there.
    let kept = tree::stored::stored(&judged, &setup);
    let headers = kept_headers(&kept, &hdr_dir)?;
    if !headers.is_empty() {
        rep.say(&format!(
            "LUKS2 headers kept: {}",
            header_files(&headers).join(", ")
        ));
    }
    hardware_check(&opened, &layout, h.now(), rep)?;
    // 4. Coverage.
    let plan = tree::plan(&judged, &setup)?;
    for l in setup.left_out_lines() {
        rep.note(l);
    }
    for l in &plan.said {
        rep.note(l.clone());
    }
    for l in h.others(&layout, &setup)? {
        rep.note(l);
    }
    // 5. The databases running, then the hooks' pres (none in a dry run).
    ctx.dbs = Some(Dbs {
        found: h.databases(),
        excludes: st.config.excludes.clone(),
        left_out: st.config.left_out.clone(),
        would_cover: dry.then(|| {
            st.config
                .hooks
                .iter()
                .flat_map(|k| k.covers.iter().cloned())
                .collect()
        }),
    });
    if dry {
        for l in crate::hook::refused(&st.config.hooks) {
            rep.note(format!("{l}; a run stops at it"));
        }
        for k in &st.config.hooks {
            rep.say(&format!(
                "would run hook {}{}",
                k.name,
                match (&k.pre, &k.post) {
                    (Some(_), Some(_)) => "'s pre, and its post after the snapshots or the backup",
                    (Some(_), None) => "'s pre",
                    _ => "'s post after the snapshots or the backup",
                }
            ));
        }
    } else if !st.config.hooks.is_empty() {
        rep.say(&format!(
            "the hooks' pres: {}",
            st.config
                .hooks
                .iter()
                .map(|k| k.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        hook_session(h, rep, ctx).pres(&st.config.hooks, rep)?;
    }
    stopped(h)?;
    // 6. The snapshots, listed before anything is made.
    let mut facts = h.snap_facts(&layout, &plan);
    facts.lvm.held = st
        .lvm_live
        .iter()
        .map(|l| (l.lv.clone(), l.run.clone()))
        .collect();
    let sp = snap::plan(&layout, &plan, &facts, &st.config.room);
    for l in &sp.said {
        rep.note(l.clone());
    }
    rep.capture = snap::capture(&sp, None, &std::collections::BTreeSet::new());
    stopped(h)?;
    if dry {
        for g in &sp.groups {
            rep.say(&format!("would snapshot {}", g.shown()));
        }
        for c in rep.capture.clone() {
            rep.say(&format!(
                "would back up {} ({}): {}",
                c.path,
                c.fstype,
                c.how.as_str()
            ));
        }
        rep.say(&format!("would back up into {}", opened.r.repo().shown()));
        // 14, as a real run would find it now (nothing written).
        let host = host_of(&layout, &st.install_id);
        let now = h.now();
        forget::preview(
            &opened.r,
            &st.dir,
            &opened.repository_id,
            &host,
            &st.config.keep,
            now,
            &mut |l| rep.say(l),
        );
        if !o.no_stick {
            crate::stick::cmd::dry_run(h, rep);
        }
        return Ok(0);
    }
    let window = snapshot_step(h, &sp, &req, &layout, ctx, rep)?;
    // 7. The hooks' posts, now when nothing but a boot file system (which
    // must come out unchanged) is read live; else after the backup.
    let boot: Vec<String> = sp
        .entries
        .iter()
        .filter(|e| e.listed == snap::Listed::Boot)
        .map(|e| e.path.clone())
        .collect();
    let early = crate::hook::posts_after_snapshots(
        &snap::capture(&sp, None, &std::collections::BTreeSet::new()),
        &boot,
        &window.remounted,
    );
    if let Some(s) = ctx.hooks.as_mut().filter(|s| !s.owed.is_empty()) {
        if early {
            rep.say("every file system is captured at one moment: the post hooks run now");
            s.posts(rep);
        } else {
            rep.say("file systems are read live: the post hooks run after the backup");
        }
    }
    let plan = snap::apply(&plan, &window.taken);
    // 8. The tree, and system.json in RAM (the sticks' copies read for
    // its `layouts_since` and `sequence`).
    let sticks = if o.no_stick {
        Vec::new()
    } else {
        crate::stick::cmd::copies(h, &st)
    };
    let tree_dir = h.build_tree(&plan, &mut |l| rep.say(l))?;
    let saved = backup_step(
        h,
        &st,
        &mut opened,
        &kept,
        snapshot_root,
        &tree_dir,
        &sp.top_level_paths(),
        &headers,
        &hdr_dir,
        &sticks,
        rep,
    );
    // 7, after the backup: the hooks' posts still owed.
    if let Some(s) = ctx.hooks.as_mut().filter(|s| !s.owed.is_empty()) {
        s.posts(rep);
    }
    // 10. Release: the tree, the watch's findings and the LVM snapshots'
    // overflow checked, then the snapshots.
    for l in h.release_tree() {
        rep.say(&format!("release: {l}"));
    }
    let faults = h.snapshot_faults();
    for l in h.release_snapshots() {
        rep.say(&format!("release: {l}"));
    }
    let stamp = ctx.logs.as_ref().map(|(_, n)| n.clone());
    let left = h.snapshots_left();
    let saved = lvm_faults(&st, &faults, &left, stamp.as_deref(), saved, rep);
    let SavedDoc {
        text: doc_text,
        since,
        since_unread,
        known,
    } = saved?;
    after_step(h, &sp, &window, &req, &faults, &mut opened, rep)?;
    stopped(h).map_err(|s| unchecked(rep, s.code, s.text))?;
    // 11. Read-back.
    let host = host_of(&layout, &st.install_id);
    // The drive's or server's own files, never this machine's copies.
    let cache = opened.r.use_cache(Cache::None);
    let read = readback(h, &st, &mut opened, &host, &doc_text, &headers, rep);
    opened.r.use_cache(cache);
    read?;
    // 12. Result.
    let id = rep
        .id
        .clone()
        .ok_or_else(|| failed("internal", "no snapshot"))?;
    // What was read back is on the drive before the tags call it checked,
    // and the tags are before the run does.
    synced(h, rep)?;
    let mut now = id;
    let mut snap = None;
    for t in decide::pass_tags(rep.partial) {
        let s = opened.r.tag(&now, &t).map_err(|e| {
            let stays = format!("{} stays bko-unchecked", rep.snapshot_words());
            target_full(h, &opened, &e, &stays)
                .unwrap_or_else(|| failed("tag_failed", format!("{e}; {stays}")))
        })?;
        rep.say(&format!("{t:?}: snapshot {now} is now {}", s.id));
        now.clone_from(&s.id);
        rep.id = Some(s.id.clone());
        snap = Some(s);
    }
    synced(h, rep)?;
    rep.checked = true;
    if st.layouts_since.is_none() && !since_unread {
        if let Some(s) = &snap {
            if let Some(t) = system::since_after_pass(since.as_deref(), s) {
                state::write_layouts_since(&st.dir, &opened.repository_id, &t)
                    .map_err(|e| failed("state", e))?;
            }
        }
    }
    // 14. Forget and prune.
    stopped(h)?;
    let host_now = h.now();
    // C, the snapshot tagged around the prune, is the run's own: never
    // forgotten, its ID followed through each tag change.
    let mut c = owed::Tracked {
        want: rep.first_id.clone(),
        ..Default::default()
    };
    let stepped = forget::step(
        &opened.r,
        &st.dir,
        &opened.repository_id,
        &host,
        &st.config.keep,
        host_now,
        &mut c,
        &mut |p| h.step14(p),
        &mut |l| rep.say(l),
    );
    // The snapshot's ID now (step 14's tag on it, and off, saved it anew):
    // as C's tracking left it; listed again, even after a signal, only when
    // a tag change on it failed part-way.
    if c.is_want {
        if c.unsure {
            if let Some(first) = rep.first_id.clone() {
                match opened.r.snapshots_after_stop() {
                    Ok(snaps) => {
                        let once = decide::each_once(&snaps);
                        if let Some(s) = once.iter().find(|s| s.first_id() == first) {
                            rep.id = Some(s.id.clone());
                        }
                    }
                    Err(e) => rep.note(format!(
                        "the snapshot's ID after step 14's tag change isn't known ({e}): it was first saved as {first}"
                    )),
                }
            }
        } else if let Some(id) = c.id.clone() {
            rep.id = Some(id);
        }
    }
    let stepped = stepped?;
    let inconsistent = stepped.forgotten_inconsistent;
    let damaged = stepped.forgotten_damaged;
    let copies = stepped.forgotten_copies;
    let checked_gone = stepped.forgotten.len() - inconsistent - damaged - copies;
    if checked_gone > 0 {
        rep.note(format!(
            "forgot {checked_gone} checked snapshot(s) the keep policy left out"
        ));
    }
    if copies > 0 {
        rep.note(format!(
            "forgot {copies} snapshot(s) left over by a tag change that was cut short, each a second copy of a backup"
        ));
    }
    if inconsistent > 0 {
        rep.note(format!(
            "forgot {inconsistent} inconsistent unchecked snapshot(s) over 7 days old (open question 14)"
        ));
    }
    if damaged > 0 {
        rep.note(format!(
            "forgot {damaged} bko-damaged snapshot(s) still missing blobs before the prune, this run's checked snapshot made after them (open question 19; each named in run.log)"
        ));
    }
    if stepped.pruned {
        rep.note("pruned, and the packs the prune wrote read back");
    }
    for f in stepped.failed {
        rep.note(f);
    }
    // A signal during step 14's last call: the exit path, as at any step.
    stopped(h)?;
    synced(h, rep)?;
    // 15. Store files.
    if let Some(m) = &ctx.machine {
        store_files(m, &opened, &layout, &st, &setup, &headers, rep);
    }
    // 16. Stick, only after a pass; its result never the run's.
    if o.no_stick {
        rep.say("--no-stick: no stick looked for");
    } else {
        match bko_holt::json::parse(&doc_text) {
            Ok(doc) => crate::stick::cmd::after_pass(h, &st, &doc_text, &doc, known, rep),
            Err(e) => rep.note(format!(
                "no stick written: system.json doesn't parse again ({e:?})"
            )),
        }
    }
    Ok(rep.partial)
}

/// What step 6 leaves for step 10: the snapshots' views, the first dump's
/// shape, the "before" listings and package marks.
struct Window {
    taken: snap::Taken,
    shape: snap::shape::Shape,
    before: std::collections::BTreeMap<String, snap::listing::Listing>,
    packages: Vec<String>,
    marks: std::collections::BTreeMap<String, String>,
    /// The system's read-only mounts found read-write at step 6.
    remounted: std::collections::BTreeSet<String>,
}

/// The dumps of steps 6 and 10: the first's disks, no header kept, nothing
/// measured (they are only compared).
fn dump_again(req: &bko_holt::DumpRequest) -> bko_holt::DumpRequest {
    bko_holt::DumpRequest {
        compact: true,
        only: req.only.clone(),
        keyboard_desktop: req.keyboard_desktop,
        no_sizes: true,
        ..Default::default()
    }
}

/// The package-manager locks checked again (step 6): held, exit 4 (what
/// was made is removed on the way out).
fn busy_again(h: &mut dyn Host, when: &str) -> Result<(), Stop> {
    let busy = h.busy();
    if busy.is_empty() {
        return Ok(());
    }
    Err(Stop::new(
        Exit::Deferred,
        "busy",
        format!(
            "the system is busy {when}: {}; the timer tries again",
            busy.join("; ")
        ),
    ))
}

/// A dump's layout, for a comparison.
fn dump_shape(h: &mut dyn Host, req: &bko_holt::DumpRequest) -> Result<snap::shape::Shape, Stop> {
    let text = h.dump(req).map_err(|e| dump_failed(h, &e))?;
    let v = bko_holt::json::parse(&text)
        .map_err(|e| failed("dump_failed", format!("the dump: {e:?}")))?;
    Ok(snap::shape::shape(&v))
}

/// Run step 6: the "before" listings, the locks checked, the snapshots,
/// the locks checked again, the second dump compared.
fn snapshot_step(
    h: &mut dyn Host,
    sp: &snap::SnapPlan,
    req: &bko_holt::DumpRequest,
    layout: &Value,
    ctx: &Ctx,
    rep: &mut Report,
) -> Result<Window, Stop> {
    // A read-only mount of the system's remounted read-write since the
    // dump: read live (checked again at step 10).
    let remounted: std::collections::BTreeSet<String> = sp
        .system_ro()
        .filter(|e| !h.still_ro(e.from.as_deref().unwrap_or(&e.path)))
        .map(|e| e.path.clone())
        .collect();
    let mut before = std::collections::BTreeMap::new();
    for e in sp.listed() {
        let from = e.from.as_deref().unwrap_or(&e.path);
        match h.listing(from) {
            Ok(l) => {
                before.insert(e.path.clone(), l);
            }
            Err(why) if e.listed == snap::Listed::Boot => {
                return Err(failed(
                    "boot_unlisted",
                    format!(
                        "the boot file system {} is read live and can't be listed ({why}): nothing saved",
                        e.path
                    ),
                ));
            }
            Err(why) => rep.say(&format!("{} isn't listed ({why}): read live", e.path)),
        }
    }
    busy_again(h, "right before the snapshots")?;
    let stamp = ctx
        .logs
        .as_ref()
        .map_or_else(|| store::log_stamp(h.now()), |(_, n)| n.clone());
    let taken = if sp.groups.is_empty() {
        snap::Taken::default()
    } else {
        rep.say(&format!("snapshots for run {stamp}:"));
        h.take_snapshots(sp, &stamp, &mut |l| rep.say(l))?
    };
    busy_again(h, "right after the snapshots (they are removed)")?;
    stopped(h)?;
    let views = h.take_views(sp, &mut |l| rep.say(l))?;
    let mut taken = taken;
    taken.entries.extend(views.entries);
    taken.nested.extend(views.nested);
    stopped(h)?;
    rep.say("reading the layout again (bko-holt dump)");
    let shape = snap::shape::shape(layout);
    let again = dump_shape(h, &dump_again(req))?;
    let d = snap::shape::differences(&shape, &again, None);
    if !d.is_empty() {
        return Err(failed(
            "layout_changed",
            format!(
                "the layout changed between the dump and the snapshots ({}): nothing saved; the timer tries again{}",
                d.join("; "),
                if ctx.hooks.as_ref().is_some_and(|h| h.ran_pre) {
                    " (a hook's pre ran in between: one that makes a snapshot, subvolume or LV of its own changes the layout, and fails every run)"
                } else {
                    ""
                }
            ),
        ));
    }
    // The package databases' marks after this run's own second dump, and
    // step 10's before its third: a dump reads an rpm database through rpm
    // (bko-holt's package list), which rewrites SQLite's rpmdb.sqlite-shm
    // and -wal, and would fail every live-read root on Fedora (the BB8
    // QEMU proof, fedora44).  The live read is still between them.
    let packages = sp.package_paths();
    let marks = h.package_marks(&packages);
    Ok(Window {
        taken,
        shape,
        before,
        packages,
        marks,
        remounted,
    })
}

/// Run step 10's checks, the tree and the snapshots released: the "after"
/// listings, the third dump for what was read live, the package
/// databases.  A failure tags the saved snapshot `inconsistent:WHAT`
/// (open question 14; it stays `bko-unchecked`) and fails the run; a
/// signal ends it only once the tags are written.
#[allow(
    clippy::too_many_lines,
    reason = "Run step 10's checks, one after another, then their tags"
)]
fn after_step(
    h: &mut dyn Host,
    sp: &snap::SnapPlan,
    w: &Window,
    req: &bko_holt::DumpRequest,
    faults: &snap::lvm::Faults,
    opened: &mut Opened,
    rep: &mut Report,
) -> Result<(), Stop> {
    let mut what: Vec<&str> = Vec::new();
    let mut why: Vec<String> = Vec::new();
    // A classic snapshot that overflowed after the backup read what it
    // needed from it (or the watch missed it): its reads may have failed.
    if !faults.overflowed.is_empty() {
        what.push("overflow");
        why.push(format!(
            "{} overflowed during the backup (its copy-on-write store filled up: its reads failed from then on)",
            faults.overflowed.join(", ")
        ));
    }
    let mut unchanged = std::collections::BTreeSet::new();
    for e in sp.listed() {
        let Some(b) = w.before.get(&e.path) else {
            continue;
        };
        let from = e.from.as_deref().unwrap_or(&e.path);
        let c = match h.listing(from) {
            Ok(a) => snap::listing::changes(b, &a),
            Err(x) => vec![format!("can't be listed again: {x}")],
        };
        if c.is_empty() {
            unchanged.insert(e.path.clone());
        } else if e.listed == snap::Listed::Boot {
            what.push("boot");
            why.push(format!(
                "the boot file system {} changed while it was read ({})",
                e.path,
                c.join("; ")
            ));
        } else {
            rep.say(&format!(
                "{} changed while it was read ({}): captured live",
                e.path,
                c.join("; ")
            ));
        }
    }
    let mut remounted = w.remounted.clone();
    for e in sp.system_ro() {
        if !remounted.contains(&e.path) && !h.still_ro(e.from.as_deref().unwrap_or(&e.path)) {
            remounted.insert(e.path.clone());
        }
    }
    for p in &remounted {
        rep.say(&format!(
            "{p} was mounted read-only by the system, and read-write during the run: read live"
        ));
    }
    rep.capture = snap::capture(sp, Some(&unchanged), &remounted);
    // The package databases before the third dump (it runs rpm: above).
    let packages_moved = if w.packages.is_empty() {
        Vec::new()
    } else {
        snap::listing::moved(&w.marks, &h.package_marks(&w.packages))
    };
    let scopes = sp.live_scopes();
    if !scopes.is_empty() {
        rep.say("reading the layout a third time (bko-holt dump), for what was read live");
        match dump_shape(h, &dump_again(req)) {
            Ok(again) => {
                let d = snap::shape::differences(&w.shape, &again, Some(&scopes));
                if !d.is_empty() {
                    what.push("layout");
                    why.push(format!(
                        "the layout of what was read live changed during the read ({})",
                        d.join("; ")
                    ));
                }
            }
            // It may have changed: one more finding, beside those before.
            Err(e) => {
                what.push("layout");
                why.push(format!(
                    "the layout couldn't be read a third time ({})",
                    e.text
                ));
            }
        }
    }
    if !packages_moved.is_empty() {
        what.push("packages");
        why.push(format!(
            "a package database moved while the root was read live ({})",
            packages_moved.join("; ")
        ));
    }
    what.dedup();
    if what.is_empty() {
        return Ok(());
    }
    let mut msg = why.join("; ");
    if let Some(id) = rep.id.clone() {
        let tags: Vec<String> = what.iter().map(|w| format!("inconsistent:{w}")).collect();
        let change = TagChange::Add(tags.clone());
        let mut tagged = opened.r.tag(&id, &change);
        // Stopped by the signal: made all the same, as without its tags
        // the snapshot would be kept for good.
        if tagged.is_err() && stopped(h).is_err() {
            opened.r.after_stop();
            tagged = opened.r.tag(&id, &change);
        }
        match tagged {
            Ok(s) => {
                rep.say(&format!(
                    "{}: snapshot {id} is now {}",
                    tags.join(", "),
                    s.id
                ));
                rep.id = Some(s.id);
            }
            Err(e) => msg = format!("{msg}; it couldn't be tagged {}: {e}", tags.join(", ")),
        }
    }
    let msg = format!("{msg}; {} stays bko-unchecked", rep.snapshot_words());
    stopped(h).map_err(|s| Stop::new(s.exit, s.code, format!("{}; {msg}", s.text)))?;
    Err(failed("inconsistent", msg))
}

/// Bytes zeroed when dropped (LUKS2 headers read for a comparison: no
/// copy left in freed memory, whichever way the comparison ends).
pub(crate) struct Zeroed(pub(crate) Vec<u8>);

impl std::ops::Deref for Zeroed {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}

impl Drop for Zeroed {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

/// A new, empty folder P (0700): what was there removed (a killed run's
/// leftovers in RAM), its files zeroed first.
pub(crate) fn fresh_dir(p: &Path) -> Result<(), String> {
    if p.exists() {
        zero_tree(p);
        std::fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    state::ensure_dir(p)
}

/// The plain files under P overwritten with zeros (secrets in RAM: LUKS2
/// headers, a password's copy), never through a link.
pub(crate) fn zero_tree(p: &Path) {
    let Ok(rd) = std::fs::read_dir(p) else { return };
    for e in rd.flatten() {
        let Ok(m) = e.path().symlink_metadata() else {
            continue;
        };
        if m.is_dir() {
            zero_tree(&e.path());
        } else if m.is_file() {
            zero_file(&e.path(), m.len());
        }
    }
}

pub(crate) fn zero_file(p: &Path, len: u64) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(O_NOFOLLOW)
        .open(p)
    {
        let block = vec![0u8; 1 << 16];
        let mut left = len;
        while left > 0 {
            let n = usize::try_from(left.min(block.len() as u64)).unwrap_or(block.len());
            if f.write_all(&block[..n]).is_err() {
                break;
            }
            left -= n as u64;
        }
        let _ = f.sync_all();
    }
}

/// One LUKS2 header the dump kept: its file's name in the run's header
/// folder D, and its bytes as read once, right after the dump, checked
/// against the layout's size and SHA-256 and held in memory (zeroed when
/// dropped).  The read-back (step 11) compares what the snapshot holds,
/// and what `bko-holt luks-headers` gives, with these bytes, never with
/// the file read again: a header swapped in D between the dump and
/// rustic-bko's read would otherwise be compared with itself and pass.
pub struct KeptHeader {
    pub file: String,
    bytes: Zeroed,
}

impl KeptHeader {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl std::fmt::Debug for KeptHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeptHeader({}, {} bytes)", self.file, self.bytes.len())
    }
}

/// The names of HEADERS' files.
pub fn header_files(headers: &[KeptHeader]) -> Vec<String> {
    headers.iter().map(|h| h.file.clone()).collect()
}

/// The header files the dump kept (Run step 3, decision 11): each of
/// `storage.luks_headers` in DIR, its size and SHA-256 the layout's; every
/// LUKS2 volume of the layout among them.  Each is read once and kept in
/// memory (`KeptHeader`).
///
/// # Errors
///
/// Exit 1: a header the dump didn't keep, or a file that isn't the one
/// it says.
pub fn kept_headers(layout: &Value, dir: &Path) -> Result<Vec<KeptHeader>, Stop> {
    let bad = |t: String| Stop::new(Exit::Failed, "luks_header", t);
    let list = layout.arr_at(&["storage", "luks_headers"]);
    let mut files = Vec::new();
    let mut devices = Vec::new();
    for h in list {
        let file = h.get_str("file").unwrap_or("");
        let ok = !file.is_empty()
            && !file.starts_with('.')
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !ok {
            return Err(bad(format!("the dump keeps a LUKS2 header named {file:?}")));
        }
        let p = dir.join(file);
        let bytes = Zeroed(
            std::fs::read(&p)
                .map_err(|e| bad(format!("the kept LUKS2 header {}: {e}", p.display())))?,
        );
        let sum_ok = h.get_str("sha256") == Some(bko_holt::bytes::sha256_hex(&bytes).as_str());
        if bytes.is_empty() || h.get_u64("bytes") != Some(bytes.len() as u64) || !sum_ok {
            return Err(bad(format!(
                "the kept LUKS2 header {} isn't the one the dump describes",
                p.display()
            )));
        }
        files.push(KeptHeader {
            file: file.to_string(),
            bytes,
        });
        devices.extend(h.get_str("device").map(str::to_string));
    }
    for d in tree::coverage::devices(layout) {
        if d.fstype.as_deref() == Some("crypto_LUKS") && !devices.contains(&d.name) {
            let v2 = luks_version(layout, &d.name).as_deref() == Some("2");
            if v2 {
                return Err(bad(format!(
                    "the dump didn't keep the LUKS2 header of {}: a restore couldn't give the volume back as it is",
                    tree::coverage::shown(&d)
                )));
            }
        }
    }
    Ok(files)
}

fn luks_version(layout: &Value, name: &str) -> Option<String> {
    let mut devs: Vec<&Value> = Vec::new();
    for disk in layout.arr_at(&["storage", "disks"]) {
        devs.push(disk);
        devs.extend(disk.arr_at(&["partitions"]));
    }
    for k in ["md_arrays", "dm_devices", "loop_devices", "other_devices"] {
        devs.extend(layout.arr_at(&["storage", k]));
    }
    devs.into_iter()
        .find(|d| d.get_str("name") == Some(name))
        .and_then(|d| d.str_at(&["content", "version"]))
        .map(str::to_string)
}

/// The system.json dumped as B.
fn parse_system(b: Vec<u8>) -> Result<Value, String> {
    let t = String::from_utf8(b).map_err(|_| "not UTF-8".to_string())?;
    bko_holt::json::parse(&t).map_err(|e| format!("{e:?}"))
}

/// Open question 11: the newest snapshot's hardware against this
/// machine's.  New hardware is said; hardware that alternates is refused.
fn hardware_check(o: &Opened, layout: &Value, now: i64, rep: &mut Report) -> Result<(), Stop> {
    let this = layout
        .str_at(&["host", "dmi", "product_uuid"])
        .map(str::to_string);
    let dmi_of = |doc: &Value| {
        doc.str_at(&["machine", "dmi", "system_uuid"])
            .map(str::to_string)
    };
    let newest = o
        .newest_doc_of
        .as_ref()
        .and_then(|id| o.snaps.iter().find(|s| &s.id == id));
    let (Some(this), Some(newest), Some(doc)) = (this, newest, o.newest_doc.as_ref()) else {
        return Ok(());
    };
    let theirs = dmi_of(doc);
    if theirs
        .as_deref()
        .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case(&this))
    {
        return Ok(());
    }
    // Only when the newest differs: the snapshots of the last 30 days.
    let now_u = u64::try_from(now).unwrap_or(0);
    let since = now_u.saturating_sub(installid::ALTERNATING_WINDOW_SECS);
    let mut machines = vec![installid::SnapshotMachine {
        time: u64::try_from(newest.utc.0).unwrap_or(0),
        dmi_uuid: theirs,
    }];
    let mut skipped = Vec::new();
    for s in o.snaps.iter().rev().filter(|s| s.id != newest.id).take(64) {
        let t = u64::try_from(s.utc.0).unwrap_or(0);
        if t < since {
            break;
        }
        match o.r.dump(
            &s.id,
            SYSTEM_JSON_AT,
            bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
        ) {
            Ok(Dumped::Bytes(b)) => {
                let doc = parse_system(b)
                    .inspect_err(|e| skipped.push(format!("{} ({e})", s.id)))
                    .ok();
                machines.push(installid::SnapshotMachine {
                    time: t,
                    dmi_uuid: doc.as_ref().and_then(dmi_of),
                });
            }
            Ok(Dumped::NotInTree) => {}
            Err(e) => skipped.push(format!("{} ({e})", s.id)),
        }
    }
    if !skipped.is_empty() {
        rep.note(format!(
            "the check whether two machines share this repository skipped {} backup{} whose system.json can't be read: {}",
            skipped.len(),
            if skipped.len() == 1 { "" } else { "s" },
            skipped.join(", ")
        ));
    }
    match installid::hardware(Some(&this), &machines, now_u) {
        installid::Hardware::Same => Ok(()),
        installid::Hardware::Replaced => {
            rep.note(format!(
                "new hardware under this install ID (the newest backup's DMI UUID isn't this machine's {this}): taken as this machine replaced"
            ));
            Ok(())
        }
        installid::Hardware::Alternating => Err(Stop::new(
            Exit::Refused,
            "two_machines",
            "two machines share this repository (their backups alternate): `bko-backup setup --new-id` on one",
        )),
    }
}

/// The snapshots' host (`--host`): the dump's host name, else the install
/// ID.
pub fn host_of(layout: &Value, id: &InstallId) -> String {
    layout
        .str_at(&["host", "hostname"])
        .filter(|h| !h.is_empty() && !h.chars().any(|c| c.is_control() || c == ','))
        .map_or_else(|| id.as_str().to_string(), str::to_string)
}

/// Run step 9's excludes and tags: setup's folders (their contents, each
/// tagged `excluded:PATH`), the contents of the cache and of `IMAGES` (no
/// tag: the user didn't choose them), `/.bko-backup-snap` and the one in
/// each btrfs top level the tree has at TOPS (its snapshot, made after the
/// run's folder, holds the folder), and an existing `/.bko-holt` whole (the
/// B6 rule: the layout has no raw volumes, which special.rs refuses; its own
/// files go in by `--add-file`).
pub fn excludes(
    cfg_excludes: &[String],
    cache: &Path,
    tree: &Path,
    tops: &[String],
) -> (Vec<Glob>, Vec<String>) {
    let mut globs = Vec::new();
    let mut tags = Vec::new();
    for e in cfg_excludes {
        globs.push(Glob::Contents(e.clone()));
        tags.push(format!("excluded:{e}"));
    }
    if let Some(c) = cache.to_str() {
        globs.push(Glob::Contents(c.to_string()));
    }
    globs.push(Glob::Contents(IMAGES.into()));
    globs.push(Glob::Whole(BTRFS_SNAP.into()));
    for t in tops {
        let g = format!("{}{BTRFS_SNAP}", t.trim_end_matches('/'));
        if g != BTRFS_SNAP {
            globs.push(Glob::Whole(g));
        }
    }
    if tree.join(".bko-holt").symlink_metadata().is_ok() {
        globs.push(Glob::Whole("/.bko-holt".into()));
    }
    (globs, tags)
}

/// What the backup step leaves for the steps after it.
struct SavedDoc {
    /// system.json's text, as saved.
    text: String,
    /// The `layouts_since` it carries.
    since: Option<String>,
    /// The checked backups may have an earlier one that couldn't be read:
    /// the state gets none from this run, so that a later one can read it.
    since_unread: bool,
    /// The largest `sequence` this machine knew before the run without the
    /// sticks' copies: the state's, and those of the system.json files read
    /// from the repository.
    known: u64,
}

/// Run step 10's LVM part, once the snapshots are removed: a thin pool
/// that reached its ceiling holds its LVs live until setup (state's
/// `lvm-live`, the run's STAMP named), and with SAVED failed (the watch
/// stopped rustic-bko, nothing saved) the run fails naming it; a classic
/// snapshot that overflowed fails it naming that (F6).  A backup that was
/// saved goes on (an overflow tags it in `after_step`).
fn lvm_faults(
    st: &State,
    f: &snap::lvm::Faults,
    left: &[String],
    stamp: Option<&str>,
    saved: Result<SavedDoc, Stop>,
    rep: &mut Report,
) -> Result<SavedDoc, Stop> {
    for l in &f.said {
        rep.note(l.clone());
    }
    let mut held_note = String::new();
    if !f.ceiling.is_empty() {
        let mut held = st.lvm_live.clone();
        for c in &f.ceiling {
            if !held.iter().any(|h| h.lv == c.lv) {
                held.push(state::HeldLv {
                    lv: c.lv.clone(),
                    path: c.path.clone(),
                    pool: c.pool.clone(),
                    run: stamp.map_or_else(|| "00000000-000000".to_string(), str::to_string),
                    why: c.why.clone(),
                });
            }
        }
        let lvs: Vec<String> = f
            .ceiling
            .iter()
            .map(|c| format!("{} ({})", c.lv, c.path))
            .collect();
        held_note = match state::write_lvm_live(&st.dir, &held) {
            Ok(()) => format!(
                "{} {} read live from now on, until `bko-backup setup` is run again",
                lvs.join(", "),
                if lvs.len() == 1 { "is" } else { "are" }
            ),
            Err(e) => format!(
                "{} couldn't be held live for the next runs ({e}): their snapshots are tried again",
                lvs.join(", ")
            ),
        };
        let pools: Vec<String> = f
            .ceiling
            .iter()
            .map(|c| format!("the thin pool {} ({})", c.pool, c.why))
            .fold(Vec::new(), |mut v, p| {
                if !v.contains(&p) {
                    v.push(p);
                }
                v
            });
        let removed = if left.is_empty() {
            "the snapshot was removed".to_string()
        } else {
            format!(
                "{} couldn't be removed (the next run's sweep removes {})",
                left.join(", "),
                if left.len() == 1 { "it" } else { "them" }
            )
        };
        rep.note(format!(
            "{} reached the ceiling ({}%) while the run's snapshot held blocks in it: {removed}; {held_note}",
            pools.join(", "),
            st.config.room.thin_stop_pct
        ));
    }
    match saved {
        Ok(s) => Ok(s),
        Err(e) if !f.ceiling.is_empty() => Err(Stop::new(
            Exit::Failed,
            "thin_ceiling",
            format!(
                "the backup was stopped: {} reached {}% while the run's snapshot held blocks in it (a full pool would fail the system's own writes); nothing saved; {held_note} ({})",
                f.ceiling
                    .iter()
                    .map(|c| format!(
                        "the thin pool {} of {} ({}: {})",
                        c.pool, c.lv, c.path, c.why
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                st.config.room.thin_stop_pct,
                e.text
            ),
        )),
        Err(e) if !f.overflowed.is_empty() => Err(Stop::new(
            Exit::Failed,
            "snapshot_overflow",
            format!(
                "{} overflowed during the backup (its copy-on-write store filled up); nothing saved ({})",
                f.overflowed.join(", "),
                e.text
            ),
        )),
        Err(e) => Err(e),
    }
}

/// Steps 8 (system.json) and 9 (the backup), the tree built.  The doc's
/// text and the `layouts_since` it carries.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "steps 8 and 9, as the spec lists them"
)]
fn backup_step(
    h: &dyn Host,
    st: &State,
    o: &mut Opened,
    layout: &Value,
    snapshot_root: Value,
    tree_dir: &Path,
    tops: &[String],
    headers: &[KeptHeader],
    hdr_dir: &Path,
    sticks: &[Value],
    rep: &mut Report,
) -> Result<SavedDoc, Stop> {
    let paths = h.paths();
    let host = host_of(layout, &st.install_id);
    let carried = decide::carried(&o.snaps, &host, st.layouts_since.is_some(), &mut |s| {
        if Some(&s.id) == o.newest_doc_of.as_ref() {
            return Ok(o.newest_doc.clone());
        }
        match o.r.dump(
            &s.id,
            SYSTEM_JSON_AT,
            bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
        ) {
            Ok(Dumped::Bytes(b)) => parse_system(b).map(Some),
            Ok(Dumped::NotInTree) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    });
    // (A read that a signal ended is no damage.)
    stopped(h)?;
    let known = [
        o.newest_doc.as_ref().and_then(system::sequence_of),
        carried.sequence,
    ]
    .into_iter()
    .flatten()
    .fold(st.sequence, u64::max);
    let seen = sticks.iter().filter_map(system::sequence_of);
    let sequence = system::next_sequence(known, seen).map_err(|e| failed("sequence", e))?;
    let since = system::earliest(
        [st.layouts_since.clone(), carried.since.clone()]
            .into_iter()
            .chain(
                sticks
                    .iter()
                    .map(|v| system::stick_since(v, &o.repository_id)),
            ),
    );
    for (id, e) in &carried.unread {
        rep.note(format!(
            "the checked backup {id}'s system.json can't be read ({e}): {}; `bko-backup check --repair` looks for damage and repairs it",
            if since.is_some() {
                "the time since which the backups hold their own disk layout was found elsewhere"
            } else {
                "the time since which the backups hold their own disk layout isn't known now, so this backup doesn't say it, and the next run looks for it again"
            }
        ));
    }
    let since_unread = since.is_none() && !carried.unread.is_empty();
    let repository = o.system_repo.clone();
    if let system::Repository::Drive(d) = &repository {
        rep.say(&format!(
            "system.json names the backup drive by its {}, the repository at {} on it: the rescue stick finds the drive by them",
            d.words(),
            d.path
        ));
    }
    let doc = system::build(&system::Inputs {
        layout,
        install_id: &st.install_id,
        sequence,
        written: u64::try_from(h.now()).unwrap_or(0),
        written_by: system::written_by(),
        repository,
        repository_id: o.repository_id.clone(),
        snapshot_root: Some(snapshot_root),
        capture: rep.capture.clone(),
        at_setup: st.config.keyboard_at_setup.as_ref(),
        layouts_since: since.clone(),
        since_unread,
        password_hint: st.config.password_hint.clone(),
    })
    .map_err(|e| failed("system_json", e))?;
    let text = system::render(&doc).map_err(|e| failed("system_json", e))?;
    state::write_file(&paths.work, "system.json", text.as_bytes())
        .map_err(|e| failed("work", e))?;
    let (globs, mut tags) = excludes(&st.config.excludes, &paths.cache, tree_dir, tops);
    // This tool's own (step 14's keep policy counts these alone).
    tags.insert(0, decide::OWN_TAG.to_string());
    let mut add_files = vec![AddFile {
        at: SYSTEM_JSON_AT.into(),
        file: paths.work.join("system.json"),
    }];
    for h in headers {
        add_files.push(AddFile {
            at: format!("{HEADERS_AT}/{}", h.file),
            file: hdr_dir.join(&h.file),
        });
    }
    rep.say(&format!(
        "backing up into {} (sequence {sequence})",
        o.r.repo().shown()
    ));
    o.r.halt_on(h.watch_flag());
    let saved = o.r.backup(&Backup {
        tree: tree_dir.to_path_buf(),
        host,
        tags,
        globs,
        add_files,
    });
    o.r.halt_on(None);
    let saved = saved.map_err(|e| {
        if e.halted() {
            Stop::new(
                Exit::Failed,
                "halted",
                format!(
                    "stopped during the backup by the watch of its snapshots: nothing saved ({e})"
                ),
            )
        } else if e.interrupted() {
            Stop::new(
                Exit::Failed,
                "interrupted",
                format!("stopped during the backup: nothing saved ({e})"),
            )
        } else {
            target_full(h, o, &e, "nothing saved").unwrap_or_else(|| {
                Stop::new(Exit::Failed, "backup_failed", format!("{e}: nothing saved"))
            })
        }
    })?;
    rep.first_id = Some(saved.snapshot.id.clone());
    rep.id = Some(saved.snapshot.id.clone());
    rep.say(&format!(
        "saved snapshot {} (bko-unchecked)",
        saved.snapshot.id
    ));
    if let Err(e) = state::write_sequence(&st.dir, sequence) {
        rep.say(&format!("the state's sequence couldn't be written: {e}"));
    }
    if saved.parent_warnings > 0 {
        rep.note(format!(
            "{} file(s) of the parent snapshot had blobs no longer in the index: read again whole (nothing left out)",
            saved.parent_warnings
        ));
    }
    if saved.partial {
        let n = saved
            .unreadable()
            .max(usize::try_from(saved.snapshot.error_count).unwrap_or(usize::MAX))
            .max(1);
        rep.partial = n;
        rep.unreadable.clone_from(&saved.warnings);
        rep.say(&format!(
            "PARTIAL: {n} entr{} couldn't be read:",
            if n == 1 { "y" } else { "ies" }
        ));
        for w in &saved.warnings {
            rep.say(&format!("  {w}"));
        }
    }
    Ok(SavedDoc {
        text,
        since,
        since_unread,
        known,
    })
}

/// The read-back's Stop: the run failed, the snapshot stays unchecked.
fn unchecked(rep: &Report, code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(
        Exit::Failed,
        code,
        format!("{why}; {} stays bko-unchecked", rep.snapshot_words()),
    )
}

/// `unchecked` for a rustic-bko call that failed: `interrupted` when a signal
/// stopped it (or the stop flag kept it from starting), so `status` shows the
/// real cause.
fn unchecked_call(rep: &Report, e: &crate::rustic::Failed) -> Stop {
    if e.interrupted() {
        unchecked(rep, "interrupted", format!("stopped by a signal: {e}"))
    } else {
        unchecked(rep, "readback_failed", e)
    }
}

/// Run step 11.  Its first list of the snapshots is the first since the save:
/// step 10 has tagged what it found by now, whatever becomes of the list.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "Run step 11's reads, one after another"
)]
fn readback(
    h: &mut dyn Host,
    st: &State,
    o: &mut Opened,
    host: &str,
    doc_text: &str,
    headers: &[KeptHeader],
    rep: &mut Report,
) -> Result<(), Stop> {
    let paths = h.paths().clone();
    let stop = h.stop_flag();
    let id = rep
        .id
        .clone()
        .ok_or_else(|| failed("internal", "no snapshot"))?;
    rep.say("reading the backup back");
    o.r.fresh()
        .map_err(|e| unchecked(rep, "readback_failed", e))?;
    o.snaps = o.r.snapshots().map_err(|e| unchecked_call(rep, &e))?;
    let paid = owed::pay(&o.r, &st.dir, &o.repository_id, &o.snaps, &mut |l| {
        rep.say(l);
    })?;
    o.snaps = o.r.snapshots().map_err(|e| unchecked_call(rep, &e))?;
    let mut share = None;
    if paid == owed::Paid::Packs {
        let c = decide::newest_checked(&o.snaps, host, Some(&id)).map(|s| s.id.clone());
        let next = owed::next_share(&st.dir, &o.repository_id).unwrap_or_else(|e| {
            rep.say(&format!(
                "the state's read-share can't be used ({e}): the share of the old packs read is the weekday's"
            ));
            None
        });
        let next = next.unwrap_or_else(|| decide::iso_weekday(h.now()));
        let read = decide::read_plan(c.as_deref(), next);
        share = c.map(|_| next);
        rep.say(&format!("check of {id}: {read:?}"));
        let checked =
            o.r.check(std::slice::from_ref(&id), read)
                .map_err(|e| unchecked(rep, "readback_failed", e))?;
        match decide::verdict(&checked) {
            Verdict::Passed => rep.say("its data read back"),
            Verdict::Damaged(p) => {
                return Err(owed::mark_damaged(
                    &o.r,
                    &st.dir,
                    &o.repository_id,
                    &p,
                    "the read-back",
                    &mut |l| rep.say(l),
                ));
            }
            Verdict::NotIndexed(p) | Verdict::Failed(p) => {
                return Err(unchecked(
                    rep,
                    "readback_failed",
                    format!("the check failed: {}", p.join("; ")),
                ));
            }
        }
    }
    // The tool's own files, byte for byte.
    match o.r.dump(
        &id,
        SYSTEM_JSON_AT,
        bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
    ) {
        Ok(Dumped::Bytes(b)) if b == doc_text.as_bytes() => {}
        Ok(_) => {
            return Err(unchecked(
                rep,
                "system_json_mismatch",
                format!("the snapshot's {SYSTEM_JSON_AT} isn't the one backed up"),
            ));
        }
        Err(e) => return Err(unchecked(rep, "readback_failed", e)),
    }
    // Against the copies read right after the dump, never the files
    // again (`KeptHeader`).
    for h in headers {
        let f = &h.file;
        match o.r.dump(&id, &format!("{HEADERS_AT}/{f}"), HEADER_MAX) {
            Ok(Dumped::Bytes(b)) => {
                let b = Zeroed(b);
                let same = b.as_slice() == h.bytes();
                if !same {
                    return Err(unchecked(
                        rep,
                        "header_mismatch",
                        format!(
                            "the snapshot's LUKS2 header {HEADERS_AT}/{f} isn't the one backed up"
                        ),
                    ));
                }
            }
            Ok(Dumped::NotInTree) => {
                return Err(unchecked(
                    rep,
                    "header_mismatch",
                    format!("the snapshot has no {HEADERS_AT}/{f}"),
                ));
            }
            Err(e) => return Err(unchecked(rep, "readback_failed", e)),
        }
    }
    // As a restore reads it: bko-holt snapshot-layout, luks-headers.
    let rb = paths.work.join("readback");
    fresh_dir(&rb).map_err(|e| unchecked(rep, "readback_failed", e))?;
    let copy = |from: &Path, name: &str| -> Result<String, Stop> {
        let b = Zeroed(std::fs::read(from).map_err(|e| unchecked(rep, "readback_failed", e))?);
        state::write_file(&rb, name, b.as_slice())
            .map_err(|e| unchecked(rep, "readback_failed", e))?;
        Ok(rb.join(name).display().to_string())
    };
    let pw = copy(&st.password_file(), "password")?;
    // A REST login never in bko-holt's argv: the file's path.
    let repo = match &o.holt_repo {
        HoltRepo::Arg(r) => ["--repo".to_string(), r.clone()],
        HoltRepo::RestUrl(f) => ["--repo-file".to_string(), copy(f, state::REST_URL)?],
    };
    // The checked copies: bko-holt starts the archiver by the path it is
    // given, which must be the program checked too.
    let Programs { holt, rustic, .. } = o.programs.clone();
    let sysid = system::system_id(&st.install_id);
    let common = || -> Vec<String> {
        vec![
            repo[0].clone(),
            repo[1].clone(),
            "--password-file".into(),
            pw.clone(),
            "--snapshot".into(),
            id.clone(),
            "--archiver".into(),
            rustic.start().display().to_string(),
            "--json".into(),
        ]
    };
    let mut args = vec![
        "snapshot-layout".to_string(),
        rb.join("layout.json").display().to_string(),
    ];
    args.extend(common());
    args.push("--install-id".into());
    args.push(sysid);
    holt_call(&holt, &args, stop, rep)?;
    if !headers.is_empty() {
        let fetched = rb.join("luks-headers");
        let mut args = vec![
            "luks-headers".to_string(),
            rb.join("layout.json").display().to_string(),
            fetched.display().to_string(),
        ];
        args.extend(common());
        holt_call(&holt, &args, stop, rep)?;
        for h in headers {
            let f = &h.file;
            let a = Zeroed(
                std::fs::read(fetched.join(f)).map_err(|e| unchecked(rep, "header_mismatch", e))?,
            );
            if a.as_slice() != h.bytes() {
                return Err(unchecked(
                    rep,
                    "header_mismatch",
                    format!("bko-holt luks-headers gave another {f}"),
                ));
            }
        }
    }
    rep.say("read back as a restore reads it (bko-holt snapshot-layout)");
    // All of it passed: the next run reads the next share.
    if let Some(n) = share {
        if let Err(e) = owed::share_read(&st.dir, &o.repository_id, n) {
            rep.note(format!(
                "the state's read-share couldn't be written ({e}): the next run may read the same share of the old packs"
            ));
        }
    }
    Ok(())
}

/// One bko-holt read-back call: it must exit 0.
fn holt_call(
    holt: &Program,
    args: &[String],
    stop: Option<&AtomicBool>,
    rep: &mut Report,
) -> Result<(), Stop> {
    let shown = format!("bko-holt {}", args.first().map_or("", String::as_str));
    // rustic-bko's own switch, which bko-holt hands on.
    let env = [("RUSTIC_NO_CACHE", "true")];
    let hour = std::time::Duration::from_secs(3600);
    let out = crate::tool::run_stoppable(holt, args, &env, hour, stop)
        .map_err(|e| unchecked(rep, "readback_failed", format!("{shown}: {e}")))?;
    if !out.ok() {
        let mut why = out.why(&shown);
        if let Some(t) = bko_holt::json::parse(out.stdout.trim()).ok().and_then(|v| {
            v.get_str("text")
                .or_else(|| v.get_str("message"))
                .map(str::to_string)
        }) {
            why = format!("{why} ({t})");
        }
        return Err(unchecked(rep, "readback_failed", why));
    }
    Ok(())
}

/// Step 15: backups.txt from the repository, and the machine's README.txt
/// once a checked snapshot exists.  Said, never failed: the backup is
/// checked whatever these do.
fn store_files(
    m: &Machine,
    o: &Opened,
    layout: &Value,
    st: &State,
    setup: &Setup<'_>,
    headers: &[KeptHeader],
    rep: &mut Report,
) {
    let snaps = match o.r.snapshots() {
        Ok(s) => s,
        Err(e) => {
            rep.say(&format!("backups.txt not written: {e}"));
            return;
        }
    };
    if let Err(e) = m.write_backups_txt(&snaps) {
        rep.say(&format!("backups.txt not written: {e}"));
    }
    let host = host_of(layout, &st.install_id);
    let Some(checked) = decide::newest_checked(&snaps, &host, None) else {
        return;
    };
    let newest = snaps.last().filter(|s| s.id != checked.id);
    let disks = store::readme_disks(layout);
    let left_out = setup.left_out_lines();
    let encrypted = tree::coverage::devices(layout)
        .iter()
        .any(|d| d.fstype.as_deref() == Some("crypto_LUKS"))
        || layout
            .arr_at(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .any(|d| {
                d.get_str("encryption")
                    .is_some_and(|e| !matches!(e, "off" | "none" | "-"))
            });
    let text = store::readme(&store::Readme {
        hostname: layout.str_at(&["host", "hostname"]).unwrap_or(""),
        os: layout.str_at(&["os", "pretty_name"]).unwrap_or(""),
        install_id: &st.install_id,
        fs_uuid: o.fs_uuid.as_deref().unwrap_or(""),
        checked,
        newest,
        disks: &disks,
        encrypted,
        luks_headers: !headers.is_empty(),
        // Setup records whether it made recovery words (Setup step 8).
        recovery_key: st.config.recovery_key,
        left_out: &left_out,
    });
    if let Err(e) = m.write_readme(&text) {
        rep.say(&format!("README.txt not written: {e}"));
    }
}

/// The run's Stop when the drive couldn't be synced (E, `sync_target`'s).
fn unsynced(rep: &Report, e: &str) -> Stop {
    let left = if rep.checked {
        format!(
            "{} is checked, but what the run changed after that may not be on it",
            rep.snapshot_words()
        )
    } else {
        format!(
            "what the run wrote last may not be on it, so {} doesn't count as checked",
            rep.snapshot_words()
        )
    };
    failed("sync_failed", format!("{e}; {left}"))
}

/// The local drive synced, and the run failed when it couldn't be: a drive
/// that dropped out after the last read is found out here alone.
fn synced(h: &dyn Host, rep: &Report) -> Result<(), Stop> {
    h.sync_target().map_or(Ok(()), |e| Err(unsynced(rep, &e)))
}

/// Every exit path: the run's secrets in RAM zeroed and removed, the
/// drive synced (a pass that couldn't be isn't one), the result in the
/// log, the log copied to the store, both pruned.  How the run ended.
fn finish(
    h: &dyn Host,
    rep: &mut Report,
    ctx: &mut Ctx,
    done: Result<usize, Stop>,
) -> Result<usize, Stop> {
    let work = h.paths().work.clone();
    // Only the run's own work folder, in its namespace: a run that never
    // started has none (and the host's /run/bko-backup isn't its own).
    if ctx.started {
        for d in ["luks-headers", "readback"] {
            let p = work.join(d);
            if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                zero_tree(&p);
                let _ = std::fs::remove_dir_all(&p);
            }
        }
        let sj = work.join("system.json");
        if let Ok(m) = sj.symlink_metadata() {
            if m.is_file() {
                zero_file(&sj, m.len());
            }
            let _ = std::fs::remove_file(&sj);
        }
    }
    // What the run wrote is on the drive before it says so.
    let done = match h.sync_target() {
        Some(e) if done.is_ok() && !rep.dry_run => Err(unsynced(rep, &e)),
        Some(e) => {
            rep.note(e);
            done
        }
        None => done,
    };
    let line = report::last_line(rep, &done);
    rep.say(&line);
    let Some((logs, name)) = ctx.logs.take() else {
        return done;
    };
    let dir = logs.run_path(&name);
    // Said, never failed: the backup is what it is without it.
    let doc = report::run_doc(rep, &done).pretty();
    if let Err(e) = logs.write_result(&name, doc.as_bytes()) {
        rep.note(format!(
            "this run's result couldn't be written ({e}): `bko-backup status` won't know how the run ended, which the line above says"
        ));
    }
    if let Some(m) = &ctx.machine {
        match m.logs() {
            Ok(store_logs) => {
                if let Err(e) = store_logs.copy_run(&dir) {
                    rep.say(&format!("the log wasn't copied to the store: {e}"));
                }
                if let Err(e) = store_logs.prune(store::LOGS_KEPT, &name) {
                    rep.note(format!("old logs in the store weren't deleted: {e}"));
                }
            }
            Err(e) => rep.say(&format!("the store's logs/: {e}")),
        }
    }
    if let Err(e) = logs.prune(store::LOGS_KEPT, &name) {
        rep.note(format!("old logs weren't deleted: {e}"));
    }
    if ctx.machine.is_some() {
        // The log just copied.
        if let Some(e) = h.sync_target() {
            rep.say(&e);
        }
    }
    done
}

/// `bko-backup run` on this machine (Linux, as root).
///
/// # Errors
///
/// As `run`; off Linux, refused.
pub fn on_this_machine(o: &Options, rep: &mut Report) -> Result<usize, Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut h = live::System::default();
        run(&mut h, o, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (o, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "backs up a running Linux system only",
        ))
    }
}

/// `bko-backup check [--full] [--repair]` on this machine.
///
/// # Errors
///
/// As `check::check`; off Linux, refused.
pub fn check_this_machine(full: bool, repair: bool, rep: &mut Report) -> Result<(), Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut h = live::System::default();
        check::check(&mut h, full, repair, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (full, repair, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "checks a running Linux system's repository only",
        ))
    }
}

/// `bko-backup prune [--dry-run]` on this machine.
///
/// # Errors
///
/// As `prune::prune`; off Linux, refused.
pub fn prune_this_machine(dry: bool, rep: &mut Report) -> Result<(), Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut h = live::System::default();
        prune::prune(&mut h, dry, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dry, rep);
        Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "prunes a running Linux system's repository only",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_out() {
        let contents = |p: &str| Glob::Contents(p.into());
        let none = Path::new("/nonexistent");
        let (globs, tags) = excludes(&["/srv/skip".into()], Path::new(CACHE), none, &[]);
        // Both folders of BackOtter's cache, but not what else is in it; no
        // tag, as the user didn't choose them.
        let ours = [
            contents("/var/cache/backotter/rustic"),
            contents("/var/cache/backotter/images"),
        ];
        assert_eq!(globs[0], contents("/srv/skip"));
        assert_eq!(globs[1..3], ours);
        assert_eq!(globs[3..], [Glob::Whole(BTRFS_SNAP.into())]);
        assert_eq!(tags, ["excluded:/srv/skip"]);
    }
}
