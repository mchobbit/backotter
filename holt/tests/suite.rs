//! What holt's own suite leaves unchecked, said where a gate can read it:
//! the `#[ignore]`d tests, each with its reason, and the marker of a test
//! that can check nothing where it runs (common/skip.rs).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/skip.rs"]
mod skip;

/// Why a test is ignored, by how its reason starts: "pinned", an open bug's
/// id (docs/audit-ledger.md's LIST-NUMBER, or OtterGrind2's "og2 KEY"): the
/// test fails until the bug is fixed, and then loses its `#[ignore]`; "root",
/// which GateTest2's gate:holt-root runs (gate/holt-root.sh); or "by-hand",
/// with what the reason names.  None is no reason.  gate:holt goes by the
/// same forms (gate/holt-test.sh, gate_judge_holt.py): there each pinned test
/// must fail, and its id be the ledger's.
fn kind(why: &str) -> Option<&'static str> {
    let id = why.split_once(": ").map_or("", |(id, _)| id);
    let small = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let bug = match id.strip_prefix("og2 ") {
        Some(key) => key.len() == 16 && key.bytes().all(|c| small(c) && c.is_ascii_hexdigit()),
        None => id.split_once('-').is_some_and(|(list, n)| {
            list.starts_with(|c: char| c.is_ascii_lowercase())
                && list.bytes().all(small)
                && !n.is_empty()
                && n.bytes().all(|c| c.is_ascii_digit())
        }),
    };
    if bug {
        Some("pinned")
    } else if why.starts_with("root only: ") {
        Some("root")
    } else if why.starts_with("needs BKO_") || why.starts_with("run by ") {
        Some("by-hand")
    } else {
        None
    }
}

/// The ignored tests of the Rust file TEXT: name and reason.
fn ignored(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines().map(str::trim_start);
    while let Some(l) = lines.next() {
        if !l.starts_with("#[ignore") {
            continue;
        }
        let why = l
            .split_once('"')
            .and_then(|(_, r)| r.rsplit_once('"'))
            .map_or("", |(why, _)| why);
        let name = lines
            .by_ref()
            .find_map(|l| l.strip_prefix("fn "))
            .and_then(|l| l.split_once('('))
            .unwrap_or_else(|| panic!("no fn after {l}"))
            .0;
        out.push((name.to_string(), why.to_string()));
    }
    out
}

fn files_of(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_of(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

/// Every ignored test says why, in one of `kind`'s forms, which libtest
/// repeats in each run ("test NAME ... ignored, WHY"), and has a name of its
/// own; OtterGrind2's have their input saved.  `cargo test --test suite --
/// --show-output` prints them all: KIND, NAME, FILE and WHY, with tabs between.
#[test]
fn ignored_tests_say_why() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (mut files, mut saved) = (Vec::new(), Vec::new());
    files_of(&here.join("src"), "rs", &mut files);
    files_of(&here.join("tests"), "rs", &mut files);
    files_of(&here.join("tests/fixtures/og2"), "bin", &mut saved);
    let mut all = BTreeMap::new();
    let mut bad = Vec::new();
    for f in files {
        let at = f.strip_prefix(here).unwrap().display().to_string();
        for (name, why) in ignored(&std::fs::read_to_string(&f).unwrap()) {
            match kind(&why) {
                Some(k) => println!("{k}\t{name}\t{at}\t{why}"),
                None => bad.push(format!("{at}: {name}: {why:?} is no reason `kind` knows")),
            }
            let key = why.strip_prefix("og2 ").and_then(|w| w.split(':').next());
            if key.is_some_and(|k| !saved.iter().any(|p| p.file_stem().unwrap() == k)) {
                bad.push(format!(
                    "{at}: {name}: tests/fixtures/og2 has no input of {why:?}"
                ));
            }
            if let Some(other) = all.insert(name.clone(), at.clone()) {
                bad.push(format!("{name}: in {other} and in {at}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(!all.is_empty());
}

#[test]
fn what_an_ignored_tests_reason_says() {
    let text = "    #[test]\n    #[ignore = \"cmds-7: a \\\"b\\\" c\"]\n    #[cfg(unix)]\n    fn a() {\n#[ignore]\nfn b() {}\n//! #[ignore]d\nlet x = \"#[ignore\";\n";
    assert_eq!(
        ignored(text),
        [
            ("a".to_string(), "cmds-7: a \\\"b\\\" c".to_string()),
            ("b".to_string(), String::new())
        ]
    );
    for (why, want) in [
        ("cmds-7: IDs change unsaid", Some("pinned")),
        ("r2fields-1: lost", Some("pinned")),
        ("og2 2c5b84305ce2573f: wraps", Some("pinned")),
        ("root only: a loop device", Some("root")),
        ("needs BKO_ESP_IMAGE", Some("by-hand")),
        ("run by testvm/audit/rust/d9-samples.sh", Some("by-hand")),
        ("", None),
        ("flaky", None),
        ("slow: takes a minute", None),
        ("cmds-7", None),
        ("Cmds-7: no list's", None),
        ("audit-cmds-7: two dashes", None),
        ("r2_fields-1: lost", None),
        ("og2 2c5b: wraps", None),
        ("og2 2C5B84305CE2573F: wraps", None),
        ("too-slow: takes a minute", None),
    ] {
        assert_eq!(kind(why), want, "{why}");
    }
}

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
