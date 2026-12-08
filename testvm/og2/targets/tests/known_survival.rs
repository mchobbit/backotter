//! s1-known-survival (docs/design/ottergrind2.md §10): a job that keeps
//! hitting KNOWN panics lives on and still finds the planted bug.  The
//! lower hook here stands for libFuzzer's (which aborts): it must never
//! see a known panic.  The plant is s1-filesource-short-read's diff; this
//! test fails on a tree with it, after the known panics were survived.
//!
//! One test in its own binary: the hook is per process.

use std::sync::atomic::{AtomicUsize, Ordering};

use og2_targets::device::Device;
use og2_targets::holt::devices::seed_input;
use og2_targets::{known, repo_root, run, seeds};

static LOWER: AtomicUsize = AtomicUsize::new(0);

#[test]
fn known_panics_are_survived_and_the_plant_still_found() {
    let job = std::env::temp_dir().join(format!("og2-known-survival-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&job);
    std::fs::create_dir_all(&job).unwrap();
    // SAFETY: this binary's only test, before any other thread reads it.
    unsafe { std::env::set_var("OG2_JOB_DIR", &job) };
    std::panic::set_hook(Box::new(|info| {
        eprintln!("lower hook: {info}");
        LOWER.fetch_add(1, Ordering::SeqCst);
    }));
    known::install();

    let ks = seeds::known_seeds(&repo_root());
    assert_eq!(ks.len(), 2);
    for round in 0..3 {
        for (name, data) in &ks {
            assert!(run("probe", data).is_ok(), "{name}, round {round}");
        }
    }
    assert_eq!(LOWER.load(Ordering::SeqCst), 0, "a known panic reached the lower (aborting) hook");
    let hits = known::hits();
    assert_eq!(hits.len(), 2, "ext's and xfs's rows: {hits:?}");
    // probe reads each device three ways (Mem, File, File at 2 TiB).
    assert!(hits.iter().all(|&(_, n)| n == 9), "each counted every time: {hits:?}");
    let tsv = std::fs::read_to_string(job.join("known-hits.tsv")).expect("known-hits.tsv");
    assert_eq!(tsv.lines().filter(|l| !l.starts_with('#')).count(), 2, "{tsv}");
    assert_eq!(std::fs::read_dir(job.join("known")).unwrap().count(), 2, "the first input of each row kept");

    // An unknown panic still reaches the lower hook.
    let r = std::panic::catch_unwind(|| known::catch(|| panic!("og2: not known")));
    assert!(r.is_err());
    assert_eq!(LOWER.load(Ordering::SeqCst), 1);

    // The plant: s1-filesource-short-read's reproducer.
    // ext4's sample cut to its first 3000 bytes (tests/plants.rs).
    let (_, _, p) = seeds::d9_samples(&repo_root()).into_iter().find(|s| s.0 == "ext4").unwrap();
    let cut = Device::decode(&std::fs::read(p).unwrap()).read(0, 3000);
    let _ = std::fs::remove_dir_all(&job);
    if let Err(f) = run("probe", &seed_input(0, &cut)) {
        panic!("after the known panics: {f}");
    }
}
