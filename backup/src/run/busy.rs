//! A busy system defers the run (docs/design/bko-backup.md, Run step 1 and
//! "Consistency model", decision 9): a package manager at work, or an
//! updater from bs1-common's `UPDATERS` list active.  Each check only looks:
//! a lock is asked about (`F_GETLK`, /proc/locks), never taken, so a package
//! manager starting at this instant is never refused because of it.  Only
//! root's write locks on the managers' own files count, and only root's
//! emerge: no other user can hold the backups off.

/// The package managers' locks: (manager, file).  dpkg, rpm and xbps lock
/// with fcntl, apk with flock.  The others are told by something else:
/// pacman by `PACMAN_LOCK`, zypper by `ZYPP_PID`, emerge by `BUSY_COMMS`.
pub const LOCKS: &[(&str, &str)] = &[
    ("dpkg", "/var/lib/dpkg/lock-frontend"),
    ("dpkg", "/var/lib/dpkg/lock"),
    ("rpm", "/var/lib/rpm/.rpm.lock"),
    ("rpm", "/usr/lib/sysimage/rpm/.rpm.lock"),
    ("xbps", "/var/db/xbps/lock"),
    ("apk", "/lib/apk/db/lock"),
];

/// pacman's lock file: there while pacman runs, or after it was killed
/// (pacman itself then refuses to run until it is removed).
pub const PACMAN_LOCK: &str = "/var/lib/pacman/db.lck";

/// zypper's (libzypp's) pid file.
pub const ZYPP_PID: &str = "/run/zypp.pid";

/// The process names that are a package manager at work: emerge (Gentoo's
/// portage has no one lock file for the whole run), counted only where
/// Portage is installed (`PORTAGE`) and only when root runs it.
pub const BUSY_COMMS: &[&str] = &["emerge"];

/// Portage's own folder: there only on a system that has emerge.
pub const PORTAGE: &str = "/usr/lib/portage";

/// bs1-common's `UPDATERS`: the units whose activity is an update under way.
pub const UPDATERS: &[&str] = &[
    "uupd",
    "rpm-ostreed-automatic",
    "bootc-fetch-apply-updates",
    "vanilla-updates",
    "atomupd",
    "rauc",
    "systemd-sysupdate-update",
    "systemd-sysupdate-reboot",
    "kde-linux-sysupdated",
];

/// A lock /proc/locks lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcLock {
    /// FLOCK, POSIX, OFDLCK, LEASE ...
    pub kind: String,
    /// It is a write (exclusive) lock.
    pub write: bool,
    /// Its holder as /proc/locks gives it: -1 for an OFD lock; one held
    /// from out of this PID namespace isn't listed.
    pub pid: i64,
    pub major: u32,
    pub minor: u32,
    pub ino: u64,
}

/// Each lock in /proc/locks' TEXT; a line that isn't one is left out.
pub fn proc_locks(text: &str) -> Vec<ProcLock> {
    text.lines().filter_map(proc_lock).collect()
}

/// The lock on LINE: `1: FLOCK  ADVISORY  WRITE 1234 08:02:131 0 EOF` (id,
/// kind, advisory or mandatory, mode, pid, device in hex and inode, start,
/// end).  None for a blocked waiter's (`1: -> FLOCK ...`): it holds nothing.
fn proc_lock(line: &str) -> Option<ProcLock> {
    // autorewritten
    let [_, kind, _, mode, pid, file, ..] = line.split_whitespace().collect::<Vec<_>>()[..] else {
        return None;
    };
    if kind == "->" {
        return None;
    }
    let [major, minor, ino] = file.split(':').collect::<Vec<_>>()[..] else {
        return None;
    };
    Some(ProcLock {
        kind: kind.to_string(),
        write: mode == "WRITE",
        pid: pid.parse().ok()?,
        major: u32::from_str_radix(major, 16).ok()?,
        minor: u32::from_str_radix(minor, 16).ok()?,
        ino: ino.parse().ok()?,
    })
}

/// Whether LOCKS hold a write flock on the file of inode INO on one of
/// DEVS, held by root (ROOT says whether a pid is root's).  DEVS are the
/// file's `stat` device and its mount's: /proc/locks gives the latter, and
/// a btrfs's subvolumes stat with devices of their own.  A read lock, another
/// user's, or a lock on another file system with that inode number never
/// counts: no user can hold off the backups by locking a file of their own.
pub fn flock_held(
    locks: &[ProcLock],
    ino: u64,
    devs: &[(u32, u32)],
    root: &dyn Fn(i64) -> bool,
) -> bool {
    locks
        .iter()
        .any(|l| is_write_flock(l, ino, devs) && root(l.pid))
}

/// The process of LOCKS that holds a write flock on the file of inode INO
/// on one of DEVS (as for `flock_held`), whoever runs it.
pub fn flock_pid(locks: &[ProcLock], ino: u64, devs: &[(u32, u32)]) -> Option<i64> {
    let lock = locks.iter().find(|l| is_write_flock(l, ino, devs))?;
    Some(lock.pid)
}

/// Whether LOCK is a write flock on the file of inode INO on one of DEVS.
fn is_write_flock(lock: &ProcLock, ino: u64, devs: &[(u32, u32)]) -> bool {
    lock.kind == "FLOCK"
        && lock.write
        && lock.ino == ino
        && devs.contains(&(lock.major, lock.minor))
}

/// The device (major, minor) of mount `mnt_id` in mountinfo's TEXT.
pub fn mount_devno(text: &str, mnt_id: u32) -> Option<(u32, u32)> {
    let mounts = bko_holt::mounts::parse_mountinfo(text);
    let mount = mounts.iter().find(|m| m.id == mnt_id)?;
    let (major, minor) = mount.devno.split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Whether /proc/PID/status's TEXT gives effective user ID 0 (`Uid:`, then
/// the real, effective, saved and file system IDs).
pub fn status_root(text: &str) -> bool {
    text.lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().nth(1))
        == Some("0")
}

/// The process zypp's pid file TEXT names, if it is live (ALIVE).
pub fn zypp_busy(text: &str, alive: &dyn Fn(u32) -> bool) -> Option<u32> {
    let pid = text.trim().parse().ok()?;
    (pid > 0 && alive(pid)).then_some(pid)
}

/// The updaters at work by `systemctl is-active U...` (OUT, one state a
/// line, in UPDATERS' order): active, activating or reloading.
pub fn active_updaters(out: &str) -> Vec<&'static str> {
    UPDATERS
        .iter()
        .zip(out.lines())
        .filter(|(_, state)| matches!(state.trim(), "active" | "activating" | "reloading"))
        .map(|(unit, _)| *unit)
        .collect()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{
        BUSY_COMMS, LOCKS, PACMAN_LOCK, PORTAGE, UPDATERS, ZYPP_PID, active_updaters, flock_held,
        flock_pid, mount_devno, proc_locks, status_root, zypp_busy,
    };
    use std::fs::{File, Metadata};
    use std::os::fd::AsRawFd;
    use std::os::raw::{c_int, c_short};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;
    use std::time::Duration;

    #[repr(C)]
    #[allow(clippy::struct_field_names, reason = "struct flock's own names")]
    struct Flock {
        l_type: c_short,
        l_whence: c_short,
        l_start: i64,
        l_len: i64,
        l_pid: c_int,
    }
    const F_GETLK: c_int = 5;
    const F_RDLCK: c_short = 0;
    const F_UNLCK: c_short = 2;

    /// These architectures have an `O_NOFOLLOW` of their own.
    const ARM_FLAGS: bool = cfg!(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64"
    ));
    const O_NOFOLLOW: i32 = if ARM_FLAGS { 0o100_000 } else { 0o400_000 };
    const O_NONBLOCK: i32 = 0o4000;

    // SAFETY: fcntl(2) with F_GETLK reads and writes one struct flock
    // through its third argument; on Linux's 64-bit targets that struct is
    // (short, short, off_t, off_t, pid_t) as `Flock` is laid out.
    unsafe extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }

    /// Who holds an fcntl write lock on any part of F: its pid (0 when it is
    /// out of this PID namespace, -1 for an OFD lock); None when no one
    /// does.  Asked as a read lock would be, so only a write lock answers: a
    /// read lock, which anyone who can read the file can take, never does; a
    /// write lock needs the file open for writing.
    fn fcntl_holder(f: &File) -> Option<i64> {
        // autorewritten
        // From the start (whence and start 0) to the end, however far (len 0).
        let mut lock = Flock {
            l_type: F_RDLCK,
            l_whence: 0,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        // SAFETY: F_GETLK reads and fills LOCK, a valid struct flock that
        // lives across the call; the descriptor is open.
        let rc = unsafe { fcntl(f.as_raw_fd(), F_GETLK, &raw mut lock) };
        (rc == 0 && lock.l_type != F_UNLCK).then_some(i64::from(lock.l_pid))
    }

    /// FILE opened only to be asked about: a symlink there isn't followed,
    /// and a FIFO isn't waited on.
    fn open(file: &Path) -> Option<(File, Metadata)> {
        let f = File::options()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(file)
            .ok()?;
        let meta = f.metadata().ok()?;
        Some((f, meta))
    }

    /// The (major, minor) of DEV, a `stat` device number, which has each in
    /// two pieces (makedev(3)).
    fn devno(dev: u64) -> (u32, u32) {
        let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
        let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
        // Masked to 32 bits, each always fits.
        let fits = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
        (fits(major), fits(minor))
    }

    /// The device of the mount the open file F is on (its `mnt_id` in
    /// /proc/self/fdinfo, found in this thread's mountinfo).
    fn mount_of(f: &File) -> Option<(u32, u32)> {
        let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).ok()?;
        let id = info.lines().find_map(|l| l.strip_prefix("mnt_id:"))?;
        let id = id.trim().parse().ok()?;
        let mounts = crate::ns::read_lossy("/proc/thread-self/mountinfo").ok()?;
        mount_devno(&mounts, id)
    }

    /// The devices /proc/locks may give for the open file F (META its
    /// metadata): see `flock_held`.
    fn devices(f: &File, meta: &Metadata) -> Vec<(u32, u32)> {
        let mut devs = vec![devno(meta.dev())];
        devs.extend(mount_of(f));
        devs
    }

    /// Whether process PID runs as root (effective user ID 0).
    pub fn pid_root(pid: i64) -> bool {
        root_under(Path::new("/proc"), pid)
    }

    /// `pid_root`, with PROC for `/proc`.  The status is read whatever its
    /// bytes: the kernel can cut a process's name inside a letter.
    pub(super) fn root_under(proc: &Path, pid: i64) -> bool {
        pid > 0
            && crate::ns::read_lossy(proc.join(format!("{pid}/status")))
                .is_ok_and(|t| status_root(&t))
    }

    /// The locks of LIST (manager, file) root holds for writing, each
    /// said: an fcntl lock asked about with `F_GETLK`, an flock found in
    /// /proc/locks by the file's device and inode.  ROOT says whether a
    /// pid is root's (`pid_root`).
    pub fn locks_held_by(list: &[(&str, &str)], root: &dyn Fn(i64) -> bool) -> Vec<String> {
        // autorewritten
        let locks = proc_locks(&std::fs::read_to_string("/proc/locks").unwrap_or_default());
        let said = |&(who, file): &(&str, &str)| {
            let (f, meta) = open(Path::new(file)).filter(|(_, m)| m.is_file())?;
            // Whose a lock is can't be asked for a pid out of this namespace
            // (0) or an OFD lock's (-1).  It counts: its holder could open
            // the file for writing.
            let by_fcntl = fcntl_holder(&f).filter(|&pid| pid <= 0 || root(pid));
            let by_flock = flock_held(&locks, meta.ino(), &devices(&f, &meta), root);
            match by_fcntl {
                Some(pid) => Some(format!("{who} holds its lock {file} (pid {pid})")),
                None => by_flock.then(|| format!("{who} holds its lock {file}")),
            }
        };
        list.iter().filter_map(said).collect()
    }

    /// The process that holds a write flock on FILE (its pid), whoever runs
    /// it, asked as `locks_held_by` asks; FILE may be a directory too.
    /// None: none does, FILE isn't there, or /proc/locks can't be read.
    pub fn flock_holder(file: &Path) -> Option<i64> {
        let (f, meta) = open(file)?;
        let devs = devices(&f, &meta);
        let locks = std::fs::read_to_string("/proc/locks").ok()?;
        flock_pid(&proc_locks(&locks), meta.ino(), &devs)
    }

    /// `locks_held_by` root.
    pub fn locks_held(list: &[(&str, &str)]) -> Vec<String> {
        locks_held_by(list, &pid_root)
    }

    /// Why the system is busy: one line per manager or updater at work.
    pub fn busy() -> Vec<String> {
        let mut why = locks_held(LOCKS);
        why.extend(pacman());
        why.extend(zypper());
        why.extend(emerge());
        why.extend(updaters());
        why
    }

    fn pacman() -> Option<String> {
        Path::new(PACMAN_LOCK).exists().then(|| {
            format!(
                "pacman holds its lock {PACMAN_LOCK} \
                 (or a killed pacman left it: remove it once no pacman runs)"
            )
        })
    }

    fn zypper() -> Option<String> {
        let text = std::fs::read_to_string(ZYPP_PID).ok()?;
        let pid = zypp_busy(&text, &alive)?;
        Some(format!("zypper runs (pid {pid}, {ZYPP_PID})"))
    }

    fn alive(pid: u32) -> bool {
        Path::new(&format!("/proc/{pid}")).exists()
    }

    /// Root's processes with a name of `BUSY_COMMS`, where Portage is.
    fn emerge() -> Vec<String> {
        // autorewritten
        if !Path::new(PORTAGE).exists() {
            return Vec::new();
        }
        let Ok(proc) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        let said = |entry: std::fs::DirEntry| {
            let name = entry.file_name();
            let pid = name.to_str()?;
            if !pid.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let comm = std::fs::read_to_string(entry.path().join("comm")).ok()?;
            let comm = comm.trim();
            (BUSY_COMMS.contains(&comm) && pid.parse().is_ok_and(pid_root))
                .then(|| format!("{comm} runs (pid {pid})"))
        };
        proc.flatten().filter_map(said).collect()
    }

    /// The updaters at work; none where there is no systemctl.
    fn updaters() -> Vec<String> {
        // autorewritten
        let args = [&["is-active"], UPDATERS].concat();
        // Its exit code says only whether any is active: the output, which.
        let Ok(o) = crate::tool::system("systemctl", &args, Duration::from_secs(60)) else {
            return Vec::new();
        };
        active_updaters(&o.stdout)
            .iter()
            .map(|u| format!("the updater {u} is active"))
            .collect()
    }
}

#[cfg(target_os = "linux")]
pub use linux::{busy, flock_holder, locks_held, locks_held_by, pid_root};

/// Off Linux nothing is checked (the run refuses before it gets here).
#[cfg(not(target_os = "linux"))]
pub fn busy() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_read() {
        let t = "1: POSIX  ADVISORY  WRITE 1234 08:02:131 0 EOF\n\
                 1: -> POSIX  ADVISORY  WRITE 1240 08:02:131 0 EOF\n\
                 2: FLOCK  ADVISORY  WRITE 99 00:2c:7 0 EOF\n\
                 3: OFDLCK ADVISORY  READ  -1 fd:01:5 0 EOF\n\
                 junk\n";
        let l = proc_locks(t);
        let got: Vec<(&str, bool, i64, u32, u32, u64)> = l
            .iter()
            .map(|l| (l.kind.as_str(), l.write, l.pid, l.major, l.minor, l.ino))
            .collect();
        assert_eq!(
            got,
            [
                ("POSIX", true, 1234, 8, 2, 131),
                ("FLOCK", true, 99, 0, 0x2c, 7),
                ("OFDLCK", false, -1, 0xfd, 1, 5)
            ]
        );
    }

    /// Only root's write flock on that very file counts: not a read lock,
    /// not another user's, not the same inode number on another file
    /// system with major 0 (a user's tmpfs or btrfs subvolume).
    #[test]
    fn whose_flock_counts() {
        let t = "1: FLOCK  ADVISORY  WRITE 99 00:2c:7 0 EOF\n\
                 2: FLOCK  ADVISORY  READ  98 00:2d:7 0 EOF\n\
                 3: FLOCK  ADVISORY  WRITE 97 00:2e:7 0 EOF\n";
        let l = proc_locks(t);
        let root = |p: i64| p == 99 || p == 98;
        assert!(flock_held(&l, 7, &[(0, 0x2c)], &root));
        assert!(!flock_held(&l, 8, &[(0, 0x2c)], &root), "another inode");
        assert!(
            !flock_held(&l, 7, &[(0, 0x2f)], &root),
            "another device, major 0"
        );
        assert!(!flock_held(&l, 7, &[(0, 0x2d)], &root), "a read lock");
        assert!(!flock_held(&l, 7, &[(0, 0x2e)], &root), "not root's");
        // btrfs: stat's device is the subvolume's, /proc/locks the mount's.
        assert!(flock_held(&l, 7, &[(0, 0x40), (0, 0x2c)], &root));
        // Whose, and whoever it is.
        assert_eq!(flock_pid(&l, 7, &[(0, 0x40), (0, 0x2c)]), Some(99));
        assert_eq!(flock_pid(&l, 7, &[(0, 0x2e)]), Some(97));
        assert_eq!(flock_pid(&l, 7, &[(0, 0x2d)]), None, "a read lock");
    }

    #[test]
    fn mounts_and_owners() {
        let mi = "22 1 8:2 / / rw shared:1 - ext4 /dev/sda2 rw\n\
                  40 22 0:45 /@home /home rw shared:2 - btrfs /dev/sda3 rw\n";
        assert_eq!(mount_devno(mi, 40), Some((0, 45)));
        assert_eq!(mount_devno(mi, 22), Some((8, 2)));
        assert_eq!(mount_devno(mi, 41), None);
        assert!(status_root("Name:\tx\nUid:\t1000\t0\t0\t0\n"));
        assert!(!status_root("Name:\tx\nUid:\t0\t1000\t1000\t1000\n"));
        assert!(!status_root(""));
    }

    /// A process whose name the kernel cut inside a letter.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_owner_whatever_the_name() {
        let t = bko_holt::testutil::TempDir::new("bkob-busy-comm");
        std::fs::create_dir(t.path().join("42")).unwrap();
        for (euid, root) in [(0, true), (1000, false)] {
            let ids = format!("Umask:\t0022\nUid:\t1000\t{euid}\t0\t0\n");
            let status = [&b"Name:\tmise-a-jour-d\xc3\n"[..], ids.as_bytes()].concat();
            std::fs::write(t.path().join("42/status"), status).unwrap();
            assert_eq!(linux::root_under(t.path(), 42), root, "{euid}");
        }
        assert!(!linux::root_under(t.path(), 43));
    }

    #[test]
    fn zypper_and_updaters() {
        assert_eq!(zypp_busy("4242\n", &|p| p == 4242), Some(4242));
        assert_eq!(zypp_busy("4242\n", &|_| false), None);
        assert_eq!(zypp_busy("x", &|_| true), None);
        let out = "inactive\nactive\ninactive\nactivating\ninactive\ninactive\ninactive\ninactive\nfailed\n";
        assert_eq!(
            active_updaters(out),
            ["rpm-ostreed-automatic", "vanilla-updates"]
        );
        assert!(active_updaters("").is_empty());
    }

    /// A write lock held by another process is seen, fcntl's and flock's,
    /// when its holder counts (here: any pid, as root's would), never a
    /// read lock or one whose holder isn't root's; nothing is taken by
    /// looking (python3 holds them; without it, said).
    #[cfg(target_os = "linux")]
    #[test]
    fn held_locks_seen() {
        use std::io::BufRead;
        let t = bko_holt::testutil::TempDir::new("bkob-busy");
        let f = t.path().join("lock");
        std::fs::write(&f, b"").unwrap();
        let fs = f.to_str().unwrap();
        let anyone = |_: i64| true;
        let no_one = |_: i64| false;
        assert!(locks_held_by(&[("dpkg", fs)], &anyone).is_empty());
        for (how, write) in [
            ("fcntl.lockf(f, fcntl.LOCK_EX)", true),
            ("fcntl.flock(f, fcntl.LOCK_EX)", true),
            ("fcntl.lockf(f, fcntl.LOCK_SH)", false),
            ("fcntl.flock(f, fcntl.LOCK_SH)", false),
        ] {
            let script = format!(
                "import fcntl, sys, time\nf = open(sys.argv[1], 'r+')\n{how}\nprint('held', flush=True)\ntime.sleep(30)\n"
            );
            let Ok(mut child) = std::process::Command::new("python3")
                .args(["-c", &script, fs])
                .stdout(std::process::Stdio::piped())
                .spawn()
            else {
                eprintln!("no python3: lock holders not tested");
                return;
            };
            let mut line = String::new();
            std::io::BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            assert_eq!(line.trim(), "held");
            let said = locks_held_by(&[("dpkg", fs)], &anyone);
            let not_root = locks_held_by(&[("dpkg", fs)], &no_one);
            let real = locks_held(&[("dpkg", fs)]);
            let _ = child.kill();
            let _ = child.wait();
            if write {
                assert_eq!(said.len(), 1, "{how}: {said:?}");
                assert!(said[0].starts_with("dpkg holds its lock"), "{}", said[0]);
                // As this test's user: counted only when that is root.
                assert_eq!(
                    real.len(),
                    usize::from(bko_holt::sys::euid() == 0),
                    "{how}: {real:?}"
                );
            } else {
                assert!(said.is_empty(), "{how}: a read lock counted: {said:?}");
            }
            assert!(not_root.is_empty(), "{how}: {not_root:?}");
        }
        assert!(locks_held_by(&[("dpkg", fs)], &anyone).is_empty());
        assert!(locks_held(&[("x", "/nonexistent/lock")]).is_empty());
    }
}
