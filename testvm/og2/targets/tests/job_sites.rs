//! A fuzz job's recorded bugs (docs/design/ottergrind2.md §4.1, "After a
//! finding"): the process that meets one first lets it abort and says which
//! it is (site.tsv); the next, with that line in sites.tsv, survives and
//! counts it, and still aborts on every other.  The lower hook stands for
//! libFuzzer's.
//!
//! The lists are read once per process, so each step is this binary run
//! again on `step` alone.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use og2_targets::known;

static LOWER: AtomicUsize = AtomicUsize::new(0);

fn bug(n: usize) {
    let v = [1, 2, 3];
    assert!(v[std::hint::black_box(n)] > 0);
}

fn other_bug(n: usize) {
    let v = [1, 2, 3];
    assert!(v[std::hint::black_box(n)] > 0);
}

/// F's panic: whether the lower hook saw it, and whether `catch` survived it.
fn meet(f: impl FnOnce()) -> (bool, bool) {
    let n = LOWER.load(Ordering::SeqCst);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| known::catch(f)));
    (LOWER.load(Ordering::SeqCst) > n, matches!(r, Ok(Err(known::KnownHit(known::SITE)))))
}

const ABORTS: (bool, bool) = (true, false);
const SURVIVES: (bool, bool) = (false, true);

#[test]
fn step() {
    let Ok(step) = std::env::var("OG2_TEST_STEP") else { return };
    std::panic::set_hook(Box::new(|_| {
        LOWER.fetch_add(1, Ordering::SeqCst);
    }));
    known::install();
    match step.as_str() {
        "first" => assert_eq!(meet(|| bug(7)), ABORTS),
        "finding" => assert_eq!(meet(|| panic!("OG2-FINDING oracle=o path=p class=c module=m: 1")), ABORTS),
        "again" => {
            assert_eq!(meet(|| bug(8)), SURVIVES);
            assert_eq!(meet(|| panic!("OG2-FINDING oracle=o path=p class=c module=m: 2")), SURVIVES);
            // an inner catch (one side of a differential) doesn't end it: the outermost does
            let inner = std::cell::Cell::new(false);
            let r = meet(|| {
                let _ = known::catch(|| bug(9));
                inner.set(true);
            });
            assert_eq!((r, inner.get()), (SURVIVES, false));
            // a panic no catch is over (another thread's) can't be survived
            assert!(std::thread::spawn(|| bug(7)).join().is_err());
            assert_eq!(LOWER.load(Ordering::SeqCst), 1);
            assert_eq!(meet(|| panic!("OG2-FINDING oracle=o path=q class=c module=m: 2")), ABORTS);
            assert_eq!(meet(|| other_bug(7)), ABORTS);
            assert_eq!(meet(|| ()), (false, false));
        }
        s => panic!("step {s}"),
    }
}

fn run(step: &str, dir: Option<&Path>) {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "step", "--nocapture"]).env("OG2_TEST_STEP", step).env_remove("OG2_JOB_DIR");
    if let Some(d) = dir {
        c.env("OG2_JOB_DIR", d);
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "{step}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

fn site(dir: &Path) -> Vec<String> {
    let t = std::fs::read_to_string(dir.join("site.tsv")).unwrap();
    t.trim_end().split('\t').map(String::from).collect()
}

#[test]
fn a_recorded_bug_is_survived_and_every_other_aborts() {
    let dir: PathBuf = std::env::temp_dir().join(format!("og2-job-sites-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    run("first", None); // no job: nothing recorded, nothing written
    run("first", Some(&dir));
    let a = site(&dir);
    assert_eq!(a.len(), 3, "{a:?}");
    assert!(a[2].contains("job_sites.rs:"), "{a:?}");
    run("finding", Some(&dir));
    let f = site(&dir);
    assert_eq!(f[2], "oracle");
    std::fs::write(dir.join("sites.tsv"), format!("{}\t{}\n{}\t{}\n", a[0], a[2], f[0], f[2])).unwrap();
    run("again", Some(&dir));
    let hits = std::fs::read_to_string(dir.join("site-hits.tsv")).unwrap();
    assert!(hits.lines().count() == 2 && hits.contains(&a[0]) && hits.contains(&f[0]), "{hits}");
    assert_ne!(site(&dir)[0], a[0], "other_bug's");
    // the SITE column alone, whatever the message
    std::fs::write(dir.join("sites.tsv"), format!("{}\t{}\n{}\t{}\n", a[1], a[2], f[0], f[2])).unwrap();
    run("again", Some(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}
