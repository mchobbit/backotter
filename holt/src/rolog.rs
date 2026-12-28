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
    use crate::sys::{FakeRunner, RUN_DIR};
    use crate::testutil::Tree;

    const FSID: &str = "3d0aa3e1-0000-4000-8000-000000000001";

    fn btrfs_out(log_root: u64, devices: u64) -> String {
        btrfs(FSID, log_root, devices)
    }

    fn cow(name: &str) -> String {
        format!("{RUN_DIR}/{name}.cow")
    }

    #[test]
    fn dumpe2fs_states() {
        // autoreviewed: original kept
        let e = parse_dumpe2fs;
        let clean = ExtSuper {
            dirty: false,
            external_journal: false,
        };
        assert_eq!(e(EXT_CLEAN_OUT), Some(clean.clone()));
        assert_eq!(e(EXT_DIRTY_OUT).map(|x| x.dirty), Some(true));
        // The orphan file's flag, or the old orphan list: a mount cleans
        // them up, even read-only.
        assert_eq!(
            e(&EXT_CLEAN_OUT.replace("metadata_csum", "metadata_csum orphan_file orphan_present"))
                .map(|x| x.dirty),
            Some(true)
        );
        assert_eq!(
            e(&EXT_CLEAN_OUT.replace("metadata_csum", "metadata_csum orphan_file")),
            Some(clean.clone())
        );
        assert_eq!(
            e(&format!("{EXT_CLEAN_OUT}First orphan inode:       12\n")).map(|x| x.dirty),
            Some(true)
        );
        // No journal (ext2): clean.
        assert_eq!(
            e("Filesystem features:      ext_attr resize_inode dir_index filetype\n"),
            Some(clean)
        );
        assert_eq!(
            e(&format!(
                "{EXT_DIRTY_OUT}Journal device:\t          0x0803\n"
            ))
            .map(|x| x.external_journal),
            Some(true)
        );
        assert_eq!(e("dumpe2fs: Bad magic number in super-block\n"), None);
        assert_eq!(e(""), None);
    }

    #[test]
    fn dump_super_states() {
        // autoreviewed: original kept
        assert_eq!(
            parse_dump_super(&btrfs_out(0, 1)),
            Some(BtrfsSuper {
                fsid: FSID.into(),
                log_root: 0,
                num_devices: 1
            })
        );
        // log_root_transid and log_root_level aren't log_root.
        assert_eq!(
            parse_dump_super(&btrfs_out(30_490_624, 2)).map(|b| (b.log_root, b.num_devices)),
            Some((30_490_624, 2))
        );
        assert_eq!(
            parse_dump_super(&btrfs_out(0, 1).replace("[match]", "[DON'T MATCH]")),
            None
        );
        assert_eq!(parse_dump_super("ERROR: bad magic on superblock\n"), None);
        assert_eq!(
            parse_dump_super(&btrfs_out(0, 1).replace("log_root\t\t0\n", "")),
            None
        );
    }

    #[test]
    fn options_by_type() {
        // autoreviewed: original kept
        assert_eq!(clean_options("ext4"), "ro,noload,nodev,nosuid,noexec");
        assert_eq!(clean_options("ext3"), "ro,noload,nodev,nosuid,noexec");
        assert_eq!(
            clean_options("btrfs"),
            "ro,rescue=nologreplay,nodev,nosuid,noexec"
        );
        assert_eq!(
            clean_options("xfs"),
            "ro,norecovery,nouuid,nodev,nosuid,noexec"
        );
        assert_eq!(clean_options("vfat"), "ro,nodev,nosuid,noexec");
        assert_eq!(replay_options("ext4"), "ro,nodev,nosuid,noexec");
        assert_eq!(replay_options("btrfs"), "ro,nodev,nosuid,noexec");
        assert_eq!(replay_options("xfs"), "ro,nouuid,nodev,nosuid,noexec");
        assert_eq!(
            hint_command("btrfs", "/dev/mapper/v-b", "/part-future"),
            Some(
                ["bko-holt", "ro-mount", "/dev/mapper/v-b", "/part-future"]
                    .map(str::to_string)
                    .to_vec()
            )
        );
        assert_eq!(hint_command("vfat", "/dev/vda1", "/efi"), None);
    }

    fn sys(t: &Tree, r: FakeRunner) -> (Sys, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        let calls = r.calls.clone();
        (Sys::new(t.root(), Box::new(r), true), calls)
    }

    fn snap_runner(dev: &str, tag: &str) -> (FakeRunner, String) {
        // autoreviewed: original kept
        let name = format!("bko-holt-{}-{tag}", std::process::id());
        let r = FakeRunner::default()
            .with(&format!("blockdev --getsz {dev}"), "16384\n")
            .with(
                &format!("losetup --find --show {}", cow(&name)),
                "/dev/loop7\n",
            )
            .with(
                &format!("dmsetup create {name} --table 0 16384 snapshot {dev} /dev/loop7 N 8"),
                "",
            )
            .with("losetup -d /dev/loop7", "");
        (r, name)
    }

    #[test]
    fn states() {
        // autoreviewed: original kept
        let t = Tree::new("rolog-states");
        let r = FakeRunner::default()
            .with("dumpe2fs -h /dev/vdb1", EXT_CLEAN_OUT)
            .with("dumpe2fs -h /dev/vdb2", EXT_DIRTY_OUT)
            .with(
                "btrfs inspect-internal dump-super /dev/vdb3",
                &btrfs_out(0, 1),
            )
            .with(
                "btrfs inspect-internal dump-super /dev/vdb4",
                &btrfs_out(30_490_624, 1),
            );
        let (s, _) = sys(&t, r);
        assert_eq!(state(&s, "ext4", "/dev/vdb1", "vdb1"), Log::Clean);
        assert_eq!(state(&s, "ext3", "/dev/vdb2", "vdb2"), Log::Dirty);
        assert!(matches!(
            state(&s, "ext4", "/dev/vdb9", "vdb9"),
            Log::Unknown(_)
        ));
        assert_eq!(state(&s, "btrfs", "/dev/vdb3", "vdb3"), Log::Clean);
        assert_eq!(state(&s, "btrfs", "/dev/vdb4", "vdb4"), Log::Dirty);
        assert!(matches!(
            state(&s, "btrfs", "/dev/vdb9", "vdb9"),
            Log::Unknown(_)
        ));
        // The kernel has them: no replay is needed.
        t.dir("/sys/fs/ext4/vdb2");
        t.dir(&format!("/sys/fs/btrfs/{FSID}/devices/vdb4"));
        assert_eq!(state(&s, "ext4", "/dev/vdb2", "vdb2"), Log::Active);
        assert_eq!(state(&s, "btrfs", "/dev/vdb4", "vdb4"), Log::Active);
        let (s, _) = sys(
            &t,
            FakeRunner::default().without("dumpe2fs").without("btrfs"),
        );
        assert_eq!(
            state(&s, "ext4", "/dev/vdb1", "vdb1"),
            Log::Unknown("no dumpe2fs".into())
        );
        assert_eq!(
            state(&s, "btrfs", "/dev/vdb3", "vdb3"),
            Log::Unknown("no btrfs".into())
        );
    }

    fn words(at: &str) -> RoMountWords {
        RoMountWords {
            cant_make: format!("can't make {at}"),
            mount_failed: format!("mount at {at} failed"),
            still_mounted: format!("{at} still mounted"),
        }
    }

    /// Clean: mounted with the options that replay nothing, no snapshot.
    #[test]
    fn clean_mounts_the_device() {
        // autoreviewed: original kept
        let t = Tree::new("rolog-clean");
        let at = "/run/bko-holt/abroot-vos-b";
        let r = FakeRunner::default()
            .with(
                "btrfs inspect-internal dump-super /dev/mapper/v-b",
                &btrfs_out(0, 1),
            )
            .with("dumpe2fs -h /dev/mapper/v-i", EXT_CLEAN_OUT)
            .with(
                &format!("mount -t btrfs -o {BTRFS_CLEAN} /dev/mapper/v-b {at}"),
                "",
            )
            .with(
                &format!("mount -t ext4 -o {EXT_CLEAN} /dev/mapper/v-i {at}"),
                "",
            )
            .with(&format!("umount {at}"), "");
        let (s, calls) = sys(&t, r);
        assert_eq!(
            with_ro_mount(
                &s,
                "btrfs",
                "/dev/mapper/v-b",
                "dm-5",
                at,
                &words(at),
                str::to_string
            ),
            Ok(Some(at.to_string()))
        );
        assert_eq!(
            with_ro_mount(&s, "ext4", "/dev/mapper/v-i", "dm-0", at, &words(at), |_| 1),
            Ok(Some(1))
        );
        assert!(
            !calls
                .borrow()
                .iter()
                .any(|c| c.starts_with("dmsetup") || c.starts_with("losetup"))
        );
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        // Another type: as it was, asked nothing.
        let (s, calls) = sys(
            &t,
            FakeRunner::default()
                .with(
                    &format!("mount -t vfat -o {PLAIN_OPTIONS} /dev/vda3 {at}"),
                    "",
                )
                .with(&format!("umount {at}"), ""),
        );
        assert_eq!(
            with_ro_mount(&s, "vfat", "/dev/vda3", "vda3", at, &words(at), |_| ()),
            Ok(Some(()))
        );
        assert_eq!(calls.borrow().len(), 2, "{:?}", calls.borrow());
    }

    /// Dirty (ext4, btrfs, XFS): replayed into a snapshot, released once
    /// mounted, so the umount takes it away; the device itself is never
    /// mounted.
    #[test]
    fn dirty_mounts_a_snapshot() {
        // autoreviewed: original kept
        let at = "/run/bko-holt/steamos-var-B";
        for (ty, out) in [
            ("ext4", Some(EXT_DIRTY_OUT.to_string())),
            ("btrfs", Some(btrfs_out(30_490_624, 1))),
            (
                "xfs",
                Some("    log tail: 26 head: 58 state: <DIRTY>\n".to_string()),
            ),
        ] {
            let t = Tree::new("rolog-dirty");
            let (mut r, name) = snap_runner("/dev/vda7", "steamos-var-B");
            if let Some(o) = &out {
                let probe = match ty {
                    "ext4" => "dumpe2fs -h /dev/vda7",
                    "btrfs" => "btrfs inspect-internal dump-super /dev/vda7",
                    _ => "xfs_logprint -t /dev/vda7",
                };
                r = r.with(probe, o);
            }
            let r = r
                .with(
                    &format!(
                        "mount -t {ty} -o {} /dev/mapper/{name} {at}",
                        replay_options(ty)
                    ),
                    "",
                )
                .with(&format!("dmsetup remove --deferred {name}"), "")
                .with(&format!("umount {at}"), "");
            let (s, calls) = sys(&t, r);
            let got = with_ro_mount(&s, ty, "/dev/vda7", "vda7", at, &words(at), str::to_string);
            assert_eq!(got, Ok(Some(at.to_string())), "{ty} {:?}", calls.borrow());
            let calls = calls.borrow();
            let pos = |p: &str| {
                calls
                    .iter()
                    .position(|c| c.starts_with(p))
                    .unwrap_or_else(|| panic!("{p}: {calls:?}"))
            };
            assert!(pos("dmsetup create") < pos("losetup -d") && pos("losetup -d") < pos("mount "));
            assert!(
                pos("mount ") < pos("dmsetup remove --deferred")
                    && pos("dmsetup remove --deferred") < pos("umount")
            );
            assert!(
                !calls
                    .iter()
                    .any(|c| c.starts_with("mount") && c.contains("/dev/vda7")),
                "{calls:?}"
            );
            assert!(!s.exists(&cow(&name)));
            assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        }
    }

    /// A snapshot whose mount fails is removed at once.
    #[test]
    fn failed_mount_removes_the_snapshot() {
        // autoreviewed: original kept
        let t = Tree::new("rolog-failed");
        let at = "/run/bko-holt/abroot-vos-b";
        let (r, name) = snap_runner("/dev/mapper/v-b", "abroot-vos-b");
        let r = r
            .with(
                "btrfs inspect-internal dump-super /dev/mapper/v-b",
                &btrfs_out(5, 1),
            )
            .with(&format!("dmsetup remove --retry {name}"), "");
        let (s, calls) = sys(&t, r);
        assert_eq!(
            with_ro_mount(
                &s,
                "btrfs",
                "/dev/mapper/v-b",
                "dm-5",
                at,
                &words(at),
                |_| ()
            ),
            Ok(None)
        );
        let calls = calls.borrow();
        assert!(
            calls
                .iter()
                .any(|c| *c == format!("dmsetup remove --retry {name}"))
        );
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("dmsetup remove --deferred"))
        );
        assert_eq!(s.warnings(), vec![format!("mount at {at} failed")]);
    }

    /// Dirty and no snapshot (no dmsetup; a btrfs over two devices; a btrfs
    /// whose devices aren't known; an external journal; an ext4 whose
    /// journal device isn't known): not mounted at all, and why.
    #[test]
    fn dirty_without_a_snapshot_is_not_read() {
        // autoreviewed: original kept
        let at = "/run/bko-holt/abroot-vos-b";
        let snap = || snap_runner("/dev/vdb", "abroot-vos-b").0;
        let cases: Vec<(&str, FakeRunner, &str)> = vec![
            (
                "btrfs",
                snap().without("dmsetup").with(
                    "btrfs inspect-internal dump-super /dev/vdb",
                    &btrfs_out(5, 1),
                ),
                "no dmsetup",
            ),
            (
                "btrfs",
                snap().with(
                    "btrfs inspect-internal dump-super /dev/vdb",
                    &btrfs_out(5, 2),
                ),
                "it spans 2 devices",
            ),
            ("btrfs", snap(), "how many devices it spans isn't known"),
            (
                "ext4",
                snap().with(
                    "dumpe2fs -h /dev/vdb",
                    &format!("{EXT_DIRTY_OUT}Journal device:\t0x0803\n"),
                ),
                "its journal is on another device",
            ),
            (
                "ext4",
                snap(),
                "whether its journal is on another device isn't known",
            ),
            (
                "ext4",
                snap().without("dumpe2fs"),
                "whether its journal is on another device isn't known",
            ),
        ];
        for (ty, r, why) in cases {
            let t = Tree::new("rolog-nodm");
            let (s, calls) = sys(&t, r);
            let e = with_ro_mount(&s, ty, "/dev/vdb", "vdb", at, &words(at), |_| ()).unwrap_err();
            assert!(
                e.starts_with("/dev/vdb: ") && e.contains(why) && e.contains("it isn't read"),
                "{e}"
            );
            let calls = calls.borrow();
            assert!(
                !calls
                    .iter()
                    .any(|c| c.starts_with("mount") || c.starts_with("dmsetup create")),
                "{calls:?}"
            );
            assert!(!s.exists(at));
        }
    }

    /// `mount`, the helper's work: by type, with the same paths.
    #[test]
    fn helper_mounts() {
        // autoreviewed: original kept
        let t = Tree::new("rolog-helper");
        let (r, name) = snap_runner("/dev/vdb", "mount");
        let r = r
            .with("dumpe2fs -h /dev/vdb", EXT_DIRTY_OUT)
            .with("dumpe2fs -h /dev/vdc", EXT_CLEAN_OUT)
            .with(
                &format!("mount -t ext4 -o {PLAIN_OPTIONS} /dev/mapper/{name} /mnt/x"),
                "",
            )
            .with(&format!("mount -t ext4 -o {EXT_CLEAN} /dev/vdc /mnt/x"), "")
            .with(&format!("dmsetup remove --deferred {name}"), "");
        let (s, calls) = sys(&t, r);
        let what = mount(&s, "ext4", "/dev/vdb", "vdb", "/mnt/x").unwrap();
        assert!(
            what.contains("replayed into a throwaway snapshot")
                && what.contains("removes the snapshot too"),
            "{what}"
        );
        let what = mount(&s, "ext4", "/dev/vdc", "vdc", "/mnt/x").unwrap();
        assert!(what.contains("cleanly unmounted"), "{what}");
        assert!(
            !calls
                .borrow()
                .iter()
                .any(|c| c.starts_with("mount") && c.contains("/dev/vdb "))
        );
        let e = mount(&s, "vfat", "/dev/vda1", "vda1", "/mnt/x").unwrap_err();
        assert!(
            e.contains("ro-mount mounts xfs, ext3, ext4 and btrfs"),
            "{e}"
        );
        let e = mount(&s, "", "/dev/vda1", "vda1", "/mnt/x").unwrap_err();
        assert!(e.contains("no type blkid knows"), "{e}");
        // No snapshot: refused, nothing mounted.
        let t = Tree::new("rolog-helper-nodm");
        let (s, calls) = sys(
            &t,
            FakeRunner::default()
                .with("dumpe2fs -h /dev/vdb", EXT_DIRTY_OUT)
                .without("losetup"),
        );
        let e = mount(&s, "ext4", "/dev/vdb", "vdb", "/mnt/x").unwrap_err();
        assert!(
            e.contains("needs recovery") && e.contains("no losetup") && e.contains("not mounted"),
            "{e}"
        );
        assert!(!calls.borrow().iter().any(|c| c.starts_with("mount")));
    }

    #[test]
    fn arguments() {
        // autoreviewed: original kept
        let a = |v: &[&str]| parse_args(&v.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(
            a(&["/dev/vdb3", "/run/x/"]),
            Ok((None, "/dev/vdb3".into(), "/run/x".into()))
        );
        assert_eq!(
            a(&["-t", "btrfs", "/dev/vdb3", "/run/x"]),
            Ok((Some("btrfs".into()), "/dev/vdb3".into(), "/run/x".into()))
        );
        for bad in [
            &[][..],
            &["/dev/vdb3"],
            &["-t", "vfat", "/dev/vdb3", "/mnt"],
            &["-t", "/dev/vdb3", "/mnt"],
            &["vdb3", "/mnt"],
            &["/dev/vdb3", "/"],
            &["/dev/vdb3", "/mnt/../x"],
            &["/dev/vdb3", "/mnt", "x"],
        ] {
            assert!(a(bad).unwrap_err().ends_with(USAGE), "{bad:?}");
        }
    }
}
