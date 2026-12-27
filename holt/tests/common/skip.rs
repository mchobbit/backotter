//! For a test that can check nothing where it runs (not root, a tool or a
//! file that isn't there).  It returns, and cargo prints "ok" for it, so it
//! says so here first: one marker for all of holt's tests, src/'s (lib.rs
//! has this file under cfg(test)) and tests/'s, which one grep over a run's
//! output finds.  Where a gate has what the test needs, it sets NEED_SPEC,
//! NEED_STICK or NEED_ROOT, and the test fails instead.

#![allow(dead_code)]

use std::io::Write;

/// How each line starts.
pub(crate) const MARKER: &str = "BKO-HOLT-TEST-SKIPPED: ";

/// docs/design/holt-json.md is here, beside holt/.
pub(crate) const NEED_SPEC: &str = "BKO_HOLT_NEED_SPEC";

/// The stick's own programs are here, in stick/ beside holt/, with python3
/// and bash to run them (`tests/backup_store.rs`).
pub(crate) const NEED_STICK: &str = "BKO_HOLT_NEED_STICK";

/// The tests run as root, with the tools and file systems the ones that
/// need root ask for (holt/README.md).
pub(crate) const NEED_ROOT: &str = "BKO_HOLT_NEED_ROOT";

/// Says that the running test checks nothing, and WHY, in one line: MARKER,
/// the test's name (its thread's), WHY.  Written to standard error itself,
/// in one write: of what a test that passes prints with eprintln!, cargo
/// shows nothing.
pub(crate) fn skip(why: &str) {
    let thread = std::thread::current();
    let line = format!(
        "{MARKER}{}: {}\n",
        thread.name().unwrap_or("?"),
        why.trim_end().replace('\n', "; ")
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// `skip`, but the test fails where NEED (above) is set and not empty.
#[track_caller]
pub(crate) fn skip_unless(need: &str, why: &str) {
    assert!(
        std::env::var_os(need).is_none_or(|v| v.is_empty()),
        "{why}, and {need} says the test has what it needs"
    );
    skip(why);
}
