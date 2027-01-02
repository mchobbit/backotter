//! Tests of commands/restore.rs.

use super::{at_mut, built_from, corpus, json, set, text};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::restore::with_repo_env;
use crate::load::jsonout::cmd_event;
use crate::load::layout::sample;
use crate::load::reformat;
use crate::load::{RUN_DIR, Stage, shell_quote};

/// Addresses that --repo is given, however their password is typed, and how
/// they are shown.
const ADDRESSES: [(&str, &str); 5] = [
    (
        "rest:https://zelda:my Tr1f@0rce w1sdom@hyrule:8000/castle",
        "rest:https://zelda:REDACTED@hyrule:8000/castle",
    ),
    (
        "rest:https://zelda:Tr1f/0rce - it's w1sdom@hyrule/castle",
        "rest:https://zelda:REDACTED@hyrule/castle",
    ),
    (
        "rest:https://zelda:Tr1f@0rce w1sdom/7@hyrule/castle",
        "rest:https://zelda:REDACTED@hyrule/castle",
    ),
    (
        "rest:zelda:Tr1f@0rce w1sdom@hyrule:8000/castle",
        "rest:zelda:REDACTED@hyrule:8000/castle",
    ),
    (
        "rclone::smb,host=hyrule,pass=Tr1f@0rce w1sdom:castle",
        "rclone::smb,host=hyrule,pass=REDACTED",
    ),
];

/// The password in --repo's address is in no line nor event of the restore
/// stage, a command or a script (third review of QA 30: `# snapshot latest of
/// ...` had a part of it): hidden by itself, not looked for in the line.  The
/// archiver is given it as it is.
#[test]
fn no_step_shows_the_repositorys_password() {
    // autorewritten
    // The restore alone, in the msdosfs wrapper, and with a shared
    // snapshot's script: how many steps have the address.
    for (dump, steps) in [
        (json(&sample::bios_mbr()), 1),
        (corpus("freebsd15"), 1),
        (corpus("tumbleweed"), 2),
    ] {
        for (repo, shown) in ADDRESSES {
            let b = built_from(&dump, &["--repo", repo]);
            let stage = [Stage::Restore, Stage::Snapshots]
                .map(|s| b.stage(s))
                .concat();
            let archivers = stage.iter().filter(|c| c.archiver);
            let quoted = shell_quote(repo);
            let is_given = |c: &&Cmd| c.argv.iter().any(|a| a == repo || a.contains(&quoted));
            assert_eq!(archivers.clone().filter(is_given).count(), steps, "{repo}");

            let events = archivers.map(|c| cmd_event("restore", 1, 1, c, false, None).compact());
            let said = text(&stage) + &events.collect::<Vec<_>>().join("\n");
            for word in ["Tr1f", "0rce", "w1sdom"] {
                assert_lacks!(said, word, "{repo}");
            }
            assert_has!(said, format!("# snapshot latest of {shown}, with "));
            assert_has!(said, format!(" --repository {} ", shell_quote(shown)));
            assert_has!(said, format!("\"--repository\",\"{shown}\""));
        }
    }
}

/// Nor in a script that a step writes to a file.
#[test]
fn no_script_written_shows_the_repositorys_password() {
    // autorewritten
    for (repo, shown) in ADDRESSES {
        let step = |repo| {
            let script = format!("restic-bko -r {} check\n", shell_quote(repo));
            Cmd::write_file("/run/bko-holt/a.sh", script)
        };
        let known = with_repo_env(vec![step(repo)], &[], repo);
        assert_eq!(known[0].shell(), step(shown).shell());
        assert_eq!(known[0].stdin, step(repo).stdin);
    }
}

// The reason that the plan gives for the file of globs names every kind of
// path that is left out, whichever come together.

const SNAPSHOTS_MADE: &str = "the contents of the shared snapshots, made after it";
const NO_SNAPSHOTS: &str = "which the new type can't hold as snapshots";
const POOLS: &str = "the files of the pools --pools leaves untouched";
const WINDOWS: &str = "the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty";
const RAW: &str = "the raw partitions' images, written to their partitions after it";

/// The reason in the plan of V.
#[track_caller]
fn globs_why(v: &Value) -> String {
    // autorewritten
    let b = built_from(v, &["--repo", "/r", "--password-file", "/p"]);
    assert_empty!(b.problems);
    let mut steps = b.stage(Stage::Restore).iter();
    let to = format!("{RUN_DIR}/restore.globs");
    let globs = steps.find(|c| c.write.as_deref() == Some(to.as_str()));
    globs
        .and_then(|c| c.why.clone())
        .expect("the file of globs")
}

/// Asserts that the reason in the plan of V has WANT, in that order, and
/// nothing of UNWANTED.
#[track_caller]
fn assert_why(v: &Value, want: &[&str], unwanted: &[&str]) {
    let why = globs_why(v);
    assert_order!(why, want);
    for text in unwanted {
        assert_lacks!(why, text);
    }
}

/// V as load has it with --reformat /=ext4.
fn as_ext4(v: &Value) -> Value {
    let work = reformat::work_out(v, &[("/".into(), "ext4".into())]);
    reformat::apply(v.clone(), &work)
}

/// V as load has it when --pools leaves the pool at /tank untouched.
fn without_tank(mut v: Value) -> Value {
    let zfs = r#"{"pools_from_labels": [], "left_out_paths": ["/tank"]}"#;
    set(&mut v, "storage.zfs", json(zfs));
    v
}

/// tumbleweed (snapper's snapshots) with an NTFS at /win where its swap was.
fn with_ntfs() -> Value {
    // autorewritten
    let mut v = corpus("tumbleweed");
    let ntfs =
        r#"{"type": "ntfs", "usage": "filesystem", "uuid": "0123456789ABCDEF", "label": null}"#;
    set(&mut v, "storage.disks.0.partitions.1.content", json(ntfs));
    let lines = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
    let mut lines = lines.iter_mut();
    let swap = lines.find(|l| l.get_str("resolves_to") == Some("vda2"));
    let line = r#"{"spec": "UUID=0123456789ABCDEF", "file": "/win", "type": "ntfs3", "options": "nofail", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#;
    *swap.unwrap() = json(line);
    v
}

#[test]
fn the_globs_reason_doesnt_promise_snapshots_that_reformat_drops() {
    let is_first = "left out of the restore (--reformat): btrfs subvolumes ";
    let v = as_ext4(&with_ntfs());
    let made = [SNAPSHOTS_MADE];
    assert_why(&v, &[is_first, NO_SNAPSHOTS, WINDOWS], &made);
    let v = without_tank(as_ext4(&corpus("tumbleweed")));
    assert_why(&v, &[is_first, NO_SNAPSHOTS, POOLS], &made);
}

#[test]
fn the_globs_reason_names_each_kind_beside_a_btrfs() {
    // autorewritten
    let v = without_tank(corpus("tumbleweed"));
    assert_why(&v, &[SNAPSHOTS_MADE, POOLS], &["--reformat"]);

    let mut v = corpus("tumbleweed");
    let another = r#"{"restore_globs": ["!/data/.snapshots/1/snapshot/**"]}"#;
    set(&mut v, "load_reformat", json(another));
    let of_another = "of a btrfs that --reformat makes another type, ";
    assert_why(&v, &[SNAPSHOTS_MADE, of_another, NO_SNAPSHOTS], &[]);
}

#[test]
fn the_globs_reason_names_the_raw_images_beside_a_pool() {
    let v = without_tank(corpus("gnomeos51"));
    let start = format!("left out of the restore: {POOLS}; {RAW}; and the backup tool's");
    assert_why(&v, &[&start], &[]);
}

/// One kind alone, or the two that go together: as ever.
#[test]
fn the_globs_reason_of_one_kind() {
    // autorewritten
    let own = "and the backup tool's own files: ";
    for (v, reason) in [
        (without_tank(json(&sample::bios_mbr())), POOLS),
        (corpus("gnomeos51"), RAW),
    ] {
        let start = format!("left out of the restore: {reason}; {own}");
        assert!(globs_why(&v).starts_with(&start), "{}", globs_why(&v));
    }
    let v = with_ntfs();
    assert_why(&v, &[SNAPSHOTS_MADE, WINDOWS, own], &["--"]);
    let v = as_ext4(&corpus("tumbleweed"));
    assert_why(&v, &[NO_SNAPSHOTS, own], &[SNAPSHOTS_MADE, POOLS, WINDOWS]);
}
