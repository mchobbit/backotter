//! What holt's own suite leaves unchecked, said where a gate can read it:
//! the marker of a test that can check nothing where it runs
//! (common/skip.rs).

use std::process::Command;

#[path = "common/skip.rs"]
mod skip;

/// Set for `skipping_child` by `a_skipped_test_says_so`.
const SKIPPING_CHILD: &str = "BKO_HOLT_SKIPPING_CHILD";

/// Run by `a_skipped_test_says_so`: a test that returns early.
#[test]
fn skipping_child() {
    if std::env::var_os(SKIPPING_CHILD).is_some() {
        skip::skip_unless(skip::NEED_ROOT, "not root,\nnor anything\n");
    }
}

/// The marker's line is in the output of a run that passes, whose tests'
/// own prints cargo leaves out, and names the test; where a gate says the
/// test has what it needs, it fails.
#[test]
fn a_skipped_test_says_so() {
    let run = |need: Option<&str>, args: &[&str]| {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "skipping_child"])
            .args(args)
            .env(SKIPPING_CHILD, "1");
        match need {
            Some(v) => c.env(skip::NEED_ROOT, v),
            None => c.env_remove(skip::NEED_ROOT),
        };
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    for args in [&[][..], &["--test-threads=1"]] {
        for need in [None, Some("")] {
            let (ok, out, err) = run(need, args);
            assert!(ok && out.contains("1 passed"), "{need:?} {args:?}: {out}");
            assert_eq!(
                err, "BKO-HOLT-TEST-SKIPPED: skipping_child: not root,; nor anything\n",
                "{need:?} {args:?}"
            );
        }
        let (ok, out, err) = run(Some("1"), args);
        assert!(!ok && out.contains("1 failed"), "{args:?}: {out}");
        assert!(
            out.contains("BKO_HOLT_NEED_ROOT says the test has what it needs"),
            "{out}"
        );
        assert!(!err.contains(skip::MARKER), "{err}");
    }
}
