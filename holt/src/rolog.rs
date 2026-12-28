//! Read-only mounts of a journaling filesystem that isn't mounted (XFS,
//! ext3/ext4, btrfs) which read its current state and write nothing to its
//! device: dump's own mounts of what the running system doesn't mount
//! (`ABRoot`'s init LV and other root, `crate::abroot`; `SteamOS`'s other
//! slot, `crate::steamos`), and a backup's, by `bko-holt ro-mount`, which
//! `storage.backup_sources` hints name for these types.
//!
//! `ro` alone replays a log left by an unclean unmount into the device (a
//! write to the source; on a write-blocked device the mount fails): XFS's
//! log, ext3/ext4's journal (and its orphan list), btrfs's log tree.  The
//! options that replay nothing (`clean_options`: XFS `norecovery`, ext3/4
//! `noload`, btrfs `rescue=nologreplay`) write nothing, but leave out every
//! change still only in the log: stale files, read without a word.  So the
//! log's state is asked first, read-only: `xfs_logprint -t`
//! (`crate::xfslog`), `dumpe2fs -h` (`needs_recovery` or `orphan_present`
//! among the features, or a first orphan inode: dirty), `btrfs
//! inspect-internal dump-super` (`log_root` not 0: dirty).  Clean, or the
//! kernel has the filesystem already (a second mount takes the kernel's own
//! and replays nothing): mounted with `clean_options`.  Dirty, or not
//! known: mounted `ro` (`replay_options`) from a throwaway device-mapper
//! snapshot of the device (`crate::xfslog::snapshot`: copy-on-write in a
//! sparse file under `RUN_DIR`, unlinked at once), where the kernel replays
//! the log; the snapshot is set to go with the mount (`dmsetup remove
//! --deferred`), and removed at once when the mount fails.  A snapshot of
//! the one device can't take the replay when the filesystem reaches past
//! it (a btrfs over several devices, whose replay would write the others;
//! a btrfs whose devices aren't known; an ext3/ext4 journal on another
//! device, or one whose journal device isn't known): that is handled as no
//! snapshot to be had.  Then nothing is mounted: dump says why with the
//! code `fs_log` (`FS_LOG`) and leaves the filesystem unread, and
//! `ro-mount` exits 1, rather than read stale state or write the source.
//!
//! `bko-holt ro-mount [-t TYPE] DEVICE DIR` (not in the usage; README.md)
//! is a backup's mount, the same way, decided when it mounts (the state
//! may have changed since the dump).  TYPE: blkid's, unless given.  Exit
//! status: 0 mounted, 1 refused or failed, 2 bad arguments or not Linux.
//! `bko-holt xfs-mount` (`crate::xfslog`) stays, for an XFS.

use crate::sys::{RoMountWords, Sys, safe_name};
use crate::xfslog::{self, How, Log};

/// A read-only mount of a type that has no log to replay, or keeps it.
const PLAIN_OPTIONS: &str = "ro,nodev,nosuid,noexec";
const EXT_CLEAN: &str = "ro,noload,nodev,nosuid,noexec";
/// `rescue=nologreplay` (the bare `nologreplay` is its deprecated alias;
/// both need `ro`; Linux 5.9 and later).
const BTRFS_CLEAN: &str = "ro,rescue=nologreplay,nodev,nosuid,noexec";

/// Whether TY is a type whose read-only mount is made here.
pub fn handled(ty: &str) -> bool {
    matches!(ty, "xfs" | "ext3" | "ext4" | "btrfs")
}

/// The options of a read-only mount of a TY filesystem that replays
/// nothing: right for a clean log only (and for one the kernel has
/// already).  Other types: plain `ro`.  XFS: `nouuid` too, as an A/B
/// system's two roots may share a UUID (`crate::xfslog::CLEAN_OPTIONS`).
pub fn clean_options(ty: &str) -> &'static str {
    match ty {
        "xfs" => xfslog::CLEAN_OPTIONS,
        "ext3" | "ext4" => EXT_CLEAN,
        "btrfs" => BTRFS_CLEAN,
        _ => PLAIN_OPTIONS,
    }
}

/// The options of the read-only mount of a snapshot, whose log the kernel
/// replays into the snapshot.
pub fn replay_options(ty: &str) -> &'static str {
    if ty == "xfs" {
        xfslog::REPLAY_OPTIONS
    } else {
        PLAIN_OPTIONS
    }
}

/// What `dumpe2fs -h` says of an ext2/3/4 superblock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtSuper {
    /// `needs_recovery` (a journal to replay) or `orphan_present` among
    /// the features, or a first orphan inode: a mount, even `ro`, writes
    /// (recovery, orphan cleanup).
    pub dirty: bool,
    /// The journal is on another device (`Journal device:`).
    pub external_journal: bool,
}

/// `dumpe2fs -h`'s output: None without a `Filesystem features:` line.
pub fn parse_dumpe2fs(out: &str) -> Option<ExtSuper> {
    // autorewritten
    // The first line `NAME: VALUE`.
    let field = |name: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    let to_replay = field("Filesystem features")?
        .split_whitespace()
        .any(|feature| matches!(feature, "needs_recovery" | "orphan_present"));
    let orphans = field("First orphan inode").is_some_and(|inode| inode != "0");
    Some(ExtSuper {
        dirty: to_replay || orphans,
        external_journal: field("Journal device").is_some(),
    })
}

/// What `btrfs inspect-internal dump-super` says of a btrfs superblock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtrfsSuper {
    pub fsid: String,
    /// Not 0: a log tree to replay.
    pub log_root: u64,
    pub num_devices: u64,
}

/// `btrfs inspect-internal dump-super`'s output: None when it has no
/// `fsid`, `log_root` or `num_devices`, or its magic doesn't match.
pub fn parse_dump_super(out: &str) -> Option<BtrfsSuper> {
    // autorewritten
    let mut magics = out
        .lines()
        .filter(|line| line.split_whitespace().next() == Some("magic"));
    if !magics.all(|line| line.contains("[match]")) {
        return None;
    }
    // The first line `NAME VALUE`, by whole words: `log_root_level` isn't
    // `log_root`.
    let field = |name: &str| {
        out.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            words.next().filter(|word| *word == name)?;
            words.next()
        })
    };
    Some(BtrfsSuper {
        fsid: field("fsid")?.to_string(),
        log_root: field("log_root")?.parse().ok()?,
        num_devices: field("num_devices")?.parse().ok()?,
    })
}

/// A kernel name safe in a /sys path.
fn kname_ok(kname: &str) -> bool {
    safe_name(kname, b"-_")
}

/// What the log of the TY filesystem on DEV (kernel name KNAME) needs; and,
/// when a snapshot of DEV alone can't take its replay, why.
fn probe(sys: &Sys, ty: &str, dev: &str, kname: &str) -> (Log, Option<String>) {
    // autorewritten
    match ty {
        "xfs" => (xfslog::state(sys, dev, kname), None),
        "ext3" | "ext4" => probe_ext(sys, dev, kname),
        "btrfs" => probe_btrfs(sys, dev, kname),
        _ => {
            let why = format!("{ty} isn't a type handled here");
            (Log::Unknown(why), None)
        }
    }
}

/// `probe` of an ext3 or ext4.
fn probe_ext(sys: &Sys, dev: &str, kname: &str) -> (Log, Option<String>) {
    // autorewritten
    // ext3 is ext4's driver too: /sys/fs/ext4/NAME while mounted.
    if kname_ok(kname) && sys.is_dir(&format!("/sys/fs/ext4/{kname}")) {
        return (Log::Active, None);
    }
    match ext_super(sys, dev) {
        Ok(sb) if !sb.dirty => (Log::Clean, None),
        Ok(sb) => {
            let why = "its journal is on another device, which the replay would write";
            (Log::Dirty, sb.external_journal.then(|| why.into()))
        }
        // Not known: nor is whether its journal is on another device.
        Err(e) => {
            let why = "whether its journal is on another device isn't known, and a replay would write that device";
            (Log::Unknown(e), Some(why.into()))
        }
    }
}

/// The superblock of the ext3 or ext4 on DEV, or why it isn't known.
fn ext_super(sys: &Sys, dev: &str) -> Result<ExtSuper, String> {
    if !sys.installed("dumpe2fs") {
        return Err("no dumpe2fs".into());
    }
    sys.run_any("dumpe2fs", &["-h", dev])
        .and_then(|out| parse_dumpe2fs(&out))
        .ok_or_else(|| format!("`dumpe2fs -h {dev}` gave no features"))
}

/// `probe` of a btrfs.
fn probe_btrfs(sys: &Sys, dev: &str, kname: &str) -> (Log, Option<String>) {
    // autorewritten
    let sb = match btrfs_super(sys, dev) {
        Ok(sb) => sb,
        Err(e) => {
            let why = "how many devices it spans isn't known, and a replay into a snapshot of one would write the others";
            return (Log::Unknown(e), Some(why.into()));
        }
    };
    // Mounted: the kernel lists the device under the fs's sysfs.
    if kname_ok(kname)
        && safe_name(&sb.fsid, b"-")
        && sys.exists(&format!("/sys/fs/btrfs/{}/devices/{kname}", sb.fsid))
    {
        return (Log::Active, None);
    }
    let log = match sb.log_root {
        0 => Log::Clean,
        _ => Log::Dirty,
    };
    let wide = (sb.num_devices != 1).then(|| {
        format!(
            "it spans {} devices, and a replay into a snapshot of one would write the others",
            sb.num_devices
        )
    });
    (log, wide)
}

/// The superblock of the btrfs on DEV, or why it isn't known.
fn btrfs_super(sys: &Sys, dev: &str) -> Result<BtrfsSuper, String> {
    if !sys.installed("btrfs") {
        return Err("no btrfs".into());
    }
    sys.run_any("btrfs", &["inspect-internal", "dump-super", dev])
        .and_then(|out| parse_dump_super(&out))
        .ok_or_else(|| format!("`btrfs inspect-internal dump-super {dev}` gave no log_root"))
}

/// What the log of the TY filesystem on DEV (kernel name KNAME) needs.
pub fn state(sys: &Sys, ty: &str, dev: &str, kname: &str) -> Log {
    probe(sys, ty, dev, kname).0
}

/// The code of dump's warning (beside the section's `warnings`, in its
/// `warning_codes`) that a filesystem wasn't read: its log needs a replay,
/// and no throwaway snapshot to replay it into could be made.
pub const FS_LOG: &str = "fs_log";

/// TAG as a part of a device-mapper name.
fn dm_tag(tag: &str) -> String {
    let not_allowed = |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    tag.replace(not_allowed, "_")
}

/// How to mount the TY filesystem on DEV (kernel name KNAME) read-only,
/// with what its log needed; why not, when it needs a replay and no
/// snapshot can take it.  A type not handled here: plain `ro`.
pub fn ready(sys: &Sys, ty: &str, dev: &str, kname: &str, tag: &str) -> (Log, Result<How, String>) {
    // autorewritten
    let (log, no_snapshot) = if handled(ty) {
        probe(sys, ty, dev, kname)
    } else {
        (Log::Clean, None)
    };
    let how = if log.plain() {
        Ok((dev.to_string(), clean_options(ty), None))
    } else if let Some(why) = no_snapshot {
        Err(why)
    } else {
        xfslog::snapshot(sys, dev, &dm_tag(tag))
            .map(|snap| (snap.dev.clone(), replay_options(ty), Some(snap)))
    };
    (log, how)
}

/// Why the TY filesystem's LOG needs a replay, for a message.
pub fn why_replay(ty: &str, log: &Log) -> String {
    // autorewritten
    if let Log::Unknown(why) = log {
        return format!("whether it was cleanly unmounted isn't known ({why})");
    }
    let what = match ty {
        "ext3" | "ext4" => "its journal (or orphan list) needs recovery",
        "btrfs" => "its log tree needs replaying",
        _ => "its log is dirty",
    };
    format!("{what} (not cleanly unmounted)")
}

/// Why DEV isn't read: its LOG needs a replay and no snapshot took it (E).
pub fn unread(ty: &str, dev: &str, log: &Log, e: &str) -> String {
    let why = why_replay(ty, log);
    format!(
        "{dev}: {why}, and no throwaway snapshot to replay it into could be made here ({e}; device-mapper's snapshot target, dmsetup, losetup and blockdev are needed): it isn't read, as a read without the log would miss its last changes and one with it would write {dev}"
    )
}

/// F(AT) with the TY filesystem on DEV (as `mount` takes it; kernel name
/// KNAME) mounted read-only at AT by `Sys::with_ro_mount` (WORDS: its
/// warnings), as `ready` says: Ok(None) when it can't be mounted (said).
/// The snapshot, if one is made, goes with the umount, or at once when the
/// mount fails.
///
/// # Errors
///
/// Why it isn't mounted at all: its log needs a replay and no snapshot can
/// take it (`unread`'s words).  The caller says so, coded `FS_LOG`.
pub fn with_ro_mount<R>(
    sys: &Sys,
    ty: &str,
    dev: &str,
    kname: &str,
    at: &str,
    words: &RoMountWords,
    f: impl FnOnce(&str) -> R,
) -> Result<Option<R>, String> {
    // autorewritten
    let tag = at.rsplit_once('/').map_or(at, |(_, last)| last);
    let (log, how) = ready(sys, ty, dev, kname, tag);
    let (from, opts, snap) = how.map_err(|e| unread(ty, dev, &log, &e))?;
    let done = sys.with_ro_mount(ty, opts, &from, at, words, |at| {
        // Before F, so that the snapshot goes with the mount even if F
        // panics.
        if let Some(s) = &snap {
            if !xfslog::release_when_unmounted(sys, s) {
                sys.warn(format!("{} (a throwaway snapshot of {dev}) isn't set to go when unmounted: `dmsetup remove {}` after this dump", s.dev, s.name));
            }
        }
        f(at)
    });
    if let (None, Some(s)) = (&done, &snap) {
        xfslog::remove(sys, s);
    }
    Ok(done)
}

const USAGE: &str = "usage: bko-holt ro-mount [-t TYPE] DEVICE DIR";

/// Mounts the TY filesystem on DEV at DIR read-only as `ready` says: what
/// was done.
///
/// # Errors
///
/// Why not: a type not handled here, no snapshot for a log that needs a
/// replay, or the mount failed (and its snapshot is removed).
pub fn mount(sys: &Sys, ty: &str, dev: &str, kname: &str, dir: &str) -> Result<String, String> {
    // autorewritten
    if !handled(ty) {
        let what = match ty {
            "" => "of no type blkid knows",
            _ => ty,
        };
        return Err(format!(
            "{dev} is {what}: ro-mount mounts xfs, ext3, ext4 and btrfs"
        ));
    }
    let (log, how) = ready(sys, ty, dev, kname, "mount");
    let (from, opts, snap) = how.map_err(|e| {
        let why = why_replay(ty, &log);
        format!(
            "{dev}: {why}, and no throwaway snapshot to replay it into could be made ({e}): not mounted, as a mount without the log would read stale files and one with it would write {dev}"
        )
    })?;
    let mounted = sys.run("mount", &["-t", ty, "-o", opts, &from, dir]);
    if mounted.is_none() {
        if let Some(s) = &snap {
            xfslog::remove(sys, s);
        }
        return Err(format!("`mount -t {ty} -o {opts} {from} {dir}` failed"));
    }
    let done = match (&log, &snap) {
        (Log::Active, _) => {
            "the kernel had it mounted already; mounted read-only from that".to_string()
        }
        (_, None) => {
            format!("it was cleanly unmounted; mounted read-only without a replay ({opts})")
        }
        (_, Some(s)) => {
            let why = why_replay(ty, &log);
            let undo = if xfslog::release_when_unmounted(sys, s) {
                format!("`umount {dir}` removes the snapshot too")
            } else {
                format!("`umount {dir}`, then `dmsetup remove {}`", s.name)
            };
            format!("{why}: replayed into a throwaway snapshot ({from}), {dev} not written; {undo}")
        }
    };
    Ok(format!("{dev} at {dir}: {done}"))
}

/// The command's arguments: TYPE (when given), DEVICE and DIR.
fn parse_args(args: &[String]) -> Result<(Option<String>, String, String), String> {
    // autorewritten
    let (ty, rest) = match args {
        [flag, ty, rest @ ..] if flag == "-t" => (Some(ty), rest),
        _ => (None, args),
    };
    if let Some(ty) = ty.filter(|ty| !handled(ty)) {
        return Err(format!("-t {ty}: one of xfs, ext3, ext4, btrfs\n{USAGE}"));
    }
    let (dev, dir) = xfslog::device_and_dir(rest, USAGE)?;
    Ok((ty.cloned(), dev, dir))
}

/// `bko-holt ro-mount [-t TYPE] DEVICE DIR`.
pub fn main(args: &[String]) -> u8 {
    let (status, what) = match ro_mount(args) {
        Ok(done) => (0, done),
        Err(refused) => refused,
    };
    eprintln!("bko-holt ro-mount: {what}");
    status
}

/// `main`'s work: what was done, or the exit status and why not.
fn ro_mount(args: &[String]) -> Result<String, (u8, String)> {
    // autorewritten
    let failed = |why| (1, why);
    let (ty, dev, dir) = parse_args(args).map_err(|why| (2, why))?;
    if !cfg!(target_os = "linux") {
        return Err((2, "Linux only".into()));
    }
    let sys = Sys::host();
    if !sys.privileged {
        return Err(failed("run it as root".into()));
    }
    let node = std::fs::canonicalize(&dev).map_err(|e| failed(format!("{dev}: {e}")))?;
    let kname = node.file_name().unwrap_or_default().to_string_lossy();
    // blkid -p: the superblock as it is now, not the cache's.
    let blkid = || sys.run("blkid", &["-p", "-o", "value", "-s", "TYPE", &dev]);
    let ty = ty.or_else(blkid).unwrap_or_default();
    mount(&sys, ty.trim(), &dev, &kname, &dir).map_err(failed)
}

/// The `storage.backup_sources` mount hint's command for a TY filesystem on
/// DEV mounted at AT: `bko-holt ro-mount DEV AT` for the types handled
/// here (whose log may be clean at the dump and dirty at the backup, or
/// the other way: the command decides when it mounts), else None.  Its
/// last word is the mount point: a backup that mounts elsewhere puts its
/// own there.
pub fn hint_command(ty: &str, dev: &str, at: &str) -> Option<Vec<String>> {
    handled(ty).then(|| {
        ["bko-holt", "ro-mount", dev, at]
            .map(str::to_string)
            .to_vec()
    })
}

/// What `dumpe2fs -h` and `btrfs inspect-internal dump-super` print, for
/// the tests and the scenarios' runners.
#[cfg(test)]
pub(crate) mod samples {
    pub(crate) const EXT_CLEAN: &str = "Filesystem volume name:   vos-init\nFilesystem features:      has_journal ext_attr resize_inode dir_index filetype extent 64bit flex_bg metadata_csum\nFilesystem state:         clean\nJournal inode:            8\n";
    pub(crate) const EXT_DIRTY: &str = "Filesystem volume name:   vos-init\nFilesystem features:      has_journal ext_attr resize_inode dir_index filetype needs_recovery extent 64bit flex_bg metadata_csum\nFilesystem state:         clean\nJournal inode:            8\n";
    const BTRFS_CLEAN: &str = "superblock: bytenr=65536, device=/dev/vdb\n---------------------------------------------------------\ncsum_type\t\t0 (crc32c)\nbytenr\t\t\t65536\nmagic\t\t\t_BHRfS_M [match]\nfsid\t\t\tFSID\ngeneration\t\t12\nroot\t\t\t30474240\nchunk_root\t\t22020096\nlog_root\t\tLOGROOT\nlog_root_transid (deprecated)\t0\nlog_root_level\t\t0\nnum_devices\t\tDEVICES\n";

    /// A btrfs superblock's dump: FSID, its `log_root` and `num_devices`.
    pub(crate) fn btrfs(fsid: &str, log_root: u64, devices: u64) -> String {
        BTRFS_CLEAN
            .replace("FSID", fsid)
            .replace("LOGROOT", &log_root.to_string())
            .replace("DEVICES", &devices.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::samples::{EXT_CLEAN as EXT_CLEAN_OUT, EXT_DIRTY as EXT_DIRTY_OUT, btrfs};
    use super::*;
    use crate::sys::{RUN_DIR, Runner};
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    const TYPES: [&str; 4] = ["xfs", "ext3", "ext4", "btrfs"];
    const FSID: &str = "3d0aa3e1-0000-4000-8000-000000000001";
    /// The filesystem of most tests, its kernel name, and where dump mounts
    /// it.
    const DEV: &str = "/dev/vdb";
    const KNAME: &str = "vdb";
    const AT: &str = "/run/bko-holt/abroot-vos-b";

    /// A command, what it prints, and whether it exits 0.
    #[derive(Clone)]
    struct Step(String, String, bool);

    fn works(command: impl Into<String>) -> Step {
        Step(command.into(), String::new(), true)
    }

    fn fails(command: impl Into<String>) -> Step {
        Step(command.into(), String::new(), false)
    }

    /// The command that asks for the state of a TY's log, printing OUT.  It
    /// always fails: what it prints counts all the same.
    fn log(ty: &str, out: impl Into<String>) -> Step {
        let command = match ty {
            "xfs" => "xfs_logprint -t",
            "btrfs" => "btrfs inspect-internal dump-super",
            _ => "dumpe2fs -h",
        };
        Step(format!("{command} {DEV}"), out.into(), false)
    }

    fn clean(ty: &str) -> Step {
        match ty {
            "xfs" => log(ty, "    log tail: 26 head: 26 state: <CLEAN>\n"),
            "btrfs" => log(ty, btrfs(FSID, 0, 1)),
            _ => log(ty, EXT_CLEAN_OUT),
        }
    }

    fn dirty(ty: &str) -> Step {
        match ty {
            "xfs" => log(ty, "    log tail: 26 head: 58 state: <DIRTY>\n"),
            "btrfs" => log(ty, btrfs(FSID, 30_490_624, 1)),
            _ => log(ty, EXT_DIRTY_OUT),
        }
    }

    /// The device-mapper name of the snapshot for TAG.
    fn snapshot(tag: &str) -> String {
        format!("bko-holt-{}-{tag}", std::process::id())
    }

    /// Answers as its steps say; a command that is none of them fails, and
    /// prints nothing.
    struct Script {
        steps: Vec<Step>,
        missing: &'static str,
        calls: Rc<RefCell<Vec<String>>>,
    }

    impl Script {
        fn step(&self, prog: &str, args: &[&str]) -> Option<&Step> {
            let command = format!("{prog} {}", args.join(" "));
            let step = self.steps.iter().find(|s| s.0 == command);
            self.calls.borrow_mut().push(command);
            step
        }
    }

    impl Runner for Script {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.step(prog, args).filter(|s| s.2).map(|s| s.1.clone())
        }

        fn run_any(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.step(prog, args).map(|s| s.1.clone())
        }

        fn installed(&self, prog: &str) -> bool {
            prog != self.missing
        }
    }

    /// A system where only STEPS' commands answer.
    struct Host {
        tree: Tree,
        sys: Sys,
        steps: Vec<Step>,
        calls: Rc<RefCell<Vec<String>>>,
    }

    impl Host {
        fn new(steps: impl Into<Vec<Step>>) -> Self {
            Self::without("", steps)
        }

        /// PROG isn't installed.
        fn without(prog: &'static str, steps: impl Into<Vec<Step>>) -> Self {
            // autorewritten
            let steps = steps.into();
            let calls = Rc::default();
            let script = Script {
                steps: steps.clone(),
                missing: prog,
                calls: Rc::clone(&calls),
            };
            let tree = Tree::new("rolog");
            let sys = Sys::new(tree.root(), Box::new(script), true);
            Self {
                tree,
                sys,
                steps,
                calls,
            }
        }

        /// ASKED, the commands that make DEV's snapshot NAME, then THEN.
        fn replaying(asked: Step, name: &str, then: &[Step]) -> Self {
            // autorewritten
            let made = [
                Step(format!("blockdev --getsz {DEV}"), "16384\n".into(), true),
                Step(
                    format!("losetup --find --show {RUN_DIR}/{name}.cow"),
                    "/dev/loop7\n".into(),
                    true,
                ),
                works(format!(
                    "dmsetup create {name} --table 0 16384 snapshot {DEV} /dev/loop7 N 8"
                )),
                works("losetup -d /dev/loop7"),
            ];
            Self::new([&[asked], &made[..], then].concat())
        }

        /// The kernel has DEV's filesystem, a TY, mounted already.
        fn mounted_already(self, ty: &str) -> Self {
            self.tree.dir(&match ty {
                "xfs" => format!("/sys/fs/xfs/{KNAME}"),
                "btrfs" => format!("/sys/fs/btrfs/{FSID}/devices/{KNAME}"),
                _ => format!("/sys/fs/ext4/{KNAME}"),
            });
            self
        }

        fn state(&self, ty: &str) -> Log {
            state(&self.sys, ty, DEV, KNAME)
        }

        /// `with_ro_mount` at AT.
        fn dump<R>(
            &self,
            ty: &str,
            at: &str,
            f: impl FnOnce(&str) -> R,
        ) -> Result<Option<R>, String> {
            // autorewritten
            let words = RoMountWords {
                cant_make: "can't make it".into(),
                mount_failed: "mount failed".into(),
                still_mounted: "still mounted".into(),
            };
            with_ro_mount(&self.sys, ty, DEV, KNAME, at, &words, f)
        }

        /// `ro-mount`'s mount, on /mnt/x.
        fn mount(&self, ty: &str) -> Result<String, String> {
            mount(&self.sys, ty, DEV, KNAME, "/mnt/x")
        }

        /// Every step was run, once and in order, and nothing else.
        fn assert_ran_all(&self) {
            let steps: Vec<_> = self.steps.iter().map(|s| s.0.as_str()).collect();
            assert_eq!(*self.calls.borrow(), steps);
        }
    }

    fn unknown(why: impl Into<String>) -> Log {
        Log::Unknown(why.into())
    }

    #[test]
    fn options_by_type() {
        // autorewritten
        let ext = "ro,noload,nodev,nosuid,noexec";
        let plain = "ro,nodev,nosuid,noexec";
        for (ty, clean, replay) in [
            (
                "xfs",
                "ro,norecovery,nouuid,nodev,nosuid,noexec",
                "ro,nouuid,nodev,nosuid,noexec",
            ),
            ("ext3", ext, plain),
            ("ext4", ext, plain),
            ("btrfs", "ro,rescue=nologreplay,nodev,nosuid,noexec", plain),
            ("ext2", plain, plain),
            ("vfat", plain, plain),
            ("", plain, plain),
        ] {
            assert_eq!(clean_options(ty), clean, "{ty}");
            assert_eq!(replay_options(ty), replay, "{ty}");
            assert_eq!(handled(ty), TYPES.contains(&ty), "{ty}");
            let hint = ["bko-holt", "ro-mount", "/dev/mapper/v-b", "/part-future"];
            assert_eq!(
                hint_command(ty, "/dev/mapper/v-b", "/part-future"),
                handled(ty).then(|| hint.map(String::from).to_vec()),
                "{ty}"
            );
        }
    }

    #[test]
    fn dumpe2fs_states() {
        // autorewritten
        let sb = |dirty, external_journal| {
            Some(ExtSuper {
                dirty,
                external_journal,
            })
        };
        let features =
            |more: &str| EXT_CLEAN_OUT.replace("metadata_csum", &format!("metadata_csum {more}"));
        let clean_and = |line: &str| format!("{EXT_CLEAN_OUT}{line}\n");
        for (out, want) in [
            (EXT_CLEAN_OUT.into(), sb(false, false)),
            (EXT_DIRTY_OUT.into(), sb(true, false)),
            // The orphan file's flag, or the old orphan list: a mount
            // cleans them up, even read-only.
            (features("orphan_file orphan_present"), sb(true, false)),
            (features("orphan_file"), sb(false, false)),
            (clean_and("First orphan inode:       12"), sb(true, false)),
            (clean_and("First orphan inode:       0"), sb(false, false)),
            (clean_and("First orphan inode:"), sb(true, false)),
            (
                clean_and("Journal device:\t          0x0803"),
                sb(false, true),
            ),
            (clean_and("Journal device:"), sb(false, true)),
            (
                format!("{EXT_DIRTY_OUT}Journal device:\t          0x0803\n"),
                sb(true, true),
            ),
            // No journal (ext2): clean.
            (
                "Filesystem features:      ext_attr resize_inode dir_index filetype\n".into(),
                sb(false, false),
            ),
            ("Filesystem features:\n".into(), sb(false, false)),
            // A field is a line's start with its colon, and the first counts.
            (
                "Filesystem features\nFilesystem features: needs_recovery\nFilesystem features: none\n"
                    .into(),
                sb(true, false),
            ),
            (" Filesystem features: none\n".into(), None),
            ("Filesystem features : none\n".into(), None),
            ("dumpe2fs: Bad magic number in super-block\n".into(), None),
            (String::new(), None),
        ] {
            assert_eq!(parse_dumpe2fs(&out), want, "{out}");
        }
    }

    #[test]
    fn dump_super_states() {
        // autorewritten
        let sb = |log_root, num_devices| {
            Some(BtrfsSuper {
                fsid: FSID.into(),
                log_root,
                num_devices,
            })
        };
        // log_root_transid and log_root_level aren't log_root.
        for (log_root, devices) in [(0, 1), (30_490_624, 2), (u64::MAX, 0)] {
            assert_eq!(
                parse_dump_super(&btrfs(FSID, log_root, devices)),
                sb(log_root, devices)
            );
        }
        let magic = "magic\t\t\t_BHRfS_M [match]\n";
        let fsid = &format!("fsid\t\t\t{FSID}\n");
        let log_root = "log_root\t\t0\n";
        let num_devices = "num_devices\t\t1\n";
        for (line, instead, want) in [
            (magic, "", sb(0, 1)),
            (magic, "magic\t\t\t_BHRfS_M [DON'T MATCH]\n", None),
            (magic, "magic [match]\nmagic\n", None),
            (magic, "magic\t\t\t_BHRfS_M match\n", None),
            (fsid, "", None),
            (log_root, "", None),
            (num_devices, "", None),
            // The name alone is passed over; the first value counts, even
            // one that is no number.
            (log_root, "log_root\n  log_root 7 8\n", sb(7, 1)),
            (log_root, "log_root 7\nlog_root 8\n", sb(7, 1)),
            (log_root, "log_root_level 8\nlog_root 7\n", sb(7, 1)),
            (log_root, "log_root x\nlog_root 7\n", None),
            (log_root, "log_root 0x5\n", None),
            (log_root, "log_root 18446744073709551616\n", None),
            (num_devices, "num_devices -1\n", None),
        ] {
            let out = btrfs(FSID, 0, 1).replace(line, instead);
            assert_eq!(parse_dump_super(&out), want, "{out}");
        }
        assert_eq!(parse_dump_super("ERROR: bad magic on superblock\n"), None);
        assert_eq!(parse_dump_super(""), None);
    }

    #[test]
    fn states() {
        // autorewritten
        for ty in TYPES {
            let host = Host::new([clean(ty)]);
            assert_eq!(host.state(ty), Log::Clean, "{ty}");
            host.assert_ran_all();
            assert_eq!(Host::new([dirty(ty)]).state(ty), Log::Dirty, "{ty}");
        }
        // The command prints nothing that says it, or isn't there.
        for (ty, prog, unsaid) in [
            (
                "xfs",
                "xfs_logprint",
                "xfs_logprint -t /dev/vdb gave no state",
            ),
            (
                "ext3",
                "dumpe2fs",
                "`dumpe2fs -h /dev/vdb` gave no features",
            ),
            (
                "ext4",
                "dumpe2fs",
                "`dumpe2fs -h /dev/vdb` gave no features",
            ),
            (
                "btrfs",
                "btrfs",
                "`btrfs inspect-internal dump-super /dev/vdb` gave no log_root",
            ),
        ] {
            let host = Host::new([log(ty, "what?\n")]);
            assert_eq!(host.state(ty), unknown(unsaid));
            host.assert_ran_all();
            assert_eq!(Host::new([]).state(ty), unknown(unsaid));
            let host = Host::without(prog, []);
            assert_eq!(host.state(ty), unknown(format!("no {prog}")));
            host.assert_ran_all();
        }
        let host = Host::new([]);
        assert_eq!(
            host.state("vfat"),
            unknown("vfat isn't a type handled here")
        );
        host.assert_ran_all();
    }

    /// The kernel has them: no replay is needed, and ext3/ext4 is asked
    /// nothing.  btrfs's sysfs directory is by the superblock's fsid.
    #[test]
    fn mounted_already() {
        // autorewritten
        for (ty, steps) in [
            ("xfs", vec![]),
            ("ext3", vec![]),
            ("ext4", vec![]),
            ("btrfs", vec![dirty("btrfs")]),
        ] {
            let host = Host::new(steps).mounted_already(ty);
            assert_eq!(host.state(ty), Log::Active, "{ty}");
            host.assert_ran_all();
        }
        // The kernel's entry for a btrfs's device is a link, wherever it
        // leads.
        let host = Host::new([dirty("btrfs")]);
        host.tree.symlink(
            &format!("/sys/fs/btrfs/{FSID}/devices/{KNAME}"),
            "../nowhere",
        );
        assert_eq!(host.state("btrfs"), Log::Active);
        // A superblock that can't be read: not known, mounted or not.
        let host = Host::new([]).mounted_already("btrfs");
        assert!(matches!(host.state("btrfs"), Log::Unknown(_)));
    }

    /// Names that would lead elsewhere in /sys are never looked up there.
    #[test]
    fn names_unsafe_in_sys() {
        // autorewritten
        let host = Host::new([dirty("ext4"), dirty("btrfs")]);
        let devices = format!("/sys/fs/btrfs/{FSID}/devices");
        for dir in ["dm-5", "a_b", "../x"] {
            host.tree.dir(&format!("/sys/fs/ext4/{dir}"));
            host.tree.dir(&format!("{devices}/{dir}"));
        }
        for (kname, want) in [
            ("dm-5", Log::Active),
            ("a_b", Log::Active),
            ("../x", Log::Dirty),
            ("", Log::Dirty),
        ] {
            for ty in ["ext4", "btrfs"] {
                assert_eq!(state(&host.sys, ty, DEV, kname), want, "{ty} {kname:?}");
            }
        }
        let host = Host::new([log("btrfs", btrfs("x/y", 5, 1))]);
        host.tree.dir(&format!("/sys/fs/btrfs/x/y/devices/{KNAME}"));
        assert_eq!(host.state("btrfs"), Log::Dirty);
    }

    /// Clean, or the kernel's already: the device itself is mounted, with
    /// the options that replay nothing, and no snapshot is made.
    #[test]
    fn clean_mounts_the_device() {
        // autorewritten
        let mount = |ty| works(format!("mount -t {ty} -o {} {DEV} {AT}", clean_options(ty)));
        let umount = works(format!("umount {AT}"));
        let assert_mounts = |ty, host: Host| {
            assert_eq!(
                host.dump(ty, AT, str::to_string),
                Ok(Some(AT.into())),
                "{ty}"
            );
            host.assert_ran_all();
            assert!(host.sys.warnings().is_empty(), "{:?}", host.sys.warnings());
        };
        for ty in TYPES {
            assert_mounts(ty, Host::new([clean(ty), mount(ty), umount.clone()]));
        }
        assert_mounts(
            "ext4",
            Host::new([mount("ext4"), umount.clone()]).mounted_already("ext4"),
        );
        assert_mounts(
            "btrfs",
            Host::new([dirty("btrfs"), mount("btrfs"), umount.clone()]).mounted_already("btrfs"),
        );
        // Over two devices, but there is nothing to replay.
        let wide = log("btrfs", btrfs(FSID, 0, 2));
        assert_mounts("btrfs", Host::new([wide, mount("btrfs"), umount.clone()]));
        // Other types: asked nothing.
        for ty in ["vfat", "ext2"] {
            let plain = works(format!("mount -t {ty} -o {PLAIN_OPTIONS} {DEV} {AT}"));
            assert_mounts(ty, Host::new([plain, umount.clone()]));
        }
    }

    /// Dirty, or an XFS not known to be clean: replayed into a snapshot,
    /// released once mounted, so the umount takes it away; the device
    /// itself is never mounted.
    #[test]
    fn dirty_mounts_a_snapshot() {
        // autorewritten
        for (ty, asked) in TYPES
            .map(|ty| (ty, dirty(ty)))
            .into_iter()
            .chain([("xfs", log("xfs", "what?"))])
        {
            let name = snapshot("abroot-vos-b");
            let then = [
                works(format!(
                    "mount -t {ty} -o {} /dev/mapper/{name} {AT}",
                    replay_options(ty)
                )),
                works(format!("dmsetup remove --deferred {name}")),
                works(format!("umount {AT}")),
            ];
            let host = Host::replaying(asked, &name, &then);
            // What F returns, None too, is no failed mount.
            assert_eq!(host.dump(ty, AT, |_| None::<()>), Ok(Some(None)), "{ty}");
            host.assert_ran_all();
            assert!(!host.sys.exists(&format!("{RUN_DIR}/{name}.cow")));
            assert!(host.sys.warnings().is_empty(), "{:?}", host.sys.warnings());
        }
    }

    /// The snapshot is set to go before F runs, so F may panic; when it
    /// can't be, that is said before anything F says.
    #[test]
    fn snapshot_is_released_before_the_read() {
        // autorewritten
        let name = snapshot("abroot-vos-b");
        let then = [
            works(format!(
                "mount -t ext4 -o {PLAIN_OPTIONS} /dev/mapper/{name} {AT}"
            )),
            fails(format!("dmsetup remove --deferred {name}")),
            works(format!("umount {AT}")),
        ];
        let host = Host::replaying(dirty("ext4"), &name, &then);
        let panics = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            host.dump("ext4", AT, |_| {
                host.sys.warn("F's own");
                std::panic::resume_unwind(Box::new(()))
            })
        }));
        assert!(panics.is_err());
        host.assert_ran_all();
        assert_eq!(
            host.sys.warnings(),
            [
                format!(
                    "/dev/mapper/{name} (a throwaway snapshot of {DEV}) isn't set to go when unmounted: `dmsetup remove {name}` after this dump"
                ),
                "F's own".into()
            ]
        );
    }

    /// A snapshot whose mount fails is removed at once; that it can't be
    /// isn't said.
    #[test]
    fn failed_mount_removes_the_snapshot() {
        // autorewritten
        for removed in [works, fails] {
            let name = snapshot("abroot-vos-b");
            let then = [
                fails(format!(
                    "mount -t btrfs -o {PLAIN_OPTIONS} /dev/mapper/{name} {AT}"
                )),
                removed(format!("dmsetup remove --retry {name}")),
            ];
            let host = Host::replaying(dirty("btrfs"), &name, &then);
            assert_eq!(host.dump("btrfs", AT, |_| ()), Ok(None));
            host.assert_ran_all();
            assert_eq!(host.sys.warnings(), ["mount failed"]);
        }
    }

    /// The snapshot is named for the mount point's last part, each
    /// character but ASCII letters, digits, `-` and `_` made one `_`.
    #[test]
    fn snapshot_names() {
        // autorewritten
        for (at, tag) in [
            ("/run/bko-holt/é b.c_d-E1", "__b_c_d-E1"),
            ("/run/x/", ""),
            ("x", "x"),
        ] {
            let name = snapshot(tag);
            let host = Host::replaying(dirty("ext4"), &name, &[]);
            // The mount fails: only the name matters here.
            assert_eq!(host.dump("ext4", at, |_| ()), Ok(None));
            let remove = format!("dmsetup remove --retry {name}");
            assert_eq!(host.calls.borrow().last(), Some(&remove), "{at}");
        }
    }

    /// Dirty and no snapshot (no dmsetup; a btrfs over two devices; a btrfs
    /// whose devices aren't known; an external journal; an ext4 whose
    /// journal device isn't known): not mounted at all, and why.
    #[test]
    fn dirty_without_a_snapshot_is_not_read() {
        // autorewritten
        let external = format!("{EXT_DIRTY_OUT}Journal device:\t0x0803\n");
        let other_journal = "whether its journal is on another device isn't known, and a replay would write that device";
        for (ty, host, log, why) in [
            (
                "btrfs",
                Host::without("dmsetup", [dirty("btrfs")]),
                Log::Dirty,
                "no dmsetup",
            ),
            (
                "btrfs",
                Host::new([log("btrfs", btrfs(FSID, 5, 2))]),
                Log::Dirty,
                "it spans 2 devices, and a replay into a snapshot of one would write the others",
            ),
            (
                "btrfs",
                Host::new([log("btrfs", btrfs(FSID, 5, 0))]),
                Log::Dirty,
                "it spans 0 devices, and a replay into a snapshot of one would write the others",
            ),
            (
                "btrfs",
                Host::new([log("btrfs", "")]),
                unknown("`btrfs inspect-internal dump-super /dev/vdb` gave no log_root"),
                "how many devices it spans isn't known, and a replay into a snapshot of one would write the others",
            ),
            (
                "ext4",
                Host::new([log("ext4", external)]),
                Log::Dirty,
                "its journal is on another device, which the replay would write",
            ),
            (
                "ext4",
                Host::new([log("ext4", "")]),
                unknown("`dumpe2fs -h /dev/vdb` gave no features"),
                other_journal,
            ),
            (
                "ext3",
                Host::without("dumpe2fs", []),
                unknown("no dumpe2fs"),
                other_journal,
            ),
        ] {
            assert_eq!(
                host.dump(ty, AT, |_| ()),
                Err(unread(ty, DEV, &log, why)),
                "{ty}"
            );
            host.assert_ran_all();
            assert!(!host.sys.exists(AT));
            assert!(host.sys.warnings().is_empty(), "{:?}", host.sys.warnings());
        }
    }

    #[test]
    fn why_it_is_not_read() {
        // autorewritten
        for (ty, why) in [
            ("xfs", "its log is dirty"),
            ("ext3", "its journal (or orphan list) needs recovery"),
            ("ext4", "its journal (or orphan list) needs recovery"),
            ("btrfs", "its log tree needs replaying"),
        ] {
            assert_eq!(
                why_replay(ty, &Log::Dirty),
                format!("{why} (not cleanly unmounted)")
            );
            assert_eq!(
                why_replay(ty, &unknown("no tool")),
                "whether it was cleanly unmounted isn't known (no tool)"
            );
        }
        // Dump's warning goes by this code, which others look for.
        assert_eq!(FS_LOG, "fs_log");
        assert_eq!(
            unread("btrfs", DEV, &Log::Dirty, "no dmsetup"),
            "/dev/vdb: its log tree needs replaying (not cleanly unmounted), and no throwaway snapshot to replay it into could be made here (no dmsetup; device-mapper's snapshot target, dmsetup, losetup and blockdev are needed): it isn't read, as a read without the log would miss its last changes and one with it would write /dev/vdb"
        );
    }

    /// `mount`, the helper's work: by type, with the same paths.
    #[test]
    fn helper_mounts() {
        // autorewritten
        let device = works(format!("mount -t ext4 -o {EXT_CLEAN} {DEV} /mnt/x"));
        let host = Host::new([clean("ext4"), device.clone()]);
        assert_eq!(
            host.mount("ext4").unwrap(),
            "/dev/vdb at /mnt/x: it was cleanly unmounted; mounted read-only without a replay (ro,noload,nodev,nosuid,noexec)"
        );
        host.assert_ran_all();
        let host = Host::new([device]).mounted_already("ext4");
        assert_eq!(
            host.mount("ext4").unwrap(),
            "/dev/vdb at /mnt/x: the kernel had it mounted already; mounted read-only from that"
        );
        host.assert_ran_all();

        // Dirty: the snapshot is mounted, and goes with it; or how it goes
        // is said.
        let name = snapshot("mount");
        let released = format!("dmsetup remove --deferred {name}");
        for (release, note) in [
            (
                works(&released),
                "`umount /mnt/x` removes the snapshot too".into(),
            ),
            (
                fails(&released),
                format!("`umount /mnt/x`, then `dmsetup remove {name}`"),
            ),
        ] {
            let then = [
                works(format!(
                    "mount -t ext4 -o {PLAIN_OPTIONS} /dev/mapper/{name} /mnt/x"
                )),
                release,
            ];
            let host = Host::replaying(dirty("ext4"), &name, &then);
            assert_eq!(
                host.mount("ext4").unwrap(),
                format!(
                    "/dev/vdb at /mnt/x: its journal (or orphan list) needs recovery (not cleanly unmounted): replayed into a throwaway snapshot (/dev/mapper/{name}), /dev/vdb not written; {note}"
                )
            );
            host.assert_ran_all();
        }
    }

    #[test]
    fn helper_refuses() {
        // autorewritten
        for (ty, what) in [
            ("vfat", "vfat"),
            ("ext2", "ext2"),
            ("", "of no type blkid knows"),
        ] {
            let host = Host::new([]);
            assert_eq!(
                host.mount(ty).unwrap_err(),
                format!("/dev/vdb is {what}: ro-mount mounts xfs, ext3, ext4 and btrfs")
            );
            host.assert_ran_all();
        }
        // No snapshot: nothing mounted.
        let host = Host::without("losetup", [dirty("ext4")]);
        assert_eq!(
            host.mount("ext4").unwrap_err(),
            "/dev/vdb: its journal (or orphan list) needs recovery (not cleanly unmounted), and no throwaway snapshot to replay it into could be made (no losetup): not mounted, as a mount without the log would read stale files and one with it would write /dev/vdb"
        );
        host.assert_ran_all();
    }

    /// The mount fails: said with what was to be mounted, and its snapshot
    /// is removed.
    #[test]
    fn helper_mount_fails() {
        // autorewritten
        let device = format!("mount -t btrfs -o {BTRFS_CLEAN} {DEV} /mnt/x");
        let host = Host::new([clean("btrfs"), fails(&device)]);
        assert_eq!(host.mount("btrfs"), Err(format!("`{device}` failed")));
        host.assert_ran_all();

        let name = snapshot("mount");
        let replay = format!("mount -t btrfs -o {PLAIN_OPTIONS} /dev/mapper/{name} /mnt/x");
        let then = [
            fails(&replay),
            works(format!("dmsetup remove --retry {name}")),
        ];
        let host = Host::replaying(dirty("btrfs"), &name, &then);
        assert_eq!(host.mount("btrfs"), Err(format!("`{replay}` failed")));
        host.assert_ran_all();
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn arguments() {
        // autorewritten
        for (args, ty, dir) in [
            (&["/dev/vdb3", "/run/x/"][..], None, "/run/x"),
            (
                &["-t", "btrfs", "/dev/vdb3", "/run/x"],
                Some("btrfs"),
                "/run/x",
            ),
        ] {
            assert_eq!(
                parse_args(&strings(args)),
                Ok((ty.map(String::from), "/dev/vdb3".into(), dir.into()))
            );
        }
        let usage = "usage: bko-holt ro-mount [-t TYPE] DEVICE DIR";
        for (bad, why) in [
            (&[][..], ""),
            (&["/dev/vdb3"], ""),
            (&["-t"], ""),
            (&["-t", "ext4"], ""),
            (&["/dev/vdb3", "/mnt", "x"], ""),
            // A type that isn't one comes before all else.
            (
                &["-t", "vfat", "/dev/vdb3", "/mnt"],
                "-t vfat: one of xfs, ext3, ext4, btrfs\n",
            ),
            (&["-t", "", "vdb3"], "-t : one of xfs, ext3, ext4, btrfs\n"),
            (
                &["-t", "/dev/vdb3", "/mnt"],
                "-t /dev/vdb3: one of xfs, ext3, ext4, btrfs\n",
            ),
            (&["vdb3", "/mnt"], "\"vdb3\" isn't a device (/dev/...)\n"),
            (
                &["/dev/vdb3", "/"],
                "\"/\" isn't a directory to mount on (an absolute path other than /, without . or ..)\n",
            ),
            (
                &["/dev/vdb3", "/mnt/../x"],
                "\"/mnt/../x\" isn't a directory to mount on (an absolute path other than /, without . or ..)\n",
            ),
        ] {
            assert_eq!(
                parse_args(&strings(bad)),
                Err(format!("{why}{usage}")),
                "{bad:?}"
            );
        }
    }

    /// Bad arguments: 2.  No such device (or not root): 1.
    #[test]
    fn exit_status() {
        assert_eq!(main(&strings(&["-t", "vfat", DEV, "/mnt/x"])), 2);
        let missing = main(&strings(&["/dev/bko-no-such", "/mnt/x"]));
        assert_eq!(missing, if cfg!(target_os = "linux") { 1 } else { 2 });
    }
}
