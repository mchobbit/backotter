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

    /// What `parse` says of a V that names no cap.
    fn refusal(v: &str) -> String {
        format!("{v:?}: give the archiver's threads as a whole number from 1 to 1024 (0: no cap)")
    }

    /// Variables as a step has them.
    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn parse_takes_1_to_max_and_0_for_none() {
        // autorewritten
        for (v, cap) in [
            ("0", None),
            ("00", None),
            // Passes as 0, though no other number may have a plus.
            ("+0", None),
            ("1", Some(1)),
            ("2", Some(2)),
            ("007", Some(7)),
            ("1023", Some(1023)),
            ("1024", Some(1024)),
        ] {
            assert_eq!(parse(v), Ok(cap), "{v}");
        }
        // The last two are 0 and 1 to a u32 that wraps.
        for bad in [
            "",
            "1025",
            "-1",
            "-0",
            " 0",
            "0 ",
            "+2",
            "two",
            " 2",
            "2 ",
            "2\n",
            "1.5",
            "0x2",
            "\u{662}",
            "\"",
            "4294967295",
            "4294967296",
            "4294967297",
        ] {
            assert_eq!(parse(bad), Err(refusal(bad)));
        }
    }

    #[test]
    fn from_value_takes_unset_and_empty_for_none_and_names_the_variable() {
        // autorewritten
        use std::os::unix::ffi::OsStrExt;
        let of = |v: &[u8]| from_value(Some(OsStrExt::from_bytes(v)));
        assert_eq!(from_value(None), Ok(None));
        assert_eq!(of(b""), Ok(None));
        assert_eq!(of(b"0"), Ok(None));
        assert_eq!(of(b"2"), Ok(Some(2)));
        for bad in ["x", " ", "1025"] {
            let e = format!("BKO_ARCHIVER_THREADS={}", refusal(bad));
            assert_eq!(of(bad.as_bytes()), Err(e));
        }
        let not_utf8 = "BKO_ARCHIVER_THREADS: not a number".to_string();
        assert_eq!(of(b"2\xff"), Err(not_utf8));
    }

    /// Shown where the variable is set: this test runs itself again with it.
    #[test]
    fn from_env_reads_nothing_in_a_test() {
        // autorewritten
        assert_eq!(from_env(), Ok(None));
        if std::env::var_os(ENV).is_some() {
            return;
        }
        let (_crate, module) = module_path!().split_once("::").unwrap();
        let again = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::from_env_reads_nothing_in_a_test"),
            ])
            .env(ENV, "3")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(
            again.status.success() && said.contains("1 passed"),
            "{said}"
        );
    }

    #[test]
    fn a_cap_gives_the_three_variables() {
        // autorewritten
        assert_eq!(env(None), []);
        // Three zeros for Some(0), which `parse` never gives.
        for (n, cap) in [(0, "0"), (2, "2"), (12, "12"), (1024, "1024")] {
            assert_eq!(
                env(Some(n)),
                vars(&[
                    ("BKO_ARCHIVER_THREADS", cap),
                    ("GOMAXPROCS", cap),
                    ("RAYON_NUM_THREADS", cap),
                ])
            );
        }
    }

    #[test]
    fn a_steps_last_cap_counts_and_only_if_it_is_one() {
        // autorewritten
        assert_eq!(of_env(&env(Some(2))), Some(2));
        assert_eq!(of_env(&[]), None);
        let others = [
            ("GOMAXPROCS", "2"),
            ("BKO_ARCHIVER_THREADS_", "2"),
            ("XBKO_ARCHIVER_THREADS", "2"),
            ("bko_archiver_threads", "2"),
        ];
        assert_eq!(of_env(&vars(&others)), None);
        for (caps, cap) in [
            (["1", "3"], Some(3)),
            (["3", "1"], Some(1)),
            (["x", "3"], Some(3)),
            (["3", "0"], None),
            (["3", "x"], None),
            (["3", ""], None),
            (["3", "1025"], None),
        ] {
            let step = vars(&[(ENV, caps[0]), (ENV, caps[1]), ("GOMAXPROCS", "9")]);
            assert_eq!(of_env(&step), cap, "{caps:?}");
        }
    }

    #[cfg(target_os = "linux")]
    mod on_linux {
        use super::super::affinity::{Mask, first, limit};
        use super::*;
        use std::os::raw::{c_int, c_ulong};

        const BITS: usize = c_ulong::BITS as usize;

        // SAFETY: as in `affinity`, whose own are private to it.
        unsafe extern "C" {
            fn sched_getaffinity(pid: c_int, size: usize, mask: *mut c_ulong) -> c_int;
            fn sched_setaffinity(pid: c_int, size: usize, mask: *const c_ulong) -> c_int;
        }

        fn mask_of(cpus: &[usize]) -> Mask {
            let mut mask = Mask::default();
            for cpu in cpus {
                mask[cpu / BITS] |= 1 << (cpu % BITS);
            }
            mask
        }

        /// The CPUs this thread may run on, as the kernel has them.
        fn own_cpus() -> Vec<usize> {
            let mut mask = Mask::default();
            // SAFETY: MASK is writable, of the size given.
            let r = unsafe { sched_getaffinity(0, size_of::<Mask>(), mask.as_mut_ptr()) };
            assert_eq!(r, 0);
            (0..mask.len() * BITS)
                .filter(|cpu| mask[cpu / BITS] >> (cpu % BITS) & 1 == 1)
                .collect()
        }

        fn run_on(cpus: &[usize]) {
            let mask = mask_of(cpus);
            // SAFETY: MASK is of the size given.
            let r = unsafe { sched_setaffinity(0, size_of::<Mask>(), mask.as_ptr()) };
            assert_eq!(r, 0, "{cpus:?}");
        }

        /// TEST run on all the CPUs we may use, then on every second one
        /// without the lowest (a mask with holes, where there are CPUs
        /// enough).  In a thread of its own: a mask is one thread's, and
        /// what that thread starts inherits it.
        fn on_full_and_holed_masks(test: fn(&[usize])) {
            // autorewritten
            let narrowed = std::thread::spawn(move || {
                let all = own_cpus();
                let holed: Vec<usize> = all.iter().copied().skip(1).step_by(2).collect();
                for cpus in [all, holed] {
                    if !cpus.is_empty() {
                        run_on(&cpus);
                        test(&cpus);
                    }
                }
            });
            narrowed.join().unwrap();
        }

        #[test]
        fn first_keeps_the_lowest_cpus_of_the_mask() {
            // autorewritten
            assert_eq!(size_of::<Mask>(), 128, "glibc's cpu_set_t");
            let full: Vec<usize> = (0..1024).collect();
            // Holes, both sides of a word's edge, words left out, the last CPU.
            let holed = vec![1, 3, BITS - 1, BITS, 3 * BITS + 5, 1023];
            for cpus in [full, holed, vec![]] {
                for n in (0..=1025).chain([u32::MAX]) {
                    let kept = cpus.len().min(n as usize);
                    assert_eq!(
                        first(&mask_of(&cpus), n),
                        (mask_of(&cpus[..kept]), kept < cpus.len()),
                        "{n} of {} CPUs",
                        cpus.len()
                    );
                }
            }
        }

        #[test]
        fn limit_leaves_the_first_n_cpus_the_thread_had() {
            // autorewritten
            on_full_and_holed_masks(|cpus| {
                for n in (1..).take(cpus.len() + 1) {
                    run_on(cpus);
                    limit(n);
                    assert_eq!(own_cpus(), cpus[..cpus.len().min(n as usize)], "{n}");
                }
                // No CPU at all: the kernel refuses, and nothing changes.
                run_on(cpus);
                limit(0);
                assert_eq!(own_cpus(), cpus);
            });
        }

        /// The CPUs a child may run on, as /proc has them, with CAP in its
        /// step's variables.
        fn allowed(cap: Option<usize>) -> String {
            // autorewritten
            let mut cat = Command::new("cat");
            cat.arg("/proc/self/status");
            if let Some(n) = cap {
                pin(&mut cat, &vars(&[(ENV, &n.to_string())]));
                assert_eq!(cat.get_envs().count(), 0, "`pin` sets no variable");
            }
            let out = cat.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
                .unwrap()
                .trim()
                .to_string()
        }

        #[test]
        fn pin_runs_the_command_on_the_first_n_cpus() {
            // autorewritten
            on_full_and_holed_masks(|cpus| {
                let all = cpus.len();
                for n in [1, all.div_ceil(2), all] {
                    // What a child has that inherits those N and isn't pinned.
                    run_on(&cpus[..n]);
                    let first_n = allowed(None);
                    run_on(cpus);
                    assert_eq!(allowed(Some(n)), first_n, "{n} of {cpus:?}");
                }
                assert_eq!(allowed(Some(1)), cpus[0].to_string());
                assert_eq!(allowed(Some(0)), allowed(None), "0 is no cap");
                assert_eq!(own_cpus(), cpus, "the parent keeps its own");
            });
        }
    }
}
