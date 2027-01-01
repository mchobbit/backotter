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
        BUSY_COMMS, LOCKS, PACMAN_LOCK, PORTAGE, ProcLock, UPDATERS, ZYPP_PID, active_updaters,
        flock_held, flock_pid, mount_devno, proc_locks, status_root, zypp_busy,
    };
    use std::fs::{File, Metadata};
    use std::io::{self, BufRead, BufReader};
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

    /// How often `any_seen` reads the list at most: enough where most of a
    /// long list comes and goes all the time (10 weren't).  All of them take
    /// some 30 ms for 200 such locks, 2 s for 5000.
    const READINGS: usize = 30;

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

    /// The locks in /proc/locks, as `any_seen` gathers them.
    fn all_locks() -> io::Result<Vec<ProcLock>> {
        any_seen(|| {
            // One read gives a page of the list at most, a small one less.
            let list = BufReader::with_capacity(1 << 16, File::open("/proc/locks")?);
            let lines: Vec<String> = list.lines().collect::<io::Result<_>>()?;
            Ok(proc_locks(&lines.join("\n")))
        })
    }

    /// Every lock that any of a few readings of the list (READ) has, the
    /// newest reading's first.  The kernel gives a long list in pieces, each
    /// found by its place in the list: when locks before it are freed between
    /// two pieces, one held all along is in neither.  So it is read until two
    /// readings are alike, `READINGS` times at most.
    ///
    /// # Errors
    ///
    /// The first reading's.  A later one's only ends the reading.
    pub(super) fn any_seen(
        mut read: impl FnMut() -> io::Result<Vec<ProcLock>>,
    ) -> io::Result<Vec<ProcLock>> {
        let mut last = read()?;
        let mut seen = last.clone();
        for _ in 1..READINGS {
            let Ok(now) = read() else { break };
            if now == last {
                break;
            }
            seen.splice(..0, now.iter().cloned());
            last = now;
        }
        Ok(seen)
    }

    /// The locks of LIST (manager, file) root holds for writing, each
    /// said: an fcntl lock asked about with `F_GETLK`, an flock found in
    /// /proc/locks by the file's device and inode.  ROOT says whether a
    /// pid is root's (`pid_root`).
    pub fn locks_held_by(list: &[(&str, &str)], root: &dyn Fn(i64) -> bool) -> Vec<String> {
        // autorewritten
        let locks = all_locks().unwrap_or_default();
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
        flock_pid(&all_locks().ok()?, meta.ino(), &devs)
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

    /// The names and paths other programs chose: a slip in one would only
    /// show as a busy system that isn't seen.
    #[test]
    fn what_is_looked_at() {
        // autorewritten
        assert_eq!(
            LOCKS,
            [
                ("dpkg", "/var/lib/dpkg/lock-frontend"),
                ("dpkg", "/var/lib/dpkg/lock"),
                ("rpm", "/var/lib/rpm/.rpm.lock"),
                ("rpm", "/usr/lib/sysimage/rpm/.rpm.lock"),
                ("xbps", "/var/db/xbps/lock"),
                ("apk", "/lib/apk/db/lock"),
            ]
        );
        assert_eq!(PACMAN_LOCK, "/var/lib/pacman/db.lck");
        assert_eq!(ZYPP_PID, "/run/zypp.pid");
        assert_eq!(BUSY_COMMS, ["emerge"]);
        assert_eq!(PORTAGE, "/usr/lib/portage");
        assert_eq!(
            UPDATERS.join(" "),
            "uupd rpm-ostreed-automatic bootc-fetch-apply-updates vanilla-updates atomupd rauc \
             systemd-sysupdate-update systemd-sysupdate-reboot kde-linux-sysupdated"
        );
    }

    fn lock(kind: &str, write: bool, pid: i64, (major, minor): (u32, u32), ino: u64) -> ProcLock {
        ProcLock {
            kind: kind.into(),
            write,
            pid,
            major,
            minor,
            ino,
        }
    }

    #[test]
    fn locks_read() {
        // autorewritten
        let t = "1: POSIX  ADVISORY  WRITE 1234 08:02:131 0 EOF\n\
                 1: -> POSIX  ADVISORY  WRITE 1240 08:02:131 0 EOF\n\
                 2: FLOCK  ADVISORY  WRITE 99 00:2c:7 0 EOF\n\
                 3: OFDLCK ADVISORY  READ  -1 fd:01:5 0 EOF\n\
                 junk\n\
                 \n\
                 4: FLOCK  MANDATORY READ  0 103:1A:10 128 191\n";
        assert_eq!(
            proc_locks(t),
            [
                lock("POSIX", true, 1234, (8, 2), 131),
                lock("FLOCK", true, 99, (0, 0x2c), 7),
                lock("OFDLCK", false, -1, (0xfd, 1), 5),
                lock("FLOCK", false, 0, (0x103, 0x1a), 10),
            ]
        );
        assert!(proc_locks("").is_empty());
    }

    /// Each field at its limits; a line with one that can't be read is no
    /// lock.
    #[test]
    fn odd_lock_lines() {
        // autorewritten
        let one = |line: &str| {
            let mut l = proc_locks(line);
            assert!(l.len() < 2, "{line}: {l:?}");
            l.pop()
        };
        let whole = lock("FLOCK", true, 5, (8, 2), 7);
        for line in [
            "1: FLOCK ADVISORY WRITE 5 08:02:7",
            "\t 1:\tFLOCK x WRITE  5\t8:2:007 0 EOF more ",
            "1: FLOCK ADVISORY WRITE +5 +8:+2:+7 0 EOF",
        ] {
            assert_eq!(one(line).as_ref(), Some(&whole), "{line}");
        }
        for mode in ["READ", "write", "WRITER", "RW", "NONE"] {
            let l = one(&format!("1: FLOCK ADVISORY {mode} 5 08:02:7 0 EOF"));
            assert_eq!(l, Some(lock("FLOCK", false, 5, (8, 2), 7)), "{mode}");
        }
        let max = (u32::MAX, u32::MAX);
        assert_eq!(
            one("1: LEASE ACTIVE WRITE 9223372036854775807 ffffffff:FFFFFFFF:18446744073709551615"),
            Some(lock("LEASE", true, i64::MAX, max, u64::MAX))
        );
        for line in [
            "1: FLOCK ADVISORY WRITE 5",
            // A waiter's, with all the fields of a lock where a lock has them.
            "1: -> FLOCK WRITE 5 08:02:7 0 EOF",
            "1: FLOCK ADVISORY WRITE x 08:02:7 0 EOF",
            "1: FLOCK ADVISORY WRITE 9223372036854775808 08:02:7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:02 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:02:7:1 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 0g:02:7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08::7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 100000000:02:7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:100000000:7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:02:7f 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:02:-7 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 08:02:18446744073709551616 0 EOF",
            "1: FLOCK ADVISORY WRITE 5 <none>:0 0 EOF",
        ] {
            assert_eq!(one(line), None, "{line}");
        }
    }

    /// Only root's write flock on that very file counts: not a read lock,
    /// not another user's, not the same inode number on another file
    /// system with major 0 (a user's tmpfs or btrfs subvolume).
    #[test]
    fn whose_flock_counts() {
        // autorewritten
        let l = [
            lock("FLOCK", true, 99, (0, 0x2c), 7),
            lock("FLOCK", false, 98, (0, 0x2d), 7),
            lock("FLOCK", true, 97, (0, 0x2e), 7),
            lock("POSIX", true, 99, (0, 0x2f), 7),
            lock("OFDLCK", true, 99, (0, 0x2f), 7),
        ];
        let root = |p: i64| p == 99 || p == 98;
        let held = |devs: &[(u32, u32)]| flock_held(&l, 7, devs, &root);
        assert!(held(&[(0, 0x2c)]));
        assert!(!flock_held(&l, 8, &[(0, 0x2c)], &root), "another inode");
        assert!(!held(&[(0, 0x30)]), "another device, major 0");
        assert!(!held(&[(1, 0x2c)]), "another major");
        assert!(!held(&[(0x2c, 0)]), "the wrong way round");
        assert!(!held(&[]), "no device");
        assert!(!held(&[(0, 0x2d)]), "a read lock");
        assert!(!held(&[(0, 0x2e)]), "not root's");
        assert!(!held(&[(0, 0x2f)]), "no flock");
        // btrfs: stat's device is the subvolume's, /proc/locks the mount's.
        assert!(held(&[(0, 0x40), (0, 0x2c)]));
        // Another user's is no reason to stop looking for root's.
        let both = [(0, 0x2e), (0, 0x2c)];
        assert!(held(&both));
        let users_first = [l[2].clone(), l[0].clone()];
        assert!(flock_held(&users_first, 7, &both, &root));
        // Whose, and whoever it is: the first one's.
        let whose = |devs: &[(u32, u32)]| flock_pid(&l, 7, devs);
        assert_eq!(whose(&[(0, 0x40), (0, 0x2c)]), Some(99));
        assert_eq!(whose(&[(0, 0x2e)]), Some(97));
        assert_eq!(whose(&both), Some(99));
        assert_eq!(flock_pid(&users_first, 7, &both), Some(97));
        assert_eq!(flock_pid(&l, 8, &[(0, 0x2c)]), None, "another inode");
        assert_eq!(whose(&[(0, 0x2d)]), None, "a read lock");
        assert_eq!(whose(&[(0, 0x2f)]), None, "no flock");
    }

    /// Only the holders of locks on the file are asked about, and each is,
    /// whatever its pid.
    #[test]
    fn who_is_asked_about() {
        // autorewritten
        let l = [
            lock("FLOCK", true, 1, (8, 1), 7),
            lock("FLOCK", true, 2, (8, 2), 6),
            lock("FLOCK", false, 3, (8, 2), 7),
            lock("FLOCK", true, 0, (8, 2), 7),
            lock("FLOCK", true, 5, (8, 2), 7),
        ];
        let asked = std::cell::RefCell::new(Vec::new());
        let nobody = |p: i64| {
            asked.borrow_mut().push(p);
            false
        };
        assert!(!flock_held(&l, 7, &[(8, 2)], &nobody));
        assert_eq!(*asked.borrow(), [0, 5]);
        assert_eq!(flock_pid(&l, 7, &[(8, 2)]), Some(0));
    }

    #[test]
    fn mounts_read() {
        // autorewritten
        let mi = "22 1 8:2 / / rw shared:1 - ext4 /dev/sda2 rw\n\
                  40 22 0:45 /@home /home rw shared:2 - btrfs /dev/sda3 rw\n\
                  50 22 8 / /a rw - ext4 /dev/sda4 rw\n\
                  50 22 8:4 / /a rw - ext4 /dev/sda4 rw\n\
                  51 22 x:4 / /b rw - ext4 /dev/sda4 rw\n\
                  52 22 8:fd / /c rw - ext4 /dev/sda4 rw\n\
                  53 22 8:4:1 / /d rw - ext4 /dev/sda4 rw\n\
                  54 22 4294967295:4294967295 / /e rw - ext4 /dev/sda4 rw\n\
                  55 22 4294967296:1 / /f rw - ext4 /dev/sda4 rw\n\
                  56 22 1:4294967296 / /g rw - ext4 /dev/sda4 rw\n\
                  57 22 8:5 / /h rw - ext4 /dev/sda5 rw\n\
                  57 22 8:6 / /h rw - ext4 /dev/sda6 rw\n";
        assert_eq!(mount_devno(mi, 40), Some((0, 45)));
        assert_eq!(mount_devno(mi, 22), Some((8, 2)));
        assert_eq!(mount_devno(mi, 54), Some((u32::MAX, u32::MAX)));
        assert_eq!(mount_devno(mi, 57), Some((8, 5)), "the first");
        assert_eq!(mount_devno(mi, 41), None);
        assert_eq!(mount_devno(mi, 1), None, "only a parent");
        for id in [50, 51, 52, 53, 55, 56] {
            assert_eq!(mount_devno(mi, id), None, "{id}");
        }
        assert_eq!(mount_devno("", 0), None);
    }

    /// The effective user ID, the second of the four, decides.
    #[test]
    fn owners_read() {
        // autorewritten
        for t in [
            "Name:\tx\nUid:\t1000\t0\t0\t0\n",
            "Uid:\t1000\t0\t1000\t1000",
            "Uid: x 0",
            "Uid:\t1\t0\nUid:\t1\t1\n",
        ] {
            assert!(status_root(t), "{t:?}");
        }
        for t in [
            "Name:\tx\nUid:\t0\t1000\t1000\t1000\n",
            "Uid:\t0\t1000\t0\t0\nGid:\t0\t0\t0\t0\n",
            "Uid:\t0\t1\t0\t0\nUid:\t0\t0\t0\t0\n",
            "Uid:\t0\n",
            "Uid:\nGid:\t0\t0\t0\t0\n",
            "Uid:\t0\t00\t0\t0\n",
            " Uid:\t0\t0\t0\t0\n",
            "NSUid:\t0\t0\t0\t0\n",
            "uid:\t0\t0\t0\t0\n",
            "",
        ] {
            assert!(!status_root(t), "{t:?}");
        }
    }

    #[test]
    fn zypper_and_updaters() {
        // autorewritten
        assert_eq!(zypp_busy("4242\n", &|p| p == 4242), Some(4242));
        assert_eq!(zypp_busy(" \t+1 \n\n", &|p| p == 1), Some(1));
        assert_eq!(zypp_busy("4294967295", &|_| true), Some(u32::MAX));
        assert_eq!(zypp_busy("4242\n", &|_| false), None);
        for t in ["x", "", "\n", "0", "-5", "4294967296", "12 13", "12\n13\n"] {
            assert_eq!(zypp_busy(t, &|_| true), None, "{t:?}");
        }
        let out = "inactive\nactive\ninactive\nactivating\ninactive\ninactive\ninactive\ninactive\nfailed\n";
        assert_eq!(
            active_updaters(out),
            ["rpm-ostreed-automatic", "vanilla-updates"]
        );
        assert!(active_updaters("").is_empty());
    }

    #[test]
    fn states_of_updaters() {
        // autorewritten
        for s in ["active", "activating", "reloading", " active\t", "active\r"] {
            assert_eq!(active_updaters(s), ["uupd"], "{s:?}");
        }
        for s in [
            "inactive",
            "deactivating",
            "failed",
            "maintenance",
            "unknown",
            "Active",
            "active (running)",
        ] {
            assert!(active_updaters(s).is_empty(), "{s:?}");
        }
        // A blank line is a unit's too; one past the last unit is no one's.
        assert_eq!(active_updaters("\nactive"), ["rpm-ostreed-automatic"]);
        assert_eq!(active_updaters(&"active\n".repeat(12)), UPDATERS);
    }

    /// The checks that ask the kernel.
    #[cfg(target_os = "linux")]
    mod live {
        use super::*;
        use bko_holt::sys::euid;
        use bko_holt::testutil::{TempDir, executable};
        use std::fs::{File, Permissions};
        use std::io::{BufRead, BufReader, ErrorKind, Read};
        use std::iter::zip;
        use std::os::fd::AsRawFd;
        use std::os::raw::{c_int, c_short};
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::{Child, ChildStdout, Command, Stdio};
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::time::{Duration, Instant};

        // ---- Locks, and processes that hold them ----

        /// A lock on all of a file, or on one byte: its first, or one far
        /// past its end.
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum How {
            Posix,
            PosixFirst,
            PosixFar,
            PosixRead,
            Ofd,
            OfdRead,
            Flock,
            FlockRead,
        }
        use How::{Flock, FlockRead, Ofd, OfdRead, Posix, PosixFar, PosixFirst, PosixRead};
        const HOWS: [How; 8] = [
            Posix, PosixFirst, PosixFar, PosixRead, Ofd, OfdRead, Flock, FlockRead,
        ];

        #[repr(C)]
        struct LockArg {
            kind: c_short,
            whence: c_short,
            start: i64,
            len: i64,
            pid: c_int,
        }

        // SAFETY: fcntl(2)'s signature; F_SETLK and F_OFD_SETLK read one
        // struct flock through its third argument, which `LockArg` is laid
        // out as on Linux's 64-bit targets.
        unsafe extern "C" {
            fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        }

        /// Takes a lock on FILE; it is held as long as the file returned is
        /// open.
        fn take(how: How, file: &Path) -> File {
            // autorewritten
            const F_SETLK: c_int = 6;
            const F_OFD_SETLK: c_int = 37;
            const F_RDLCK: c_short = 0;
            const F_WRLCK: c_short = 1;
            let (cmd, kind, start, len) = match how {
                Posix => (F_SETLK, F_WRLCK, 0, 0),
                PosixFirst => (F_SETLK, F_WRLCK, 0, 1),
                PosixFar => (F_SETLK, F_WRLCK, 1 << 40, 1),
                PosixRead => (F_SETLK, F_RDLCK, 0, 0),
                Ofd => (F_OFD_SETLK, F_WRLCK, 0, 0),
                OfdRead => (F_OFD_SETLK, F_RDLCK, 0, 0),
                Flock | FlockRead => {
                    // Not for writing: FILE may be a directory.
                    let f = File::open(file).unwrap();
                    let taken = if how == Flock {
                        f.try_lock()
                    } else {
                        f.try_lock_shared()
                    };
                    taken.unwrap();
                    return f;
                }
            };
            let f = File::options().read(true).write(true).open(file).unwrap();
            let arg = LockArg {
                kind,
                whence: 0,
                start,
                len,
                pid: 0,
            };
            // SAFETY: ARG is a valid struct flock that lives across the
            // call; the descriptor is open.
            let rc = unsafe { fcntl(f.as_raw_fd(), cmd, &raw const arg) };
            assert_eq!(rc, 0, "{how:?}: {}", std::io::Error::last_os_error());
            f
        }

        /// The arguments that have the test program run only its helper
        /// NAME of this module.
        fn helper(name: &str) -> [String; 4] {
            let (_crate, module) = module_path!().split_once("::").unwrap();
            [
                format!("{module}::{name}"),
                "--exact".into(),
                "--ignored".into(),
                "--nocapture".into(),
            ]
        }

        /// Another process that holds a lock until this is dropped: the test
        /// program itself, running only `keep`.
        struct Keeper {
            child: Child,
            /// Open as long as it runs, which writes to it at its end.
            _out: BufReader<ChildStdout>,
        }

        impl Keeper {
            fn new(how: How, file: &Path) -> Self {
                Self::run(&std::env::current_exe().unwrap(), how, file)
            }

            /// PROGRAM is the test program, by any name.
            fn run(program: &Path, how: How, file: &Path) -> Self {
                // autorewritten
                let mut child = Command::new(program)
                    .args(helper("keep"))
                    .env("BKO_TEST_KEEP", format!("{how:?}"))
                    .env("BKO_TEST_FILE", file)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut out = BufReader::new(child.stdout.take().unwrap());
                let mut line = String::new();
                while !line.contains("lock taken") {
                    line.clear();
                    let n = out.read_line(&mut line).unwrap();
                    assert!(n > 0, "{how:?}: no lock on {}", file.display());
                }
                Self { child, _out: out }
            }

            fn pid(&self) -> i64 {
                self.child.id().into()
            }
        }

        impl Drop for Keeper {
            fn drop(&mut self) {
                // The end of its input ends it.
                drop(self.child.stdin.take());
                let _ = self.child.wait();
            }
        }

        #[test]
        #[ignore = "a helper: the process of a Keeper"]
        fn keep() {
            let Ok(kind) = std::env::var("BKO_TEST_KEEP") else {
                return;
            };
            let how = HOWS.into_iter().find(|h| format!("{h:?}") == kind);
            let file = std::env::var_os("BKO_TEST_FILE").unwrap();
            let _held = take(how.unwrap(), Path::new(&file));
            println!("lock taken");
            let _ = std::io::stdin().read(&mut [0]);
        }

        fn anyone(_: i64) -> bool {
            true
        }

        fn no_one(_: i64) -> bool {
            false
        }

        /// A new file NAME in T.  It isn't empty: its start isn't its end.
        fn file(t: &TempDir, name: &str) -> PathBuf {
            let p = t.path().join(name);
            std::fs::write(&p, "text").unwrap();
            p
        }

        fn text(p: &Path) -> &str {
            p.to_str().unwrap()
        }

        /// What is said of the locks on P, x's, that anyone holds.
        fn said(p: &Path) -> Vec<String> {
            locks_held_by(&[("x", text(p))], &anyone)
        }

        /// What F gives, within 30 seconds.
        fn soon<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(f()));
            rx.recv_timeout(Duration::from_secs(30))
                .expect("it blocks, or panicked")
        }

        // ---- The tests ----

        /// A process whose name the kernel cut inside a letter.
        #[test]
        fn an_owner_whatever_the_name() {
            // autorewritten
            let t = TempDir::new("bkob-busy-comm");
            let status = |pid: &str, euid: u32| {
                let ids = format!("Umask:\t0022\nUid:\t1000\t{euid}\t0\t0\n");
                let status = [&b"Name:\tmise-a-jour-d\xc3\n"[..], ids.as_bytes()].concat();
                std::fs::create_dir_all(t.path().join(pid)).unwrap();
                std::fs::write(t.path().join(pid).join("status"), status).unwrap();
            };
            for (euid, root) in [(0, true), (1000, false)] {
                status("42", euid);
                assert_eq!(linux::root_under(t.path(), 42), root, "{euid}");
            }
            assert!(!linux::root_under(t.path(), 43));
            // No process has a pid below 1, whatever is there.
            for (pid, root) in [(1, true), (0, false), (-1, false)] {
                status(&pid.to_string(), 0);
                assert_eq!(linux::root_under(t.path(), pid), root, "{pid}");
            }
        }

        #[test]
        fn this_process_s_owner() {
            assert_eq!(pid_root(std::process::id().into()), euid() == 0);
            for pid in [0, -1, i64::MAX, i64::MIN] {
                assert!(!pid_root(pid), "{pid}");
            }
        }

        /// A write lock held by another process is seen, fcntl's on any part
        /// of the file and flock's, when its holder counts, never a read
        /// lock or one whose holder isn't root's (an OFD lock's can't be
        /// told: it counts).  Nothing is taken by looking.
        #[test]
        fn held_locks_seen() {
            // autorewritten
            let t = TempDir::new("bkob-busy");
            let files = HOWS.map(|how| file(&t, &format!("{how:?}")));
            let list = files.each_ref().map(|p| ("dpkg", text(p)));
            assert!(locks_held_by(&list, &anyone).is_empty());
            for p in &files {
                assert_eq!(flock_holder(p), None);
            }

            let keepers = HOWS.map(|how| Keeper::new(how, &t.path().join(format!("{how:?}"))));
            // Reading is all that asking needs.
            for p in &files {
                std::fs::set_permissions(p, Permissions::from_mode(0o444)).unwrap();
            }
            let lines = |root: &dyn Fn(i64) -> bool| -> Vec<String> {
                let line = |((how, p), keeper): ((How, &PathBuf), &Keeper)| {
                    let line = format!("dpkg holds its lock {}", p.display());
                    let pid = keeper.pid();
                    match how {
                        Posix | PosixFirst | PosixFar if root(pid) => {
                            Some(format!("{line} (pid {pid})"))
                        }
                        Ofd => Some(format!("{line} (pid -1)")),
                        Flock if root(pid) => Some(line),
                        _ => None,
                    }
                };
                zip(zip(HOWS, &files), &keepers).filter_map(line).collect()
            };
            assert_eq!(lines(&anyone).len(), 5);
            assert_eq!(locks_held_by(&list, &anyone), lines(&anyone));
            assert_eq!(locks_held_by(&list, &no_one), lines(&no_one));
            for keeper in &keepers {
                let root = |p| p == keeper.pid();
                assert_eq!(locks_held_by(&list, &root), lines(&root));
            }
            // As this test's user: counted only when that is root.
            assert_eq!(locks_held(&list), lines(&|_| euid() == 0));
            for ((how, p), keeper) in zip(zip(HOWS, &files), &keepers) {
                assert_eq!(flock_holder(p), (how == Flock).then_some(keeper.pid()));
            }

            drop(keepers);
            assert!(locks_held_by(&list, &anyone).is_empty());
            for p in &files {
                File::open(p).unwrap().try_lock().unwrap();
            }
        }

        /// A file locked both ways is said once, with the pid of the fcntl
        /// lock's holder if that one counts.
        #[test]
        fn locked_both_ways() {
            // autorewritten
            let t = TempDir::new("bkob-busy-both");
            let p = file(&t, "lock");
            let list = [("apk", text(&p))];
            let fcntl = Keeper::new(Posix, &p);
            let flock = Keeper::new(Flock, &p);
            let (a, b) = (fcntl.pid(), flock.pid());
            let bare = format!("apk holds its lock {}", p.display());
            let with_pid = [format!("{bare} (pid {a})")];
            assert_eq!(locks_held_by(&list, &anyone), with_pid);
            assert_eq!(locks_held_by(&list, &|p| p == a), with_pid);
            assert_eq!(locks_held_by(&list, &|p| p == b), [bare]);
            assert_eq!(flock_holder(&p), Some(b));
        }

        /// One line per held lock, in the list's order, past those that
        /// aren't there, aren't files or aren't held.
        #[test]
        fn a_list_of_locks() {
            // autorewritten
            let t = TempDir::new("bkob-busy-list");
            let [z, free, a] = ["z", "free", "a"].map(|n| file(&t, n));
            let _z = Keeper::new(Flock, &z);
            let _a = Keeper::new(Ofd, &a);
            let gone = t.path().join("gone");
            let list = [
                ("none", text(&gone)),
                ("folder", text(t.path())),
                ("one", text(&z)),
                ("two", text(&free)),
                ("three", text(&a)),
            ];
            assert_eq!(
                locks_held_by(&list, &anyone),
                [
                    format!("one holds its lock {}", z.display()),
                    format!("three holds its lock {} (pid -1)", a.display()),
                ],
            );
            assert!(locks_held_by(&[], &anyone).is_empty());
            assert!(locks_held(&[("x", "/nonexistent/lock")]).is_empty());
            assert_eq!(flock_holder(&gone), None);
        }

        /// A symlink to a locked file isn't followed, one above it is.
        #[test]
        fn links_not_followed() {
            // autorewritten
            let t = TempDir::new("bkob-busy-link");
            let p = file(&t, "lock");
            let link = t.path().join("link");
            symlink(&p, &link).unwrap();
            symlink(t.path(), t.path().join("dir")).unwrap();
            let _both = [Keeper::new(Flock, &p), Keeper::new(Posix, &p)];
            assert!(said(&link).is_empty());
            assert_eq!(flock_holder(&link), None);
            let through = t.path().join("dir/lock");
            assert_eq!(said(&through).len(), 1);
            assert!(flock_holder(&through).is_some());
        }

        /// Only a regular file is a manager's lock; `flock_holder` takes
        /// a directory too.  A FIFO that nothing writes to blocks neither.
        #[test]
        fn other_kinds_of_file() {
            // autorewritten
            let t = TempDir::new("bkob-busy-kinds");
            let dir = t.path().join("dir");
            std::fs::create_dir(&dir).unwrap();
            let keeper = Keeper::new(Flock, &dir);
            assert!(said(&dir).is_empty());
            assert_eq!(flock_holder(&dir), Some(keeper.pid()));

            let fifo = t.path().join("fifo");
            let made = Command::new("mkfifo").arg(&fifo).status();
            if !made.is_ok_and(|s| s.success()) {
                eprintln!("no mkfifo: FIFOs not tested");
                return;
            }
            let p = fifo.clone();
            assert!(soon(move || said(&p)).is_empty());
            assert_eq!(soon(move || flock_holder(&fifo)), None);
        }

        /// A lock that only one reading has counts, the newest reading's
        /// first, and two readings alike end it, or an error, or the limit.
        #[test]
        fn read_until_two_are_alike() {
            let list = |pids: &[i64]| -> Vec<ProcLock> {
                let line = |pid| format!("1: FLOCK  ADVISORY  WRITE {pid} 08:02:131 0 EOF\n");
                proc_locks(&pids.iter().map(line).collect::<String>())
            };
            // Each reading's pids, then an error.
            let is = |readings: &[&[i64]], seen: Option<&[i64]>, read: usize| {
                let mut n = 0;
                let got = linux::any_seen(|| {
                    n += 1;
                    let pids = readings.get(n - 1).ok_or(ErrorKind::Other)?;
                    Ok(list(pids))
                });
                assert_eq!(got.ok(), seen.map(list), "{readings:?}");
                assert_eq!(n, read, "{readings:?}");
            };
            is(&[&[], &[], &[1]], Some(&[]), 2);
            is(&[&[1, 2], &[1, 2], &[1]], Some(&[1, 2]), 2);
            is(&[&[1], &[2, 1], &[2, 1]], Some(&[2, 1, 1]), 3);
            is(&[&[1, 2], &[1], &[1]], Some(&[1, 1, 2]), 3);
            is(&[&[1], &[2], &[1], &[1]], Some(&[1, 2, 1]), 4);
            is(&[&[1], &[2]], Some(&[2, 1]), 3);
            is(&[], None, 1);

            let pids: Vec<i64> = (0..99).collect();
            let never_alike: Vec<&[i64]> = pids.chunks(1).collect();
            let seen: Vec<i64> = (0..30).rev().collect();
            is(&never_alike, Some(&seen), 30);
        }

        /// Locks held all along are seen at every look, however many others
        /// come and go around them in a list of more than a page.
        #[test]
        fn seen_while_others_come_and_go() {
            let t = TempDir::new("bkob-busy-many");
            let named = |who: &str, n: usize| -> Vec<PathBuf> {
                (0..n).map(|i| file(&t, &format!("{who}{i}"))).collect()
            };
            let ours = named("ours", 12);
            let _held = ours.iter().map(|p| take(Flock, p)).collect::<Vec<_>>();
            let list: Vec<_> = ours.iter().map(|p| ("apk", text(p))).collect();
            let me = i64::from(std::process::id());

            let (mut looks, mut missed) = (0, 0);
            let looking = AtomicBool::new(true);
            std::thread::scope(|threads| {
                for who in ["a", "b", "c"] {
                    let files = named(who, 110);
                    let files: Vec<File> = files.iter().map(|p| File::open(p).unwrap()).collect();
                    let looking = &looking;
                    threads.spawn(move || {
                        let pause = || std::thread::sleep(Duration::from_micros(300));
                        // Sixty at a time, not the same ones each time.
                        for some in (0..50).cycle().step_by(7).map(|n| &files[n..n + 60]) {
                            for f in some {
                                f.try_lock().unwrap();
                            }
                            pause();
                            for f in some {
                                f.unlock().unwrap();
                            }
                            pause();
                            if !looking.load(Relaxed) {
                                break;
                            }
                        }
                    });
                }
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(1) {
                    let all = locks_held_by(&list, &anyone).len() == list.len();
                    let one = flock_holder(&ours[0]) == Some(me);
                    looks += 1;
                    missed += usize::from(!(all && one));
                }
                looking.store(false, Relaxed);
            });
            assert_eq!(missed, 0, "of {looks} looks");
        }

        // ---- busy(), in namespaces of its own ----

        /// The set-up of `in_namespaces`: a /run and /var/lib of its own;
        /// over /usr, what T/usr has; /run/over, an overlay whose files stat
        /// with a device that isn't their mount's, as a btrfs subvolume's; a
        /// mount point whose name isn't UTF-8; and so many mounts in
        /// /run/many that one has a minor number above 255, with T's file
        /// system too where that is a disk's (its major number isn't 0).
        /// Then the helper as root, and as user 1000.
        const SET_UP: &str = r#"
            set -e
            t=$1
            shift
            mount -t tmpfs t /run
            mount -t tmpfs t /var/lib
            mkdir /var/lib/dpkg /var/lib/rpm /var/lib/pacman
            mount -t overlay -o "lowerdir=$t/usr:/usr" o /usr
            mkdir /run/top /run/over
            mount -t overlay -o "xino=off,lowerdir=/run/top:$t/below" o /run/over
            odd=$(printf '/run/\377')
            mkdir "$odd"
            mount -t tmpfs t "$odd"
            (mkdir /run/many && cd /run/many && mkdir $(seq 256))
            for i in $(seq 256); do
                echo "t /run/many/$i tmpfs rw 0 0"
            done >/run/fstab
            mount -a -T /run/fstab
            if [ $(($(stat -c %d "$t") >> 8 & 0xfff)) -ne 0 ]; then
                mkdir "$t/disk" /run/many/disk
                mount --bind "$t/disk" /run/many/disk
            fi
            ln -s "$1" /run/emerge
            unshare -U --map-user=1000 test -x "$1"
            echo ready
            "$@"
            rm -r /run/asked /run/portage /var/lib/pacman/db.lck
            exec unshare -U --map-user=1000 "$@"
        "#;

        /// `busy` reads fixed paths: it runs where those are the test's own,
        /// with a systemctl that says what the test has it say.
        #[test]
        fn busy_in_namespaces() {
            // autorewritten
            let t = TempDir::new("bkob-busy-ns");
            for d in [
                "below",
                "usr/sbin",
                "usr/lib/apk/db",
                "usr/lib/sysimage/rpm",
            ] {
                std::fs::create_dir_all(t.path().join(d)).unwrap();
            }
            // Not the system's, which could be held just now.
            file(&t, "usr/lib/apk/db/lock");
            file(&t, "usr/lib/sysimage/rpm/.rpm.lock");
            file(&t, "below/lock");
            // Portage is there once the helper makes it.
            symlink("/run/portage", t.path().join("usr/lib/portage")).unwrap();
            let systemctl = t.path().join("usr/sbin/systemctl");
            let script = "#!/bin/sh\necho \"$*\" >>/run/asked\ncat /run/states\nexit 3\n";
            std::fs::write(&systemctl, script).unwrap();
            executable(&systemctl);
            // Its holder is in no namespace of the helper's.
            let _outside = Keeper::new(Posix, &file(&t, "outside"));

            let ran = Command::new("unshare")
                .args(["-Urmpf", "--mount-proc", "sh", "-c", SET_UP, "sh"])
                .arg(t.path())
                .arg(std::env::current_exe().unwrap())
                .args(helper("in_namespaces"))
                .env("BKO_TEST_BUSY", t.path())
                .output();
            let Ok(ran) = ran else {
                eprintln!("no unshare: busy() not tested");
                return;
            };
            let [out, err] = [&ran.stdout, &ran.stderr].map(|b| String::from_utf8_lossy(b));
            if !out.lines().any(|l| l == "ready") {
                eprintln!("no namespaces: busy() not tested: {err}");
                return;
            }
            assert!(ran.status.success(), "{out}\n{err}");
            assert_eq!(out.matches("busy seen").count(), 2, "{out}\n{err}");
        }

        #[test]
        #[ignore = "a helper: run by busy_in_namespaces"]
        fn in_namespaces() {
            // autorewritten
            let Some(t) = std::env::var_os("BKO_TEST_BUSY") else {
                return;
            };
            let root = euid() == 0;
            let me = std::process::id();

            // Nothing at work: files with no lock, a dead zypper's pid (above
            // the kernel's highest), an emerge (a process by that name) where
            // Portage isn't, and a systemctl asked once.
            let [frontend, dpkg, rpm] = [LOCKS[0].1, LOCKS[1].1, LOCKS[2].1].map(Path::new);
            let other = Path::new("/run/other");
            for f in [frontend, dpkg, rpm, other] {
                std::fs::write(f, "").unwrap();
            }
            std::fs::write(ZYPP_PID, "4194305\n").unwrap();
            let emerge = Keeper::run(Path::new("/run/emerge"), Flock, other);
            std::fs::write("/run/states", "inactive\n".repeat(9)).unwrap();
            assert_eq!(busy(), Vec::<String>::new());
            assert_eq!(
                std::fs::read_to_string("/run/asked").unwrap(),
                format!("is-active {}\n", UPDATERS.join(" "))
            );

            // Everything at once.
            let ours = [take(Ofd, frontend), take(Flock, rpm)];
            let theirs = Keeper::new(Posix, dpkg);
            std::fs::write(PACMAN_LOCK, "").unwrap();
            std::fs::write(ZYPP_PID, format!("{me}\n")).unwrap();
            std::fs::create_dir("/run/portage").unwrap();
            std::fs::write("/run/states", "active\ninactive\nfailed\nactivating\n").unwrap();
            let [a, b] = [&theirs, &emerge].map(Keeper::pid);
            let all = [
                (
                    true,
                    "dpkg holds its lock /var/lib/dpkg/lock-frontend (pid -1)".into(),
                ),
                (
                    root,
                    format!("dpkg holds its lock /var/lib/dpkg/lock (pid {a})"),
                ),
                (root, "rpm holds its lock /var/lib/rpm/.rpm.lock".into()),
                (
                    true,
                    "pacman holds its lock /var/lib/pacman/db.lck \
                     (or a killed pacman left it: remove it once no pacman runs)"
                        .into(),
                ),
                (true, format!("zypper runs (pid {me}, /run/zypp.pid)")),
                (root, format!("emerge runs (pid {b})")),
                (true, "the updater uupd is active".into()),
                (true, "the updater vanilla-updates is active".into()),
            ];
            let want: Vec<String> = all.into_iter().filter(|a| a.0).map(|a| a.1).collect();
            assert_eq!(busy(), want);
            drop((ours, theirs, emerge));

            // An fcntl lock from out of the namespace has no pid here.
            let outside = Path::new(&t).join("outside");
            assert_eq!(
                locks_held(&[("x", text(&outside))]),
                [format!("x holds its lock {} (pid 0)", outside.display())]
            );

            // An flock is found by the mount's device where stat's is another.
            let below = Path::new("/run/over/lock");
            let _below = take(Flock, below);
            assert_eq!(flock_holder(below), Some(me.into()));
            assert_eq!(said(below).len(), 1);
            if root {
                found_by_stat();
            }
            println!("busy seen");
        }

        /// An flock is found by stat's device where the mount is no longer in
        /// the mount table.  Each of many mounts is tried: stat gives a minor
        /// number above 255 in two pieces, and which bits it has varies.
        fn found_by_stat() {
            // autorewritten
            let many = || {
                let entries = std::fs::read_dir("/run/many").unwrap();
                entries.map(|e| e.unwrap().path())
            };
            let dirs: Vec<File> = many().map(|p| File::open(p).unwrap()).collect();
            let highest = dirs.iter().map(|d| d.metadata().unwrap().dev()).max();
            // The minor number's bits above the low 8 (makedev(3)).
            assert!(highest.unwrap() >> 20 > 0, "none above 255");
            let umount = Command::new("umount").arg("-l").args(many()).status();
            assert!(umount.unwrap().success());
            for dir in &dirs {
                let lock = PathBuf::from(format!("/proc/self/fd/{}/lock", dir.as_raw_fd()));
                std::fs::write(&lock, "").unwrap();
                let _lock = take(Flock, &lock);
                assert_eq!(flock_holder(&lock), Some(std::process::id().into()));
                assert_eq!(locks_held(&[("x", text(&lock))]).len(), 1);
            }
        }
    }
}
