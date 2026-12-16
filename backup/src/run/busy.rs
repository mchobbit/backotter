//! A busy system defers the run (docs/design/bko-backup.md, Run step 1 and
//! "Consistency model", decision 9): a package manager holding its lock,
//! or an updater from bs1-common's `UPDATERS` list active.  Each check only
//! looks: a lock is asked about (`F_GETLK`, /proc/locks), never taken, so
//! a package manager starting this instant is never refused by it.

/// The package managers' locks: (manager, file).  dpkg, rpm and xbps lock
/// with fcntl; apk with flock; pacman's is a file that is there while it
/// runs.  zypper and emerge are told otherwise (`zypp_pid`, `comm`).
pub const LOCKS: &[(&str, &str)] = &[
    ("dpkg", "/var/lib/dpkg/lock-frontend"),
    ("dpkg", "/var/lib/dpkg/lock"),
    ("rpm", "/var/lib/rpm/.rpm.lock"),
    ("rpm", "/usr/lib/sysimage/rpm/.rpm.lock"),
    ("xbps", "/var/db/xbps/lock"),
    ("apk", "/lib/apk/db/lock"),
];

/// pacman's lock file: there while pacman runs (or after it was killed:
/// pacman itself then refuses to run until it is removed).
pub const PACMAN_LOCK: &str = "/var/lib/pacman/db.lck";

/// zypper's (libzypp's) pid file.
pub const ZYPP_PID: &str = "/run/zypp.pid";

/// The process names that are a package manager at work: emerge (Gentoo's
/// portage has no one lock file for the whole run).
pub const BUSY_COMMS: &[&str] = &["emerge"];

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

/// The (major, minor, inode) of each FLOCK and POSIX lock in /proc/locks'
/// TEXT (`1: FLOCK  ADVISORY  WRITE 1234 08:02:131 0 EOF`; blocked waiters'
/// `->` lines are the same lock again).
pub fn proc_locks(text: &str) -> Vec<(u32, u32, u64)> {
    let mut out = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split_whitespace().filter(|w| *w != "->").collect();
        // id: kind advisory/mandatory mode pid maj:min:ino start end
        let Some(dev) = f.get(5) else { continue };
        let parts: Vec<&str> = dev.split(':').collect();
        if let [maj, min, ino] = parts.as_slice() {
            if let (Ok(a), Ok(b), Ok(c)) = (
                u32::from_str_radix(maj, 16),
                u32::from_str_radix(min, 16),
                ino.parse::<u64>(),
            ) {
                out.push((a, b, c));
            }
        }
    }
    out
}

/// Whether zypp's pid file TEXT names a live process (ALIVE).
pub fn zypp_busy(text: &str, alive: &dyn Fn(u32) -> bool) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|p| *p > 0 && alive(*p))
}

/// The updaters `systemctl is-active U...` (OUT, one state a line, in
/// UPDATERS' order) says are active or activating.
pub fn active_updaters(out: &str) -> Vec<&'static str> {
    UPDATERS
        .iter()
        .zip(out.lines())
        .filter(|(_, s)| matches!(s.trim(), "active" | "activating" | "reloading"))
        .map(|(u, _)| *u)
        .collect()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{
        BUSY_COMMS, LOCKS, PACMAN_LOCK, UPDATERS, ZYPP_PID, active_updaters, proc_locks, zypp_busy,
    };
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
    const F_WRLCK: c_short = 1;
    const F_UNLCK: c_short = 2;
    #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
    const O_NOFOLLOW: i32 = 0o100_000;
    #[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
    const O_NOFOLLOW: i32 = 0o400_000;
    const O_NONBLOCK: i32 = 0o4000;

    // SAFETY: fcntl(2) with F_GETLK reads and writes one struct flock
    // through its third argument; on Linux's 64-bit targets that struct is
    // (short, short, off_t, off_t, pid_t) as `Flock` is laid out.
    unsafe extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }

    /// Who holds an fcntl lock on FILE that would block a write lock: its
    /// pid (0 when another namespace's); None when no one does or FILE
    /// isn't there.
    fn fcntl_holder(f: &std::fs::File) -> Option<i32> {
        let mut l = Flock {
            l_type: F_WRLCK,
            l_whence: 0,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        // SAFETY: F_GETLK reads and fills L, a valid struct flock that
        // lives across the call; the descriptor is open.
        let rc = unsafe { fcntl(f.as_raw_fd(), F_GETLK, std::ptr::addr_of_mut!(l)) };
        (rc == 0 && l.l_type != F_UNLCK).then_some(l.l_pid)
    }

    fn major(dev: u64) -> u32 {
        u32::try_from(((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff)).unwrap_or(u32::MAX)
    }

    fn minor(dev: u64) -> u32 {
        u32::try_from(((dev >> 12) & 0xffff_ff00) | (dev & 0xff)).unwrap_or(u32::MAX)
    }

    fn alive(pid: u32) -> bool {
        Path::new(&format!("/proc/{pid}")).exists()
    }

    /// The locks of LIST (manager, file) someone holds, each said: an
    /// fcntl lock asked about with `F_GETLK`, an flock found in
    /// /proc/locks by the file's device and inode.
    pub fn locks_held(list: &[(&str, &str)]) -> Vec<String> {
        let mut out = Vec::new();
        let locks = std::fs::read_to_string("/proc/locks").unwrap_or_default();
        let held = proc_locks(&locks);
        for (who, file) in list {
            let Ok(f) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(O_NOFOLLOW | O_NONBLOCK)
                .open(file)
            else {
                continue;
            };
            let Ok(m) = f.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let pid = fcntl_holder(&f);
            // btrfs gives stat a subvolume's own device, /proc/locks the
            // file system's: then the inode alone, on that file system's
            // major number.
            let flocked = held.iter().any(|(a, b, i)| {
                *i == m.ino() && ((*a, *b) == (major(m.dev()), minor(m.dev())) || *a == 0)
            });
            if let Some(p) = pid {
                out.push(format!("{who} holds its lock {file} (pid {p})"));
            } else if flocked {
                out.push(format!("{who} holds its lock {file}"));
            }
        }
        out
    }

    /// Why the system is busy: one line per manager or updater at work.
    pub fn busy() -> Vec<String> {
        let mut out = locks_held(LOCKS);
        if Path::new(PACMAN_LOCK).exists() {
            out.push(format!("pacman holds its lock {PACMAN_LOCK} (or a killed pacman left it: remove it once no pacman runs)"));
        }
        if let Ok(t) = std::fs::read_to_string(ZYPP_PID) {
            if let Some(p) = zypp_busy(&t, &alive) {
                out.push(format!("zypper runs (pid {p}, {ZYPP_PID})"));
            }
        }
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let name = e.file_name();
                let Some(pid) = name
                    .to_str()
                    .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
                else {
                    continue;
                };
                if let Ok(c) = std::fs::read_to_string(e.path().join("comm")) {
                    if BUSY_COMMS.contains(&c.trim()) {
                        out.push(format!("{} runs (pid {pid})", c.trim()));
                    }
                }
            }
        }
        if crate::tool::which("systemctl").is_some() {
            let mut args: Vec<&str> = vec!["is-active"];
            args.extend(UPDATERS);
            if let Ok(o) = crate::tool::system("systemctl", &args, Duration::from_secs(60)) {
                for u in active_updaters(&o.stdout) {
                    out.push(format!("the updater {u} is active"));
                }
            }
        }
        out
    }
}

#[cfg(target_os = "linux")]
pub use linux::{busy, locks_held};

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
        assert_eq!(
            proc_locks(t),
            [(8, 2, 131), (8, 2, 131), (0, 0x2c, 7), (0xfd, 1, 5)]
        );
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

    /// A lock held by another process is seen, fcntl's and flock's, and
    /// nothing is taken by looking (python3 holds them; without it, said).
    #[cfg(target_os = "linux")]
    #[test]
    fn held_locks_seen() {
        use std::io::BufRead;
        let t = bko_holt::testutil::TempDir::new("bkob-busy");
        let f = t.path().join("lock");
        std::fs::write(&f, b"").unwrap();
        let fs = f.to_str().unwrap();
        assert!(locks_held(&[("dpkg", fs)]).is_empty());
        for how in [
            "fcntl.lockf(f, fcntl.LOCK_EX)",
            "fcntl.flock(f, fcntl.LOCK_EX)",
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
            let said = locks_held(&[("dpkg", fs)]);
            let _ = child.kill();
            let _ = child.wait();
            assert_eq!(said.len(), 1, "{how}: {said:?}");
            assert!(said[0].starts_with("dpkg holds its lock"), "{}", said[0]);
        }
        assert!(locks_held(&[("dpkg", fs)]).is_empty());
        assert!(locks_held(&[("x", "/nonexistent/lock")]).is_empty());
    }
}
