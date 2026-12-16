//! BB4 against bko-store (docs/design/bko-backup.md, build steps):
//! backups.txt as `bko-store backups-txt` writes it, from the same
//! `snapshots --json`, line for line, the one difference listed (this
//! tool adds a snapshot's `partial:N` tags); and a store store.rs wrote
//! read by bko-store's own scanner (`store_machines`, what `bko-store
//! scan` lists for each file system), and a store bko-store made taken
//! as it is.  bko-store itself is run (stick/layer/usr/local/bin/bko-store,
//! python3).  The scan of a real file system, with a real repository, and
//! bko-rescue's: `store_scan.rs`.

#![cfg(target_os = "linux")]
#![allow(clippy::many_single_char_names, reason = "short-lived test values")]

use bko_backup::installid::InstallId;
use bko_backup::rustic::parse::{self, Snapshot};
use bko_backup::store::{self, Machine, Readme, Store};
use bko_holt::json::{Value, parse as json};
use bko_holt::testutil::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;

/// bko-store's clock, for `store-init`'s `created`.
const CLOCK: u64 = 1_796_000_000;
const NOW: &str = "2026-12-16T01:02:03Z";
const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";

fn bko_store() -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("stick/layer/usr/local/bin/bko-store");
    assert!(p.is_file(), "{}: bko-store isn't there", p.display());
    p
}

/// bko-store loaded as a module, its clock at `CLOCK`, then THEN (Python,
/// with `mod` and `args`, the rest of ARGS): (exit status, standard
/// output).
fn py(then: &str, args: &[&str]) -> (i32, String) {
    let run = format!(
        "import sys, json, importlib.machinery, importlib.util\n\
         path, now, args = sys.argv[1], int(sys.argv[2]), sys.argv[3:]\n\
         loader = importlib.machinery.SourceFileLoader('bko_store', path)\n\
         mod = importlib.util.module_from_spec(importlib.util.spec_from_loader('bko_store', loader))\n\
         loader.exec_module(mod)\n\
         mod.time.time = lambda: now\n\
         {then}\n"
    );
    let out = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(run)
        .arg(bko_store())
        .arg(CLOCK.to_string())
        .args(args)
        .output()
        .expect("python3 runs (this test needs it)");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !err.contains("Traceback"),
        "bko-store {args:?} failed: {err}"
    );
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
    )
}

/// The `bko-store` command line ARGS.
fn command(args: &[&str]) -> (i32, String) {
    py("sys.exit(mod.main(args))", args)
}

fn id(c: char) -> String {
    std::iter::repeat_n(c, 64).collect()
}

/// `snapshots --json` as rustic-bko writes it: groups of snapshots, one
/// snapshot alone too; times with offsets and fractions, two in one
/// second, one before 1970; hostnames with white space Python's `\s`
/// and Rust's both take (and a zero-width space neither does), none, and
/// a missing one; tags null, `excluded:`, `partial:`.
fn snapshots_json() -> String {
    format!(
        r#"[{{"group_key": {{"hostname": "lovelace", "label": "", "paths": ["/"]}}, "snapshots": [
  {{"id": "{a}", "time": "2026-12-16T01:02:03.250+01:00", "tree": "t", "paths": ["/"], "hostname": "lovelace",
    "tags": ["bko-unchecked", "excluded:/srv/cache", "partial:3", "excluded:/var/tmp"]}},
  {{"id": "{b}", "time": "2026-12-16T00:02:03.999Z", "tree": "t", "paths": ["/"],
    "hostname": "love\u00a0lace\u3000x\u001fy\u0085z\u200bw  \t v", "tags": []}},
  {{"id": "{z}", "time": "2026-12-16T00:02:03.001Z", "tree": "t", "paths": ["/"], "hostname": "same-second", "tags": ["partial:1"]}},
  {{"id": "{c}", "time": "1969-07-20T20:17:40Z", "tree": "t", "paths": ["/"], "hostname": "",
    "tags": ["excluded:/a", "excluded:/b", "other", "bko-damaged", "bko-unchecked"]}},
  {{"id": "{d}", "time": "2026-12-31T23:59:59-05:00", "tree": "t", "paths": ["/"], "hostname": "x", "tags": null,
    "original": "{e}"}}
]}},
{{"id": "{f}", "time": "2026-11-01T12:00:00+00:00", "tree": "t", "paths": ["/"], "tags": ["bko-unchecked"]}}
]"#,
        a = id('a'),
        b = id('b'),
        z = "0".repeat(64),
        c = id('c'),
        d = id('d'),
        e = id('e'),
        f = id('f'),
    )
}

#[test]
fn backups_txt_against_bko_store() {
    let t = TempDir::new("bkob-bb4-txt");
    let snaps_file = t.path().join("snapshots.json");
    let text = snapshots_json();
    std::fs::write(&snaps_file, &text).unwrap();
    let out = t.path().join("backups.txt");
    let (code, _) = command(&[
        "backups-txt",
        snaps_file.to_str().unwrap(),
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    let theirs = std::fs::read_to_string(&out).unwrap();
    let snaps = parse::snapshots(&text).unwrap();
    assert_eq!(snaps.len(), 6);
    let ours = store::backups_txt(&snaps);
    eprintln!("bko-store's backups.txt:\n{theirs}bko-backup's:\n{ours}");
    let (a, b): (Vec<&str>, Vec<&str>) = (theirs.lines().collect(), ours.lines().collect());
    assert_eq!(a.len(), b.len());
    let mut partial = 0;
    for (x, y) in a.iter().zip(&b) {
        if x == y {
            continue;
        }
        // The one difference: a line's partial: tags, added at its end.
        let rest = y
            .strip_prefix(x)
            .unwrap_or_else(|| panic!("{x:?} against {y:?}"));
        assert!(
            rest.split("  ").skip(1).all(|w| w.starts_with("partial:")) && rest.starts_with("  "),
            "{x:?} against {y:?}"
        );
        partial += 1;
    }
    assert_eq!(partial, 2, "the two snapshots tagged partial:N");
    assert!(ours.ends_with('\n') && theirs.ends_with('\n'));
}

fn machine_with_repo(s: &Store) -> Machine {
    let m = s.machine(&InstallId::parse(ID).unwrap()).unwrap();
    // bko-store lists a machine whose repo/ has a config.
    std::fs::create_dir(m.path().join("repo")).unwrap();
    std::fs::write(m.path().join("repo/config"), "x").unwrap();
    m
}

/// bko-store's `store_machines` of the file system at TOP: its store.json
/// and its machines, as `bko-store scan` gives them.
fn store_machines(top: &Path) -> (Value, Vec<Value>) {
    let (code, out) = py(
        "st, found = mod.store_machines(args[0])\nprint(json.dumps([st, found]))",
        &[top.to_str().unwrap()],
    );
    assert_eq!(code, 0);
    let v = json(out.trim()).unwrap();
    let Value::Arr(a) = v else { panic!("{out}") };
    let machines = a[1].as_array().unwrap().clone();
    (a[0].clone(), machines)
}

#[test]
fn bko_store_reads_our_store() {
    let t = TempDir::new("bkob-bb4-ours");
    let top = t.path().join("fs");
    std::fs::create_dir(&top).unwrap();
    let s = Store::open(&top, NOW).unwrap();

    // A store with no machine yet: bko-store takes its store.json.
    let (st, found) = store_machines(&top);
    assert_eq!(st.get_str("format"), Some("backotter-store"));
    assert_eq!(st.get_u64("schema"), Some(1));
    assert_eq!(st.get_str("created"), Some(NOW));
    assert!(found.is_empty());

    // Its repository made, nothing else yet: listed, not finished.
    let m = machine_with_repo(&s);
    let (_, found) = store_machines(&top);
    assert_eq!(found.len(), 1);
    let f = &found[0];
    assert_eq!(f.get_str("id"), Some(ID));
    assert_eq!(f.get_str("layout"), Some("store"));
    assert_eq!(f.get_str("repo"), m.path().join("repo").to_str());
    assert_eq!(f.get_bool("finished"), Some(false));
    assert!(f.get("backups").is_some_and(Value::is_null));

    // backups.txt and README.txt written.
    let snaps = parse::snapshots(&snapshots_json()).unwrap();
    m.write_backups_txt(&snaps).unwrap();
    let checked = snaps
        .iter()
        .rev()
        .find(|x| !x.has_tag("bko-unchecked"))
        .unwrap();
    let newest = snaps.last().unwrap();
    let disks = vec![store::Disk {
        name: "vda".into(),
        size: Some("16 GiB".into()),
        model: None,
        serial: None,
    }];
    let id = InstallId::parse(ID).unwrap();
    let r = Readme {
        hostname: "lovelace",
        os: "Debian GNU/Linux 13 (trixie)",
        install_id: &id,
        fs_uuid: "5a1e77c0-0000-4000-8000-000000000001",
        checked,
        newest: Some(newest),
        disks: &disks,
        encrypted: false,
        luks_headers: false,
        recovery_key: false,
        left_out: &[],
    };
    m.write_readme(&store::readme(&r)).unwrap();
    let (_, found) = store_machines(&top);
    let f = &found[0];
    eprintln!("bko-store's machine: {}", f.compact());
    assert_eq!(f.get_str("hostname"), Some("lovelace"));
    assert_eq!(f.get_str("os"), Some("Debian GNU/Linux 13 (trixie)"));
    assert_eq!(f.get_bool("finished"), Some(true));
    assert_eq!(f.get_u64("backups"), Some(6));
    assert_eq!(f.get_u64("checked"), Some(3));
    // backups.txt's newest line, to the minute, in UTC.
    assert_eq!(f.get_str("newest"), Some("2027-01-01T04:59:00Z"));
    assert_eq!(f.get_str("newest_checked"), Some("2027-01-01T04:59:00Z"));
    // The same through `bko-store machine-info`.
    let (code, out) = command(&["machine-info", m.path().to_str().unwrap()]);
    assert_eq!(code, 0);
    let mi = json(out.trim()).unwrap();
    assert_eq!(mi.get_str("hostname"), Some("lovelace"));
    assert_eq!(mi.get_u64("checked"), Some(3));

    // A README with no hostname: none, as bko-stick-backup's.
    let bare = Readme { hostname: "", ..r };
    m.write_readme(&store::readme(&bare)).unwrap();
    let (_, found) = store_machines(&top);
    // backups.txt's newest line's then: "x".
    assert_eq!(found[0].get_str("hostname"), Some("x"));
}

/// A store bko-store made (`store-init`, as bko-stick-backup makes one) is
/// taken as it is: its store.json and README.txt kept.
#[test]
fn a_store_bko_store_made() {
    let t = TempDir::new("bkob-bb4-theirs");
    let top = t.path().join("fs");
    std::fs::create_dir_all(top.join("backotter")).unwrap();
    let (code, _) = command(&["store-init", top.join("backotter").to_str().unwrap()]);
    assert_eq!(code, 0);
    let before: Vec<Vec<u8>> = ["store.json", "README.txt"]
        .iter()
        .map(|n| std::fs::read(top.join("backotter").join(n)).unwrap())
        .collect();
    let created = json(std::str::from_utf8(&before[0]).unwrap()).unwrap();
    assert_eq!(created.get_str("created"), Some("2026-11-30T00:53:20Z"));
    let s = Store::open(&top, NOW).unwrap();
    let after: Vec<Vec<u8>> = ["store.json", "README.txt"]
        .iter()
        .map(|n| std::fs::read(top.join("backotter").join(n)).unwrap())
        .collect();
    assert_eq!(before, after);
    machine_with_repo(&s);
    let (_, found) = store_machines(&top);
    assert_eq!(found.len(), 1);
}

/// The time of every snapshot in backups.txt's names is what bko-store
/// writes for the same snapshot (its `backup_name`).
#[test]
fn names_as_bko_store() {
    let snaps: Vec<Snapshot> = parse::snapshots(&snapshots_json()).unwrap();
    for s in &snaps {
        let (code, out) = py(
            "print(mod.backup_name({'time': args[0]}))",
            &[s.time.as_str()],
        );
        assert_eq!(code, 0);
        assert_eq!(out.trim_end(), store::backup_name(s.utc.0), "{}", s.time);
    }
}
