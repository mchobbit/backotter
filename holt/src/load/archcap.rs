//! The archiver's thread cap (boot-menu.md, "Other Options and the
//! low-RAM entries", LR1; approved by the user 2026-12-15): off by
//! default; with it, every archiver bko-holt runs uses at most N CPUs, so
//! that a restore fits a machine with little RAM.  rustic-bko's restore
//! peaked at 660 MiB with 2 CPUs and 982 MiB with 8 (rescue-ram.md,
//! measured 2026-12-14/15).  The cap changes how fast the archiver goes,
//! never what it writes.
//!
//! What each archiver honours, read in the forks (2026-12-15):
//!
//! - rustic-bko (`rustic_core` 0.14.0+backotter.8): the restore's reader
//!   pool is `available_parallelism()` x 4, at most 20 threads
//!   (`commands/restore.rs`, `READER_THREADS_PER_CPU`); the backup's
//!   `pariter` maps take `num_cpus`.  Both count the CPUs in the process's
//!   affinity mask on Linux, and neither reads a variable or an option.
//!   Its global rayon pool (the index's and the packs' `par_iter`s) reads
//!   `RAYON_NUM_THREADS`.
//! - restic-bko: Go's `GOMAXPROCS` (its default is the affinity mask's
//!   count on Linux).  Its restore's workers are the backend's connections
//!   (`-o local.connections`, 2 by default), left as they are.
//!
//! So a capped step gets both:
//!
//! - `BKO_ARCHIVER_THREADS=N`, `GOMAXPROCS=N` and `RAYON_NUM_THREADS=N` in
//!   its environment (`env`; the plan shows them);
//! - on Linux, its process pinned, between fork and exec, to the first N
//!   CPUs of the mask bko-holt has (`pin`), which the archiver, and an
//!   `sh -c` around it, inherit.  rustic-bko's restore then has 4 x N
//!   readers, at most 20.  Elsewhere (FreeBSD, illumos) there are the
//!   variables alone.
//!
//! Where it comes from: load's `--archiver-threads N`, else the variable
//! `BKO_ARCHIVER_THREADS` in bko-holt's own environment (`from_env`), so a
//! script (bko-stick-restore) can export it once for every bko-holt run:
//! `luks-headers` and `snapshot-layout` read the variable too
//! (`crate::luksfetch::Fetch::env_cap`).  0 or empty: no cap.  Only the
//! commands' entry points read it (load's `cap_from_env`), never
//! `load::parse_args`: report-bug's plan of the last run takes the cap
//! that run recorded (last-load.json's `archiver_threads_env`), and the
//! scenarios and tests their own arguments only.
//!
//! Not capped here: rustic-bko's backup (bko-stick-backup runs it itself,
//! and `bko-holt dump` runs no archiver).  Its `pariter` maps count the
//! affinity mask only, not these variables, so a script caps it by
//! pinning (`taskset -c 0-$((N-1))`).

use std::ffi::OsStr;
use std::process::Command;

/// The variable that names the cap, in bko-holt's environment and in each
/// capped step's.
pub const ENV: &str = "BKO_ARCHIVER_THREADS";

/// The largest cap: glibc's `CPU_SETSIZE`, the CPUs one affinity mask
/// holds here.
pub const MAX: u32 = 1024;

/// A cap as given (`--archiver-threads V`, `BKO_ARCHIVER_THREADS=V`): a
/// whole number of CPUs from 1 to `MAX`, or 0 for none.
pub fn parse(v: &str) -> Result<Option<u32>, String> {
    // autorewritten
    match v.parse() {
        Ok(0) => Ok(None),
        // u32's own parse takes a leading plus; a cap may have none (but
        // "+0" passes, as 0).
        Ok(n @ 1..=MAX) if !v.starts_with('+') => Ok(Some(n)),
        _ => Err(format!(
            "{v:?}: give the archiver's threads as a whole number from 1 to {MAX} (0: no cap)"
        )),
    }
}

/// The cap VALUE (`BKO_ARCHIVER_THREADS`'s) names: unset or empty, none.
pub fn from_value(value: Option<&OsStr>) -> Result<Option<u32>, String> {
    let Some(v) = value.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let v = v.to_str().ok_or_else(|| format!("{ENV}: not a number"))?;
    parse(v).map_err(|e| format!("{ENV}={e}"))
}

/// The cap bko-holt's environment names (`from_value`).  Tests never read
/// the process's, so a developer's shell can't change them.
pub fn from_env() -> Result<Option<u32>, String> {
    if cfg!(test) {
        return Ok(None);
    }
    from_value(std::env::var_os(ENV).as_deref())
}

/// The variables an archiver step runs with under cap N; none without one.
pub fn env(n: Option<u32>) -> Vec<(String, String)> {
    let Some(n) = n else {
        return Vec::new();
    };
    [ENV, "GOMAXPROCS", "RAYON_NUM_THREADS"]
        .map(|name| (name.to_string(), n.to_string()))
        .into()
}

/// The cap a step's own variables ENV name: its last
/// `BKO_ARCHIVER_THREADS`, when that is one (not 0, not invalid).
pub fn of_env(env: &[(String, String)]) -> Option<u32> {
    let (_, last) = env.iter().rfind(|(name, _)| name == ENV)?;
    parse(last).ok()?
}

/// CMD made to run on at most N CPUs when its variables ENV name a cap N
/// (`of_env`): on Linux, pinned between fork and exec to the first N CPUs
/// of the affinity mask bko-holt has (a mask that couldn't be read or set
/// leaves it as it was: the variables still cap Go and rayon).  Elsewhere,
/// and without a cap, unchanged.
pub fn pin(cmd: &mut Command, env: &[(String, String)]) {
    // autorewritten
    let Some(n) = of_env(env) else {
        return;
    };
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: the closure runs in the child between fork and exec and
        // only calls sched_getaffinity(2) and sched_setaffinity(2) on
        // masks on its own stack: system calls, async-signal-safe, that
        // touch no memory of the parent's and take no lock.
        unsafe {
            cmd.pre_exec(move || {
                affinity::limit(n);
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (cmd, n);
}

#[cfg(target_os = "linux")]
mod affinity {
    use std::os::raw::{c_int, c_ulong};

    /// A `cpu_set_t` of `super::MAX` CPUs, in libc's words.
    pub(super) type Mask = [c_ulong; WORDS];
    const WORDS: usize = super::MAX as usize / c_ulong::BITS as usize;

    // SAFETY: glibc's and musl's sched_getaffinity(3) and
    // sched_setaffinity(3): (pid_t, size_t, cpu_set_t *), returning 0 or
    // -1; cpu_set_t is an array of unsigned long, CPU i its bit i % BITS
    // of word i / BITS.
    unsafe extern "C" {
        fn sched_getaffinity(pid: c_int, size: usize, mask: *mut c_ulong) -> c_int;
        fn sched_setaffinity(pid: c_int, size: usize, mask: *const c_ulong) -> c_int;
    }

    /// MASK with only its first N CPUs, and whether that left any out.
    pub(super) fn first(mask: &Mask, n: u32) -> (Mask, bool) {
        // autoreviewed: original kept
        let mut out = [0; WORDS];
        let mut left = n;
        for (i, w) in mask.iter().enumerate() {
            for b in 0..c_ulong::BITS {
                if w & (1 << b) == 0 {
                    continue;
                }
                if left == 0 {
                    return (out, true);
                }
                out[i] |= 1 << b;
                left -= 1;
            }
        }
        (out, false)
    }

    /// This process (the child, between fork and exec) pinned to the
    /// first N CPUs it may run on.  Async-signal-safe: no allocation, no
    /// lock.  A call that fails leaves the mask as it was.
    pub(super) fn limit(n: u32) {
        // autoreviewed: original kept
        let mut mask: Mask = [0; WORDS];
        let size = size_of::<Mask>();
        // SAFETY: MASK is a writable cpu_set_t of SIZE bytes that lives for
        // the call.
        if unsafe { sched_getaffinity(0, size, mask.as_mut_ptr()) } != 0 {
            return;
        }
        let (cut, fewer) = first(&mask, n);
        if fewer {
            // SAFETY: CUT is a cpu_set_t of SIZE bytes that lives for the
            // call; a failure changes nothing.
            let _ = unsafe { sched_setaffinity(0, size, cut.as_ptr()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_takes_1_to_max_and_0_for_none() {
        assert_eq!(parse("1"), Ok(Some(1)));
        assert_eq!(parse("2"), Ok(Some(2)));
        assert_eq!(parse("1024"), Ok(Some(1024)));
        assert_eq!(parse("0"), Ok(None));
        for bad in ["", "-1", "+2", "1025", "two", "2 ", "1.5", "99999999999"] {
            let e = parse(bad).unwrap_err();
            assert!(e.contains("whole number from 1 to 1024"), "{bad}: {e}");
        }
    }

    #[test]
    fn the_variable_unset_or_empty_is_no_cap() {
        use std::ffi::OsStr;
        assert_eq!(from_value(None), Ok(None));
        assert_eq!(from_value(Some(OsStr::new(""))), Ok(None));
        assert_eq!(from_value(Some(OsStr::new("0"))), Ok(None));
        assert_eq!(from_value(Some(OsStr::new("2"))), Ok(Some(2)));
        let e = from_value(Some(OsStr::new("x"))).unwrap_err();
        assert!(e.starts_with("BKO_ARCHIVER_THREADS=\"x\""), "{e}");
        // Tests never read the process's.
        assert_eq!(from_env(), Ok(None));
    }

    #[test]
    fn a_cap_gives_the_variables_and_names_itself() {
        assert!(env(None).is_empty());
        let e = env(Some(2));
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            e,
            [
                kv("BKO_ARCHIVER_THREADS", "2"),
                kv("GOMAXPROCS", "2"),
                kv("RAYON_NUM_THREADS", "2")
            ]
        );
        assert_eq!(of_env(&e), Some(2));
        assert_eq!(of_env(&[]), None);
        assert_eq!(of_env(&[kv("BKO_ARCHIVER_THREADS", "0")]), None);
        assert_eq!(of_env(&[kv("BKO_ARCHIVER_THREADS", "x")]), None);
        let mut both = env(Some(1));
        both.push(kv("BKO_ARCHIVER_THREADS", "3"));
        assert_eq!(of_env(&both), Some(3));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn first_keeps_the_lowest_cpus_of_the_mask() {
        use affinity::{Mask, first};
        let mut m: Mask = Default::default();
        // CPUs 1, 3 and one in the second word.
        m[0] = 0b1010;
        m[1] = 1;
        let (c, fewer) = first(&m, 1);
        assert!(fewer);
        assert_eq!((c[0], c[1]), (0b10, 0));
        let (c, fewer) = first(&m, 2);
        assert!(fewer);
        assert_eq!((c[0], c[1]), (0b1010, 0));
        let (c, fewer) = first(&m, 3);
        assert!(!fewer && c == m);
        let (c, fewer) = first(&m, 8);
        assert!(!fewer && c == m);
    }

    /// A capped command runs on one CPU: what /proc says of the child.
    #[cfg(target_os = "linux")]
    #[test]
    fn pin_runs_the_command_on_n_cpus() {
        let allowed = |env: &[(String, String)]| {
            let mut c = Command::new("sh");
            c.args(["-c", "grep '^Cpus_allowed_list:' /proc/self/status"]);
            c.envs(env.iter().map(|(k, v)| (k, v)));
            pin(&mut c, env);
            let out = c.output().unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let one = allowed(&env(Some(1)));
        let list = one.split_whitespace().nth(1).unwrap_or("");
        assert!(
            !list.is_empty() && list.bytes().all(|b| b.is_ascii_digit()),
            "one CPU: {one}"
        );
        // Without a cap, the child has what this process has.
        let own = std::fs::read_to_string("/proc/self/status").unwrap();
        let own = own
            .lines()
            .find(|l| l.starts_with("Cpus_allowed_list:"))
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(allowed(&[]), own);
    }
}
