//! A read-only look at an XFS that isn't mounted, whose log may be dirty
//! (Tiny Hat never unmounts THDATA cleanly at poweroff,
//! docs/design/tinyhat.md, TH6): what is read is the file system's current
//! state, and nothing is written to its device.
//!
//! Neither usual read-only mount does both.  `ro,norecovery` writes nothing
//! but leaves out every change still only in the log (stale files and
//! times); `ro` alone replays the log into the device (a write to the
//! source, and on a write-blocked device the mount fails).  So it depends on
//! the log:
//!
//! - Clean (`xfs_logprint -t`, which only reads, says `state: <CLEAN>`):
//!   nothing is in the log, so the device is mounted `ro,norecovery`.
//! - Dirty, or not known: the kernel replays the log into a throwaway
//!   device-mapper snapshot of the device, and that is mounted.  The
//!   snapshot target only reads its origin; its copy-on-write space is a
//!   sparse file under `RUN_DIR` (RAM on the rescue system), unlinked once
//!   its loop device has it.
//! - The kernel has the XFS already (`/sys/fs/xfs/NAME`: mounted, or a mount
//!   detached but still in use): mounted as if clean, since a second mount
//!   takes the kernel's own, and replays nothing.
//!
//! Without a snapshot to be had (no dmsetup or losetup, no dm-snapshot), the
//! caller refuses rather than read stale state or write the source.
//!
//! The snapshot goes away by itself with its mount: its loop device is
//! detached at once (the kernel then lets it go when device-mapper does)
//! and the snapshot is removed `--deferred` once mounted, so a plain
//! `umount DIR` leaves nothing behind.
//!
//! `bko-holt xfs-mount DEVICE DIR` (not in the usage; README.md; the dump's
//! `storage.backup_sources` hint names it for such an XFS) is a backup's
//! mount of one, the same way.  Exit status: 0 mounted, 1 refused or
//! failed, 2 bad arguments or not Linux.

use crate::sys::{RUN_DIR, Sys};

/// The options of a read-only mount that replays nothing: for a clean log
/// (or an XFS the kernel has already).  nouuid: every Tiny Hat disk's
/// TINYHAT has the same UUID, and a restore's has its source's.
pub const CLEAN_OPTIONS: &str = "ro,norecovery,nouuid,nodev,nosuid,noexec";
/// The options of the read-only mount of a snapshot, whose log the kernel
/// replays into the snapshot.
pub const REPLAY_OPTIONS: &str = "ro,nouuid,nodev,nosuid,noexec";

const USAGE: &str = "usage: bko-holt xfs-mount DEVICE DIR";

/// What an XFS's log needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Log {
    /// The kernel has the file system already (`/sys/fs/xfs/NAME`).
    Active,
    /// `xfs_logprint -t`: `state: <CLEAN>`.
    Clean,
    /// `xfs_logprint -t`: `state: <DIRTY>`.
    Dirty,
    /// Not known (why): handled as dirty.
    Unknown(String),
}

impl Log {
    /// Whether a mount with `CLEAN_OPTIONS` reads the current state.
    pub fn plain(&self) -> bool {
        matches!(self, Self::Active | Self::Clean)
    }
}

/// Whether `xfs_logprint -t`'s output says the log is clean; None when it
/// says neither clean nor dirty.
pub fn parse_logprint(out: &str) -> Option<bool> {
    let (_, rest) = out.split_once("state: <")?;
    match rest.split_once('>')?.0 {
        "CLEAN" => Some(true),
        "DIRTY" => Some(false),
        _ => None,
    }
}

/// What the log of the XFS on DEV (kernel name KNAME) needs.
pub fn state(sys: &Sys, dev: &str, kname: &str) -> Log {
    // autorewritten
    if crate::sys::safe_name(kname, b"-_") && sys.is_dir(&format!("/sys/fs/xfs/{kname}")) {
        return Log::Active;
    }
    if !sys.installed("xfs_logprint") {
        return Log::Unknown("no xfs_logprint".into());
    }
    let out = sys.run_any("xfs_logprint", &["-t", dev]);
    match out.as_deref().and_then(parse_logprint) {
        Some(true) => Log::Clean,
        Some(false) => Log::Dirty,
        None => Log::Unknown(format!("xfs_logprint -t {dev} gave no state")),
    }
}

/// Why LOG needs a replay, for a message.
pub fn why_replay(log: &Log) -> String {
    match log {
        Log::Unknown(why) => format!("whether its log is clean isn't known ({why})"),
        _ => "its log is dirty (not cleanly unmounted)".into(),
    }
}

/// A throwaway snapshot of a device (device-mapper's `snapshot` target),
/// at `dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub name: String,
    pub dev: String,
}

/// A throwaway snapshot of DEV, named for TAG.
///
/// # Errors
///
/// Why none could be made (a tool missing, no dm-snapshot), with what was
/// made undone.
pub fn snapshot(sys: &Sys, dev: &str, tag: &str) -> Result<Snapshot, String> {
    // autorewritten
    for tool in ["blockdev", "losetup", "dmsetup"] {
        if !sys.installed(tool) {
            return Err(format!("no {tool}"));
        }
    }
    let sectors: u64 = sys
        .run("blockdev", &["--getsz", dev])
        .and_then(|s| s.trim().parse().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("`blockdev --getsz {dev}` failed"))?;
    let name = format!("bko-holt-{}-{tag}", std::process::id());
    if !crate::sys::safe_name(&name, b"-_") {
        return Err(format!("{name}: not a name for a device-mapper device"));
    }
    let cow = format!("{RUN_DIR}/{name}.cow");
    make_cow(sys, &cow, sectors * 512).map_err(|e| format!("{cow}: {e}"))?;
    let created = map_snapshot(sys, &name, dev, sectors, &cow);
    // Made or not, the file's name goes; its pages go with the loop device.
    let _ = std::fs::remove_file(sys.p(&cow));
    created?;
    Ok(Snapshot {
        dev: format!("/dev/mapper/{name}"),
        name,
    })
}

/// The copy-on-write file at COW: new, private, sparse, LEN bytes.
fn make_cow(sys: &Sys, cow: &str, len: u64) -> std::io::Result<()> {
    // autoreviewed: original kept
    use std::os::unix::fs::OpenOptionsExt;
    // Where no command runs (dump's --sysroot) no snapshot can be made,
    // and nothing is made in the tree the dump describes.
    if !sys.runs_commands() {
        return Err(std::io::Error::other("no command runs here"));
    }
    std::fs::create_dir_all(sys.p(RUN_DIR))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(sys.p(cow))?
        .set_len(len)
}

/// Creates the device-mapper device NAME: DEV's SECTORS, with what is
/// written to them kept in the file COW, through a loop device.
fn map_snapshot(sys: &Sys, name: &str, dev: &str, sectors: u64, cow: &str) -> Result<(), String> {
    // autorewritten
    let lo = sys
        .run("losetup", &["--find", "--show", cow])
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("/dev/"))
        .ok_or_else(|| format!("`losetup --find --show {cow}` failed"))?;
    let table = format!("0 {sectors} snapshot {dev} {lo} N 8");
    let created = sys.run("dmsetup", &["create", name, "--table", &table]);
    // Detached at once, created or not: a device-mapper device has it open,
    // and the kernel detaches it once that lets go (autoclear).
    let _ = sys.run("losetup", &["-d", &lo]);
    created.map(drop).ok_or_else(|| {
        format!("`dmsetup create {name} --table '{table}'` failed (no dm-snapshot?)")
    })
}

/// S, now mounted, goes away by itself once unmounted.
pub fn release_when_unmounted(sys: &Sys, s: &Snapshot) -> bool {
    sys.run("dmsetup", &["remove", "--deferred", &s.name]).is_some()
}

/// S, not mounted, removed now.
pub fn remove(sys: &Sys, s: &Snapshot) -> bool {
    sys.run("dmsetup", &["remove", "--retry", &s.name]).is_some()
}

/// A read-only mount to make: the device, its options and the snapshot made
/// for it (to release once mounted, or remove if the mount fails).
pub type How = (String, &'static str, Option<Snapshot>);

/// How to mount the XFS on DEV (kernel name KNAME) read-only, with what the
/// log needed; why not, when it needs a replay and no snapshot can be made.
pub fn ready(sys: &Sys, dev: &str, kname: &str, tag: &str) -> (Log, Result<How, String>) {
    let log = state(sys, dev, kname);
    let how = if log.plain() {
        Ok((dev.to_string(), CLEAN_OPTIONS, None))
    } else {
        snapshot(sys, dev, tag).map(|s| (s.dev.clone(), REPLAY_OPTIONS, Some(s)))
    };
    (log, how)
}

/// Mounts the XFS on DEV at DIR read-only as `ready` says: what was done.
///
/// # Errors
///
/// Why not: no snapshot for a log that needs a replay, or the mount failed
/// (and its snapshot is removed).
pub fn mount(sys: &Sys, dev: &str, kname: &str, dir: &str) -> Result<String, String> {
    // autorewritten
    let (log, how) = ready(sys, dev, kname, "mount");
    let (from, opts, snap) = how.map_err(|e| {
        format!(
            "{dev}: {}, and no throwaway snapshot to replay it into could be made ({e}): \
             not mounted, as a mount without the log would read stale files and one with it \
             would write {dev}",
            why_replay(&log)
        )
    })?;
    if sys.run("mount", &["-t", "xfs", "-o", opts, &from, dir]).is_none() {
        if let Some(s) = &snap {
            remove(sys, s);
        }
        return Err(format!("`mount -t xfs -o {opts} {from} {dir}` failed"));
    }
    let done = match (&log, snap) {
        (Log::Active, _) => {
            "the kernel had it mounted already; mounted read-only from that".to_string()
        }
        (_, None) => "its log is clean; mounted read-only without recovery".to_string(),
        (_, Some(s)) => {
            let undo = if release_when_unmounted(sys, &s) {
                format!("`umount {dir}` removes the snapshot too")
            } else {
                format!("`umount {dir}`, then `dmsetup remove {}`", s.name)
            };
            format!(
                "{}: replayed into a throwaway snapshot ({}), {dev} not written; {undo}",
                why_replay(&log),
                s.dev
            )
        }
    };
    Ok(format!("{dev} at {dir}: {done}"))
}

/// DIR as a mount point, without a trailing `/`: absolute, not `/`, no `.`
/// or `..`.
fn plain_dir(dir: &str) -> Option<&str> {
    let dir = dir.trim_end_matches('/');
    let mut parts = dir.strip_prefix('/')?.split('/');
    parts.all(|c| !matches!(c, "" | "." | "..")).then_some(dir)
}

/// The command's arguments: DEVICE and DIR.
fn parse_args(args: &[String]) -> Result<(String, String), String> {
    device_and_dir(args, USAGE)
}

/// ARGS as DEVICE and DIR (a device under /dev, a mount point), or why
/// not, ending with USAGE: `xfs-mount`'s and `ro-mount`'s
/// (`crate::rolog`).
pub(crate) fn device_and_dir(args: &[String], usage: &str) -> Result<(String, String), String> {
    // autorewritten
    let [dev, dir] = args else {
        return Err(usage.to_string());
    };
    if args.iter().any(|a| a.contains('\0')) {
        return Err(format!("a NUL in an argument\n{usage}"));
    }
    if dev.strip_prefix("/dev/").is_none_or(str::is_empty) {
        return Err(format!("{dev:?} isn't a device (/dev/...)\n{usage}"));
    }
    let Some(dir) = plain_dir(dir) else {
        return Err(format!(
            "{dir:?} isn't a directory to mount on \
             (an absolute path other than /, without . or ..)\n{usage}"
        ));
    };
    Ok((dev.clone(), dir.to_string()))
}

/// `bko-holt xfs-mount DEVICE DIR`.
pub fn main(args: &[String]) -> u8 {
    let (status, message) = match xfs_mount(args) {
        Ok(done) => (0, done),
        Err(failed) => failed,
    };
    eprintln!("bko-holt xfs-mount: {message}");
    status
}

/// The command: what was done, or its exit status and why not.
fn xfs_mount(args: &[String]) -> Result<String, (u8, String)> {
    // autorewritten
    let (dev, dir) = parse_args(args).map_err(|e| (2, e))?;
    if !cfg!(target_os = "linux") {
        return Err((2, "Linux only".into()));
    }
    let sys = Sys::host();
    if !sys.privileged {
        return Err((1, "run it as root".into()));
    }
    // /dev/mapper/NAME is a link to the kernel's own name, /dev/dm-N.
    let node = std::fs::canonicalize(&dev).map_err(|e| (1, format!("{dev}: {e}")))?;
    let kname = node.file_name().unwrap_or_default().to_string_lossy();
    mount(&sys, &dev, &kname, &dir).map_err(|e| (1, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::Runner;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    const CLEAN: &str = "    data device: 0xfd03\n    log device: 0xfd03 daddr: 1048608 length: 8192\n\n    log tail: 26 head: 26 state: <CLEAN>\n";
    const DIRTY: &str = "    data device: 0xfd03\n    log device: 0xfd03 daddr: 1048608 length: 8192\n\n    log tail: 26 head: 58 state: <DIRTY>\n";

    /// A command or question, by how its line in the transcript starts, and
    /// its answer; None: the command fails, the tool isn't installed.
    type Answer = (&'static str, Option<&'static str>);

    /// The answers for a dirty log where all goes well; any other command
    /// succeeds and says nothing.
    const ALL_WELL: [Answer; 3] = [
        ("run_any xfs_logprint", Some(DIRTY)),
        ("run blockdev", Some("16384\n")),
        ("run losetup --find", Some("/dev/loop7\n")),
    ];

    /// The transcript of a look at the log of /dev/sdb3.
    const LOOK: [&str; 2] = ["installed xfs_logprint", "run_any xfs_logprint -t /dev/sdb3"];
    /// The transcript of a snapshot of /dev/sdb3, tagged `mount`.
    const SNAPSHOT: [&str; 7] = [
        "installed blockdev",
        "installed losetup",
        "installed dmsetup",
        "run blockdev --getsz /dev/sdb3",
        "run losetup --find --show /run/bko-holt/bko-holt-PID-mount.cow [mode 600, 8388608 bytes]",
        "run dmsetup create bko-holt-PID-mount --table '0 16384 snapshot /dev/sdb3 /dev/loop7 N 8' [mode 600, 8388608 bytes]",
        "run losetup -d /dev/loop7 [mode 600, 8388608 bytes]",
    ];
    const MOUNT_CLEAN: &str =
        "run mount -t xfs -o ro,norecovery,nouuid,nodev,nosuid,noexec /dev/sdb3 /mnt/x";
    const MOUNT_SNAPSHOT: &str = "run mount -t xfs -o ro,nouuid,nodev,nosuid,noexec /dev/mapper/bko-holt-PID-mount /mnt/x";

    /// Answers from a table, and writes the transcript: a line for each
    /// command (and which way it's run) and each question whether a tool is
    /// installed, with the files under `RUN_DIR` at that moment.
    struct Script {
        root: PathBuf,
        answers: Vec<Answer>,
        transcript: Rc<RefCell<Vec<String>>>,
    }

    impl Script {
        fn answer(&self, how: &str, prog: &str, args: &[&str]) -> Option<String> {
            let quoted = |a: &&str| if a.contains(' ') { format!("'{a}'") } else { (*a).to_string() };
            let words: Vec<String> = [how, prog].iter().chain(args).map(quoted).collect();
            let line = words.join(" ");
            let known = self.answers.iter().find(|(start, _)| line.starts_with(start));
            self.transcript.borrow_mut().push(masked(&(line + &run_files(&self.root))));
            known.map_or(Some(""), |(_, answer)| *answer).map(String::from)
        }
    }

    impl Runner for Script {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.answer("run", prog, args)
        }
        fn run_any(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.answer("run_any", prog, args)
        }
        fn installed(&self, prog: &str) -> bool {
            self.answer("installed", prog, &[]).is_some()
        }
    }

    /// The mode and length of each file under `RUN_DIR`, as the transcript
    /// has them.
    fn run_files(root: &Path) -> String {
        // autorewritten
        use std::os::unix::fs::MetadataExt;
        let Ok(dir) = root.join(RUN_DIR.trim_start_matches('/')).read_dir() else {
            return String::new();
        };
        let files: Vec<String> = dir
            .map(|f| f.unwrap().metadata().unwrap())
            .map(|m| format!(" [mode {:o}, {} bytes]", m.mode() & 0o7777, m.len()))
            .collect();
        files.concat()
    }

    /// A snapshot's name as it is in this process.
    fn name(tag: &str) -> String {
        format!("bko-holt-{}-{tag}", std::process::id())
    }

    /// TEXT with PID for this process's in a snapshot's name.
    fn masked(text: &str) -> String {
        text.replace(&name(""), "bko-holt-PID-")
    }

    /// A system of its own files, and the transcript of what is run on it.
    struct Fake {
        tree: Tree,
        sys: Sys,
        transcript: Rc<RefCell<Vec<String>>>,
    }

    impl Fake {
        /// `ALL_WELL`, but for CHANGED.
        fn new(changed: &[Answer]) -> Self {
            // autorewritten
            let tree = Tree::new("xfslog");
            let transcript = Rc::default();
            let script = Script {
                root: tree.root().into(),
                answers: [changed, &ALL_WELL].concat(),
                transcript: Rc::clone(&transcript),
            };
            let sys = Sys::new(tree.root(), Box::new(script), true);
            Self { tree, sys, transcript }
        }
        fn snapshot(&self) -> Result<Snapshot, String> {
            snapshot(&self.sys, "/dev/sdb3", "mount").map_err(|e| masked(&e))
        }
        fn mount(&self) -> Result<String, String> {
            let done = mount(&self.sys, "/dev/sdb3", "sdb3", "/mnt/x");
            done.map(|what| masked(&what)).map_err(|e| masked(&e))
        }
        /// The transcript is PARTS, and no file is left under `RUN_DIR`.
        #[track_caller]
        fn assert_ran(&self, parts: &[&[&str]]) {
            assert_eq!(*self.transcript.borrow(), parts.concat());
            assert_eq!(run_files(self.tree.root()), "");
        }
    }

    #[test]
    fn logprint_states() {
        assert_eq!(parse_logprint(CLEAN), Some(true));
        assert_eq!(parse_logprint(DIRTY), Some(false));
        // The first state counts.
        assert_eq!(parse_logprint("state: <DIRTY> state: <CLEAN>"), Some(false));
        for none in ["", "CLEAN>", "state: <WHAT>", "state: <CLEAN", "state: <>", "state: <clean>"] {
            assert_eq!(parse_logprint(none), None, "{none:?}");
        }
    }

    #[test]
    fn what_a_log_needs() {
        // autorewritten
        let no_state = Log::Unknown("xfs_logprint -t /dev/sdb3 gave no state".into());
        let no_tool = Log::Unknown("no xfs_logprint".into());
        for (answer, log, plain, asked) in [
            (("run_any xfs_logprint", Some(CLEAN)), Log::Clean, true, 2),
            (("run_any xfs_logprint", Some(DIRTY)), Log::Dirty, false, 2),
            (("run_any xfs_logprint", Some("bad magic")), no_state.clone(), false, 2),
            (("run_any xfs_logprint", None), no_state, false, 2),
            (("installed xfs_logprint", None), no_tool, false, 1),
        ] {
            let fake = Fake::new(&[answer]);
            assert_eq!(state(&fake.sys, "/dev/sdb3", "sdb3"), log);
            assert_eq!(log.plain(), plain, "{log:?}");
            fake.assert_ran(&[&LOOK[..asked]]);
        }
    }

    /// An XFS the kernel has: nothing is asked of its log.
    #[test]
    fn active_by_its_kernel_name() {
        // autorewritten
        let fake = Fake::new(&[]);
        fake.tree.dir("/sys/fs/xfs/dm-3").dir("/sys/fs/xfs/a_b").file("/sys/fs/xfs/sdb3", "");
        for kname in ["dm-3", "a_b"] {
            assert_eq!(state(&fake.sys, "/dev/mapper/x", kname), Log::Active);
        }
        fake.assert_ran(&[]);
        assert!(Log::Active.plain());
        // Not a directory, not there, or no kernel name at all.
        for kname in ["sdb3", "sdb4", "", ".", "..", "../xfs"] {
            assert_eq!(state(&fake.sys, "/dev/mapper/x", kname), Log::Dirty, "{kname:?}");
        }
    }

    #[test]
    fn why_a_replay() {
        assert_eq!(why_replay(&Log::Dirty), "its log is dirty (not cleanly unmounted)");
        assert_eq!(
            why_replay(&Log::Unknown("a reason".into())),
            "whether its log is clean isn't known (a reason)"
        );
    }

    #[test]
    fn a_snapshot() {
        // One whose loop device can't be detached is as good.
        for changed in [&[][..], &[("run losetup -d", None)]] {
            let fake = Fake::new(changed);
            let name = name("mount");
            let dev = format!("/dev/mapper/{name}");
            assert_eq!(fake.snapshot(), Ok(Snapshot { name, dev }));
            fake.assert_ran(&[&SNAPSHOT]);
        }
    }

    /// Each failure ends the snapshot there, with what was made undone.
    #[test]
    fn no_snapshot() {
        // autorewritten
        let no_size = "`blockdev --getsz /dev/sdb3` failed";
        let no_loop = "`losetup --find --show /run/bko-holt/bko-holt-PID-mount.cow` failed";
        let no_dm = "`dmsetup create bko-holt-PID-mount --table '0 16384 snapshot /dev/sdb3 /dev/loop7 N 8'` failed (no dm-snapshot?)";
        for (failure, why, steps) in [
            (("installed blockdev", None), "no blockdev", 1),
            (("installed losetup", None), "no losetup", 2),
            (("installed dmsetup", None), "no dmsetup", 3),
            (("run blockdev", None), no_size, 4),
            (("run blockdev", Some("0\n")), no_size, 4),
            (("run blockdev", Some("many\n")), no_size, 4),
            (("run losetup --find", None), no_loop, 5),
            (("run losetup --find", Some("loop7\n")), no_loop, 5),
            // The loop device is let go too.
            (("run dmsetup create", None), no_dm, 7),
        ] {
            let fake = Fake::new(&[failure]);
            assert_eq!(fake.snapshot(), Err(why.into()), "{failure:?}");
            fake.assert_ran(&[&SNAPSHOT[..steps]]);
            // Nor is the directory made before it's needed.
            assert_eq!(fake.sys.is_dir(RUN_DIR), steps > 4, "{failure:?}");
        }
    }

    #[test]
    fn no_snapshot_with_a_bad_name() {
        let fake = Fake::new(&[]);
        assert_eq!(
            snapshot(&fake.sys, "/dev/sdb3", "a/b").map_err(|e| masked(&e)),
            Err("bko-holt-PID-a/b: not a name for a device-mapper device".into())
        );
        fake.assert_ran(&[&SNAPSHOT[..4]]);
    }

    /// A file that is there already is another's: neither used nor removed.
    #[test]
    fn no_snapshot_over_another_file() {
        let fake = Fake::new(&[]);
        let cow = format!("{RUN_DIR}/{}.cow", name("mount"));
        fake.tree.file(&cow, "another's");
        assert_eq!(
            fake.snapshot(),
            Err("/run/bko-holt/bko-holt-PID-mount.cow: File exists (os error 17)".into())
        );
        assert_eq!(std::fs::read(fake.tree.p(&cow)).unwrap(), b"another's");
    }

    /// 2^63 bytes, more than a file can have: the one failure that leaves
    /// the file, empty.
    #[test]
    fn no_snapshot_of_an_impossible_size() {
        let fake = Fake::new(&[("run blockdev", Some("18014398509481984\n"))]);
        let why = fake.snapshot().unwrap_err();
        assert!(why.starts_with("/run/bko-holt/bko-holt-PID-mount.cow: "), "{why}");
        assert_eq!(*fake.transcript.borrow(), SNAPSHOT[..4]);
        assert_eq!(run_files(fake.tree.root()), " [mode 600, 0 bytes]");
    }

    /// Under dump's --sysroot nothing is made in the tree.
    #[test]
    fn no_snapshot_in_a_sysroot() {
        let tree = Tree::new("xfslog-sysroot");
        let sys = Sys::sysroot(tree.root(), true);
        assert_eq!(
            snapshot(&sys, "/dev/sdb3", "mount"),
            Err("`blockdev --getsz /dev/sdb3` failed".into())
        );
        assert_eq!(tree.root().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_snapshot_goes() {
        // autorewritten
        let s = Snapshot { name: "snap".into(), dev: "/dev/mapper/snap".into() };
        for (answer, went) in [(Some(""), true), (None, false)] {
            let fake = Fake::new(&[("run dmsetup remove", answer)]);
            assert_eq!(release_when_unmounted(&fake.sys, &s), went);
            assert_eq!(remove(&fake.sys, &s), went);
            fake.assert_ran(&[&[
                "run dmsetup remove --deferred snap",
                "run dmsetup remove --retry snap",
            ]]);
        }
    }

    #[test]
    fn ready_to_mount() {
        // autorewritten
        let ready = |changed| ready(&Fake::new(changed).sys, "/dev/sdb3", "sdb3", "tiny_hat-1");
        assert_eq!(
            ready(&[("run_any xfs_logprint", Some(CLEAN))]),
            (Log::Clean, Ok(("/dev/sdb3".into(), CLEAN_OPTIONS, None)))
        );
        let name = name("tiny_hat-1");
        let dev = format!("/dev/mapper/{name}");
        assert_eq!(
            ready(&[]),
            (Log::Dirty, Ok((dev.clone(), REPLAY_OPTIONS, Some(Snapshot { name, dev }))))
        );
        assert_eq!(
            ready(&[("installed losetup", None)]),
            (Log::Dirty, Err("no losetup".into()))
        );
    }

    /// Nothing to replay: the device itself, without recovery.
    #[test]
    fn mounts_a_clean_one_without_recovery() {
        // autorewritten
        let fake = Fake::new(&[("run_any xfs_logprint", Some(CLEAN))]);
        assert_eq!(
            fake.mount().unwrap(),
            "/dev/sdb3 at /mnt/x: its log is clean; mounted read-only without recovery"
        );
        fake.assert_ran(&[&LOOK, &[MOUNT_CLEAN]]);

        let fake = Fake::new(&[]);
        fake.tree.dir("/sys/fs/xfs/sdb3");
        assert_eq!(
            fake.mount().unwrap(),
            "/dev/sdb3 at /mnt/x: the kernel had it mounted already; mounted read-only from that"
        );
        fake.assert_ran(&[&[MOUNT_CLEAN]]);
    }

    /// Dirty: only a snapshot is mounted, and it goes with its mount.
    #[test]
    fn mounts_a_snapshot_of_a_dirty_one() {
        // autorewritten
        const RELEASE: &str = "run dmsetup remove --deferred bko-holt-PID-mount";
        let fake = Fake::new(&[]);
        assert_eq!(
            fake.mount().unwrap(),
            "/dev/sdb3 at /mnt/x: its log is dirty (not cleanly unmounted): replayed into a throwaway snapshot (/dev/mapper/bko-holt-PID-mount), /dev/sdb3 not written; `umount /mnt/x` removes the snapshot too"
        );
        fake.assert_ran(&[&LOOK, &SNAPSHOT, &[MOUNT_SNAPSHOT, RELEASE]]);

        // Not known: as dirty.  And a snapshot that has to be removed by hand.
        let fake = Fake::new(&[("installed xfs_logprint", None), ("run dmsetup remove", None)]);
        assert_eq!(
            fake.mount().unwrap(),
            "/dev/sdb3 at /mnt/x: whether its log is clean isn't known (no xfs_logprint): replayed into a throwaway snapshot (/dev/mapper/bko-holt-PID-mount), /dev/sdb3 not written; `umount /mnt/x`, then `dmsetup remove bko-holt-PID-mount`"
        );
        fake.assert_ran(&[&LOOK[..1], &SNAPSHOT, &[MOUNT_SNAPSHOT, RELEASE]]);
    }

    #[test]
    fn a_failed_mount_leaves_no_snapshot() {
        // autorewritten
        let fake = Fake::new(&[("run mount", None)]);
        assert_eq!(
            fake.mount().unwrap_err(),
            "`mount -t xfs -o ro,nouuid,nodev,nosuid,noexec /dev/mapper/bko-holt-PID-mount /mnt/x` failed"
        );
        let remove = "run dmsetup remove --retry bko-holt-PID-mount";
        fake.assert_ran(&[&LOOK, &SNAPSHOT, &[MOUNT_SNAPSHOT, remove]]);

        let fake = Fake::new(&[("run mount", None), ("run_any xfs_logprint", Some(CLEAN))]);
        assert_eq!(
            fake.mount().unwrap_err(),
            "`mount -t xfs -o ro,norecovery,nouuid,nodev,nosuid,noexec /dev/sdb3 /mnt/x` failed"
        );
        fake.assert_ran(&[&LOOK, &[MOUNT_CLEAN]]);
    }

    /// No snapshot for a dirty log: the device isn't mounted instead.
    #[test]
    fn refuses_a_dirty_one_without_a_snapshot() {
        let fake = Fake::new(&[("installed dmsetup", None)]);
        assert_eq!(
            fake.mount().unwrap_err(),
            "/dev/sdb3: its log is dirty (not cleanly unmounted), and no throwaway snapshot to replay it into could be made (no dmsetup): not mounted, as a mount without the log would read stale files and one with it would write /dev/sdb3"
        );
        fake.assert_ran(&[&LOOK, &SNAPSHOT[..3]]);
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn good_arguments() {
        for (dev, dir, plain) in [
            ("/dev/vdb3", "/mnt", "/mnt"),
            ("/dev/mapper/a b", "/run/x/persist//", "/run/x/persist"),
            ("/dev/x", "/.a/b../...", "/.a/b../..."),
        ] {
            let want = Ok((dev.to_string(), plain.to_string()));
            assert_eq!(parse_args(&strings(&[dev, dir])), want);
        }
    }

    #[test]
    fn bad_arguments() {
        // autorewritten
        for args in [&[][..], &["/dev/vdb3"], &["/dev/vdb3", "/mnt", "x"], &["\0"]] {
            assert_eq!(
                parse_args(&strings(args)),
                Err("usage: bko-holt xfs-mount DEVICE DIR".into())
            );
        }
        let refused = |dev, dir| device_and_dir(&strings(&[dev, dir]), "USAGE").unwrap_err();
        for (dev, dir) in [("vdb\0", "/mnt"), ("/dev/vdb3", "/mnt\0")] {
            assert_eq!(refused(dev, dir), "a NUL in an argument\nUSAGE");
        }
        for dev in ["", "vdb3", "/dev", "/dev/", "/tmp/dev/x"] {
            assert_eq!(
                refused(dev, "mnt"),
                format!("{dev:?} isn't a device (/dev/...)\nUSAGE")
            );
        }
        for dir in ["", "/", "//", "mnt", "//mnt", "/a//b", "/a/./b", "/a/../b", "/a/.."] {
            assert_eq!(
                refused("/dev/vdb3", dir),
                format!("{dir:?} isn't a directory to mount on (an absolute path other than /, without . or ..)\nUSAGE")
            );
        }
    }

    /// `main` as far as it goes without a device: its words and exit status,
    /// from this same test in a child process, whose standard error can be
    /// read.
    #[cfg(target_os = "linux")]
    #[test]
    fn main_says_why_not() {
        // autorewritten
        const CHILD: &str = "BKO_HOLT_XFSLOG_MAIN";
        const NONE: &str = "/dev/bko-holt-no-such-device";
        if std::env::var_os(CHILD).is_some() {
            for args in [&[][..], &[NONE, "/mnt"]] {
                let status = main(&strings(args));
                eprintln!("exit status {status}");
            }
            return;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "xfslog::tests::main_says_why_not", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let why = if crate::sys::euid() == 0 {
            format!("{NONE}: No such file or directory (os error 2)")
        } else {
            "run it as root".into()
        };
        assert_eq!(
            String::from_utf8_lossy(&child.stderr),
            format!(
                "bko-holt xfs-mount: usage: bko-holt xfs-mount DEVICE DIR\nexit status 2\nbko-holt xfs-mount: {why}\nexit status 1\n"
            )
        );
    }
}
