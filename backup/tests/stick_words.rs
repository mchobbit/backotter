//! What bko-stick-restore says of each `--accept-empty DEV` on its confirm
//! screen (`accept_empty_words`, stick/layer/usr/local/bin), for the
//! refusals of `bko-holt load` that the option answers (holt-json.md, "Plan
//! problems"): the function run by itself, its plan made up here.
//!
//! Needs bash, python3 and the repository's stick/ beside backup/.

use std::path::Path;
use std::process::Command;

/// The script's shell function NAME.
fn function(name: &str) -> String {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stick/layer/usr/local/bin/bko-stick-restore");
    let text = std::fs::read_to_string(script).unwrap();
    let from = text.find(&format!("\n{name}() {{\n")).unwrap();
    let end = text[from..].find("\n}\n").unwrap();
    text[from..from + end + 3].to_string()
}

/// Its line for `--accept-empty DEV` where load's plan has PROBLEM.
fn words(dev: &str, problem: &str) -> String {
    let dir = std::env::temp_dir().join(format!("bkob-words-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plan.json"),
        format!(r#"{{"format": "bko-holt-plan", "schema": 1, "problems": [{problem}]}}"#),
    )
    .unwrap();
    let run = format!(
        r#"set -uo pipefail
WORK=$1 LOG=$1/log ACCEPT=("$2") ACC_WORDS=() LOAD=(plan)
say() {{ :; }}
plan() {{ cat "$WORK/plan.json"; return 4; }}
{}
accept_empty_words
[[ "${{LOAD[*]}}" == "plan --accept-empty $2" ]] || exit 1
printf '%s\n' "${{ACC_WORDS[@]}}""#,
        function("accept_empty_words")
    );
    let out = Command::new("bash")
        .args(["-c", &run, "bash"])
        .arg(&dir)
        .arg(dev)
        .output()
        .expect("bash runs (this test needs it)");
    let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(out.status.success(), "{dev}: {out:?} {log}");
    String::from_utf8(out.stdout)
        .unwrap()
        .trim_end()
        .to_string()
}

#[test]
fn each_refusal_accept_empty_answers_has_its_own_words() {
    let generic = |dev: &str| {
        format!(
            "{dev} comes back EMPTY: what it holds isn't in the backup (the plan below says how)."
        )
    };
    assert_eq!(
        words("sda9", r#"{"code": "other", "text": "x"}"#),
        generic("sda9")
    );
    for (dev, problem) in [
        (
            "sda1",
            r#"{"code": "only_copy", "dev": "sda1", "target": "sda", "type": "ntfs", "mount": ""}"#,
        ),
        (
            "sda2",
            r#"{"code": "fs_unrecognised", "dev": "sda2", "mount": "/srv", "type": "reiserfs", "by": "fstab"}"#,
        ),
        (
            "vg0/old",
            r#"{"code": "lv_unread", "lv": "vg0/old", "bytes": 4096}"#,
        ),
        (
            "sda3",
            r#"{"code": "zfs_stale_pool", "dev": "sda3", "target": "sda", "pool": "rpool", "guid": "99", "live_guid": "15"}"#,
        ),
        (
            "sda4",
            r#"{"code": "zfs_not_imported", "dev": "sda4", "pool": "tank", "guid": "77"}"#,
        ),
    ] {
        assert_ne!(words(dev, problem), generic(dev), "{problem}");
    }
    // What bko-backup left out: mounted or not, and by whom, isn't
    // known.
    let left = r#"{"code": "only_copy", "dev": "tank/old", "target": "sda", "type": "", "mount": "", "by": "setup"}"#;
    assert_eq!(
        words("tank/old", left),
        "tank/old was left out of the backup by bko-backup, and what is on /dev/sda now \
         may be its only copy.  The restore erases it: tank/old comes back EMPTY, and what it \
         holds is lost."
    );
    let several = left.replace('}', r#", "more": 7}"#);
    assert_eq!(
        words("tank/old", &several),
        words("tank/old", left) + "  The same goes for 7 more of its pool's datasets."
    );
    // A pool that wasn't imported, its name and GUID where the plan has them.
    let end = "wasn't imported when the backup was made, so the backup has none of its data.  \
               It isn't made again: sda4 and whatever else it is on come back EMPTY, and what \
               they hold now is erased if their disks are restored here.";
    for (fields, named) in [
        (r#", "pool": "tank", "guid": "77""#, " named tank (GUID 77)"),
        ("", ""),
    ] {
        let p = format!(r#"{{"code": "zfs_not_imported", "dev": "sda4"{fields}}}"#);
        assert_eq!(
            words("sda4", &p),
            format!("sda4 holds a ZFS pool{named} that {end}")
        );
    }
}
