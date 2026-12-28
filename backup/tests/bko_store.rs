//! BB3's proof (docs/design/bko-backup.md, "system.json", "Testing"):
//! bko-backup's system.json, `system_id`, `layouts_since` and
//! `snapshot_root` against bko-store's own output on the same inputs,
//! bko-store itself run (stick/layer/usr/local/bin/bko-store, python3), its
//! clock fixed.  Every field both write must be equal, key for key in the
//! same order; the differences are listed here, each on purpose
//! (system.rs's header says why), and any other fails the test.
//!
//! Needs python3 and the repository's stick/ and holt/tests/corpus/ beside
//! backup/.  `snapshot_root` is compared on 64-bit Linux only, where
//! bko-store reads it.

use bko_backup::config::Keyboard;
use bko_backup::installid::InstallId;
use bko_backup::system::{self, Capture, Drive, DriveFacts, How, Inputs, Repository};
use bko_holt::json::{Value, parse};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The time both write as `written`.
const CLOCK: u64 = 1_796_000_000;
const REPO_ID: &str = "c0ffee00000000000000000000000000000000000000000000000000000000aa";
const WRITTEN_BY: &str = "bko-backup 0.1.0";
const SINCE_IN: &str = "2026-12-01T03:00:03+01:00";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn bko_store() -> PathBuf {
    let p = repo().join("stick/layer/usr/local/bin/bko-store");
    assert!(p.is_file(), "{}: bko-store isn't there", p.display());
    p
}

/// A new directory of this test's own.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bko-store-cmp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// bko-store ARGS, its clock at `CLOCK`: (exit status, standard output).
fn store(args: &[&str]) -> (i32, String) {
    const RUN: &str = "import sys, importlib.machinery, importlib.util\n\
        path, now = sys.argv[1], int(sys.argv[2])\n\
        loader = importlib.machinery.SourceFileLoader('bko_store', path)\n\
        mod = importlib.util.module_from_spec(importlib.util.spec_from_loader('bko_store', loader))\n\
        loader.exec_module(mod)\n\
        mod.time.time = lambda: now\n\
        sys.exit(mod.main(sys.argv[3:]))\n";
    let out = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(RUN)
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

/// Where A (bko-store's) and B (bko-backup's) differ: `added P` (only
/// bko-backup's has it), `removed P`, `changed P`, `order P` (the keys
/// both have, in another order).
fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    let at = |k: &str| {
        if path.is_empty() {
            k.to_string()
        } else {
            format!("{path}.{k}")
        }
    };
    match (a.as_object(), b.as_object()) {
        (Some(ka), Some(kb)) => {
            for (k, va) in ka {
                match b.get(k) {
                    Some(vb) => diff(va, vb, &at(k), out),
                    None => out.push(format!("removed {}", at(k))),
                }
            }
            for (k, _) in kb {
                if a.get(k).is_none() {
                    out.push(format!("added {}", at(k)));
                }
            }
            let common = |x: &[(String, Value)], y: &Value| -> Vec<String> {
                x.iter()
                    .filter(|(k, _)| y.get(k).is_some())
                    .map(|(k, _)| k.clone())
                    .collect()
            };
            if common(ka, b) != common(kb, a) {
                out.push(format!("order {path}"));
            }
        }
        _ if a != b => out.push(format!("changed {path}")),
        _ => {}
    }
}

/// os-release as the dump read it, for bko-store's --os-release.
fn os_release(lay: &Value) -> String {
    use std::fmt::Write as _;
    let mut t = String::new();
    for (key, k) in [
        ("ID", "id"),
        ("VERSION_ID", "version_id"),
        ("PRETTY_NAME", "pretty_name"),
    ] {
        if let Some(v) = lay.str_at(&["os", k]) {
            let _ = writeln!(t, "{key}=\"{v}\"");
        }
    }
    t
}

#[allow(clippy::struct_excessive_bools, reason = "one flag a difference")]
/// A local drive as a run names it.
fn drive() -> Repository {
    Repository::Drive(Drive::new(
        "1b2c3d4e-0000-4000-8000-000000000001",
        DriveFacts {
            label: Some("BKO".into()),
            serial: None,
            fstype: Some("ext4".into()),
            luks_uuid: None,
        },
        "backotter/machines/m/repo",
    ))
}

/// How the case's system.json names its repository.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Repo {
    /// A path, as bko-store is given it.
    Local,
    Rest,
    /// A local drive as a run names it (`repository.drive`, `url` null).
    Drive,
}

struct Case<'a> {
    name: &'a str,
    dump: String,
    install_id: &'a str,
    /// bko-store's --os-release text; None: made from the dump's `os`.
    os_release: Option<String>,
    at_setup: Option<Keyboard>,
    repo: Repo,
    since: bool,
    hint: bool,
    root: bool,
}

impl Case<'_> {
    fn corpus(name: &str) -> String {
        let p = repo().join("holt/tests/corpus").join(name).join("src.json");
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }
}

/// One case: bko-store's and bko-backup's documents, and where they
/// differ.
fn compare(c: &Case<'_>) -> Vec<String> {
    let d = scratch(c.name);
    let lay = parse(&c.dump).unwrap();
    let dump_file = d.join("dump.json");
    std::fs::write(&dump_file, &c.dump).unwrap();
    let osrel = d.join("os-release");
    std::fs::write(
        &osrel,
        c.os_release.clone().unwrap_or_else(|| os_release(&lay)),
    )
    .unwrap();
    let root = d.join("root");
    std::fs::create_dir(&root).unwrap();
    let out = d.join("system.json");
    let url = if c.repo == Repo::Rest {
        "rest:https://bko@nas.example:8000/machine"
    } else {
        "/run/bko-backup/target/backotter/machines/m/repo"
    };
    let s = |p: &Path| p.to_str().unwrap().to_string();
    let mut args: Vec<String> = [
        "system-json",
        "--dump",
        &s(&dump_file),
        "--install-id",
        c.install_id,
        "--out",
        &s(&out),
        "--os-release",
        &s(&osrel),
        "--repo-url",
        url,
        "--repo-id",
        REPO_ID,
        "--sequence",
        "42",
        "--written-by",
        WRITTEN_BY,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    for (flag, p) in [
        ("--hostname", &["host", "hostname"][..]),
        ("--kernel", &["os", "kernel_release"]),
        ("--boot-mode", &["firmware", "mode"]),
    ] {
        if let Some(v) = lay.str_at(p).filter(|v| !v.is_empty()) {
            args.extend([flag.to_string(), v.to_string()]);
        }
    }
    if c.since {
        args.extend(["--layouts-since".into(), SINCE_IN.into()]);
    }
    if c.root {
        args.extend(["--root".into(), s(&root)]);
    }
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, _) = store(&argv);
    assert_eq!(code, 0, "bko-store system-json, case {}", c.name);
    let theirs = parse(&std::fs::read_to_string(&out).unwrap()).unwrap();

    let id = InstallId::parse(c.install_id).unwrap();
    let ours = system::build(&Inputs {
        layout: &lay,
        install_id: &id,
        sequence: 42,
        written: CLOCK,
        written_by: WRITTEN_BY.into(),
        repository: match c.repo {
            Repo::Rest => Repository::Rest { url: url.into() },
            Repo::Drive => drive(),
            Repo::Local => Repository::Local { url: url.into() },
        },
        repository_id: REPO_ID.into(),
        snapshot_root: c
            .root
            .then(|| bko_backup::rootmeta::root_meta(&root).unwrap()),
        capture: vec![Capture {
            path: "/".into(),
            fstype: "ext4".into(),
            how: How::Live,
        }],
        at_setup: c.at_setup.as_ref(),
        layouts_since: c.since.then(|| SINCE_IN.to_string()),
        since_unread: false,
        password_hint: c.hint.then(|| "the blue notebook".to_string()),
    })
    .unwrap();
    // The file bko-backup writes reads back as the same document.
    let text = system::render(&ours).unwrap();
    assert_eq!(parse(&text).unwrap(), ours);
    let mut found = Vec::new();
    diff(&theirs, &ours, "", &mut found);
    let _ = std::fs::remove_dir_all(&d);
    found
}

/// The differences every case has (system.rs's header).
const ALWAYS: &[&str] = &[
    "added machine.dmi",
    "added os.secure_boot",
    "added backup.capture",
];

fn expect(extra: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ALWAYS
        .iter()
        .chain(extra)
        .map(ToString::to_string)
        .collect();
    v.sort();
    v
}

fn check(c: &Case<'_>, extra: &[&str]) {
    let mut got = compare(c);
    got.sort();
    eprintln!("{}: differences from bko-store: {}", c.name, got.join(", "));
    assert_eq!(got, expect(extra), "case {}", c.name);
}

/// `snapshot_root` on Linux, where bko-store reads one.
const ROOT: bool = cfg!(all(target_os = "linux", target_pointer_width = "64"));

#[test]
fn system_json_against_bko_store() {
    let base = |name: &'static str, corpus: &str, install_id: &'static str| Case {
        name,
        dump: Case::corpus(corpus),
        install_id,
        os_release: None,
        at_setup: None,
        repo: Repo::Local,
        since: false,
        hint: false,
        root: ROOT,
    };
    // A UUID install ID, a plain ext4-on-LVM Debian, layouts_since given.
    check(
        &Case {
            since: true,
            ..base(
                "debian13",
                "debian13-hostile",
                "0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7",
            )
        },
        &[],
    );
    // root-<UUID> in capitals; BIOS; no VERSION_ID.
    check(
        &base(
            "guix-bios",
            "guix15-bios",
            "root-0B7E2A1C-4D5E-4F60-8A71-92B3C4D5E6F7",
        ),
        &[],
    );
    // ZFS pools: their features; a ZFS root's GUID as the install ID (a
    // derived UUID); a REST repository.
    check(
        &Case {
            repo: Repo::Rest,
            ..base("ubuntu-zfs", "ubuntu26-zfs", "root-1234567890123456789")
        },
        &[
            "changed requirements.zfs_features",
            "changed backup.repository.kind",
        ],
    );
    check(
        &base(
            "truenas",
            "truenas25",
            "5f0e6b9c-0000-4000-8000-000000000001",
        ),
        &["changed requirements.zfs_features"],
    );
    // keyboard and time sections; setup's at_setup; a hint.
    check(
        &Case {
            at_setup: Some(Keyboard::Xkb {
                layout: "de".into(),
                variant: "nodeadkeys".into(),
            }),
            hint: true,
            ..base("gnomeos", "gnomeos51-tpm", "my-laptop.2")
        },
        &["changed keyboard.at_setup", "added password_hint"],
    );
    // The same without at_setup: bko-store's null.
    check(&base("gnomeos-plain", "gnomeos51-tpm", "my-laptop.2"), &[]);
    // A local drive as a run names it: by its file system, `url` null
    // where bko-store writes the path it is given (BB10's proof,
    // finding 1).
    check(
        &Case {
            repo: Repo::Drive,
            ..base(
                "debian13-drive",
                "debian13-hostile",
                "0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7",
            )
        },
        &[
            "changed backup.repository.url",
            "added backup.repository.drive",
        ],
    );
}

/// The two differences that come from reading the same input otherwise:
/// os-release's shell quoting (the dump's parser undoes it, bko-store
/// doesn't), and a section's size counted as bko-holt counts it
/// (UTF-8) or as Python writes it (ASCII escapes).
#[test]
fn system_json_reading_differences() {
    let wide = "\u{e9}".repeat(3000);
    let dump = format!(
        r#"{{"format": "bko-holt", "schema": 1, "host": {{"hostname": "h"}},
             "os": {{"id": "debian", "version_id": "13", "pretty_name": "Debian \"Q\" 13",
                     "kernel_release": "6.12.1"}},
             "firmware": {{"mode": "uefi", "secure_boot": false}},
             "keyboard": {{"canonical": {{"layout": "{wide}"}}}},
             "time": {{"zone": "Europe/Paris"}}}}"#
    );
    let lay = parse(&dump).unwrap();
    assert!(lay.get("keyboard").unwrap().compact().len() < bko_holt::stick::SECTION_MAX);
    check(
        &Case {
            name: "quoting-and-width",
            dump,
            install_id: "0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7",
            os_release: Some(
                "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian \\\"Q\\\" 13\"\n".into(),
            ),
            at_setup: None,
            repo: Repo::Local,
            since: false,
            hint: false,
            root: false,
        },
        &["changed os.pretty_name", "added keyboard"],
    );
}

#[test]
fn system_id_against_bko_store() {
    let long = "Z".repeat(64);
    for id in [
        "0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f7",
        "0B7E2A1C-4D5E-4F60-8A71-92B3C4D5E6F7",
        "root-0B7E2A1C-4D5E-4F60-8A71-92B3C4D5E6F7",
        "root-1234567890123456789",
        "my-laptop.2",
        "x",
        "root-",
        "root-0b7e2a1c-4d5e-4f60-8a71-92b3c4d5e6f",
        long.as_str(),
    ] {
        let (code, out) = store(&["system-id", id]);
        assert_eq!(code, 0, "{id}");
        assert_eq!(
            out.trim_end(),
            system::system_id(&InstallId::parse(id).unwrap()),
            "{id}"
        );
    }
}

const SNAPS: &str = r#"[{"group_key": {"hostname": "h", "label": "", "paths": []}, "snapshots": [
  {"id": "1111111111111111111111111111111111111111111111111111111111111111", "time": "2026-11-20T10:00:00.5+01:00",
   "tree": "aa", "paths": ["/"], "hostname": "h", "tags": []},
  {"id": "2222222222222222222222222222222222222222222222222222222222222222", "time": "2026-12-01T03:00:03.999999999+01:00",
   "tree": "bb", "paths": ["/"], "hostname": "h", "tags": ["bko-unchecked"]},
  {"id": "3333333333333333333333333333333333333333333333333333333333333333", "time": "2026-12-02T23:30:00Z",
   "tree": "cc", "paths": ["/"], "hostname": "h", "tags": [], "original": "4444444444444444444444444444444444444444444444444444444444444444"}
]}]"#;

#[test]
fn layouts_since_against_bko_store() {
    let d = scratch("since");
    let snaps_file = d.join("snapshots.json");
    std::fs::write(&snaps_file, SNAPS).unwrap();
    let snaps = bko_backup::rustic::parse::snapshots(SNAPS).unwrap();
    let systems = [
        (
            "own",
            r#"{"format": "backotter-system", "layouts_since": "2026-11-20T09:00:00Z"}"#,
        ),
        (
            "own-offset",
            r#"{"format": "backotter-system", "layouts_since": "2026-11-20T10:00:00.7+01:00"}"#,
        ),
        ("none", r#"{"format": "backotter-system", "sequence": 3}"#),
        (
            "junk",
            r#"{"format": "backotter-system", "layouts_since": "soon"}"#,
        ),
        (
            "null",
            r#"{"format": "backotter-system", "layouts_since": null}"#,
        ),
        (
            "other-with",
            r#"{"format": "x", "layouts_since": "2026-11-20T09:00:00Z"}"#,
        ),
        ("other", r#"{"format": "x"}"#),
        ("list", "[1, 2]"),
    ];
    let ids = [
        "1111111111111111111111111111111111111111111111111111111111111111",
        "2222222222222222222222222222222222222222222222222222222222222222",
        "3333333333333333333333333333333333333333333333333333333333333333",
        // A renamed snapshot's first ID: bko-store looks only at IDs.
        "4444444444444444444444444444444444444444444444444444444444444444",
        "none",
    ];
    let mut n = 0;
    for (name, text) in systems {
        let f = d.join(format!("{name}.json"));
        std::fs::write(&f, text).unwrap();
        let sys = parse(text).unwrap();
        for id in ids {
            let (code, out) = store(&[
                "layouts-since",
                snaps_file.to_str().unwrap(),
                f.to_str().unwrap(),
                id,
            ]);
            assert_eq!(code, 0);
            let theirs = Some(out.trim_end().to_string()).filter(|s| !s.is_empty());
            let snap = snaps.iter().find(|s| s.id == id);
            let ours = system::snapshot_since(Some(&sys), snap);
            assert_eq!(ours, theirs, "{name} {id}");
            n += 1;
        }
    }
    // One that says that the time isn't known: bko-store passes that on, and
    // takes no time of its own.
    let f = d.join("unread.json");
    let key = system::SINCE_UNREAD_KEY;
    std::fs::write(
        &f,
        format!(r#"{{"format": "backotter-system", "{key}": true}}"#),
    )
    .unwrap();
    let (code, out) = store(&[
        "layouts-since",
        snaps_file.to_str().unwrap(),
        f.to_str().unwrap(),
        ids[0],
    ]);
    assert_eq!((code, out.trim_end()), (0, "unread"));
    // No system.json at all.
    let (code, out) = store(&["layouts-since", snaps_file.to_str().unwrap(), "-", ids[0]]);
    assert_eq!((code, out.as_str()), (0, ""));
    assert_eq!(system::snapshot_since(None, snaps.first()), None);
    eprintln!("layouts_since: {} cases equal to bko-store's", n + 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// `snapshot_root` of a directory with a mode, times and an extended
/// attribute set, and of `/`, against bko-store's `root-meta`.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn root_meta_against_bko_store() {
    use bko_holt::load::rootmeta::{Real, Sys as _, Ts};
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("root");
    let r = d.join("r");
    std::fs::create_dir(&r).unwrap();
    std::fs::set_permissions(&r, std::fs::Permissions::from_mode(0o1751)).unwrap();
    let xattr = Real
        .set_xattr(&r, "user.bko-test", b"\x00\x01value")
        .is_ok();
    Real.set_times(
        &r,
        Ts {
            sec: 1_700_000_000,
            nsec: 123_456_789,
        },
        Ts {
            sec: 1_600_000_000,
            nsec: 5,
        },
    )
    .unwrap();
    for dir in [r.as_path(), Path::new("/")] {
        let (code, out) = store(&["root-meta", dir.to_str().unwrap()]);
        assert_eq!(code, 0);
        let theirs = parse(&out).unwrap();
        let ours = bko_backup::rootmeta::root_meta(dir).unwrap();
        assert_eq!(ours, theirs, "{}", dir.display());
        eprintln!("root-meta {}: equal ({})", dir.display(), ours.compact());
    }
    let ours = bko_backup::rootmeta::root_meta(&r).unwrap();
    assert_eq!(ours.get_u64("mode"), Some(0o1751));
    assert_eq!(
        ours.get("mtime_ns").and_then(Value::as_i64),
        Some(1_600_000_000_000_000_005)
    );
    if xattr {
        assert_eq!(ours.str_at(&["xattrs", "0", "hex"]), Some("000176616c7565"));
    } else {
        eprintln!("root-meta: {} takes no user xattrs here", d.display());
    }
    let _ = std::fs::remove_dir_all(&d);
}
