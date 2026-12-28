//! The backup store (src/backupstore.rs) against the programs it shares its
//! files with: bko-store (Python, Linux's), which gets the same input and
//! must write the same files and the same scan; rustic-bko, whose repository
//! the scan must list; and bko-rescue, whose own reader must take the scan.
//!
//! Each needs something, and says so (`BKO-HOLT-TEST-SKIPPED`) without it:
//! - bko-store: python3 (and bash), and stick/layer/usr/local/bin/ beside
//!   holt/ or named by `BKO_HOLT_TEST_STICK_BIN`; with `BKO_HOLT_NEED_STICK`
//!   set, as testvm/holt-warm does, a test without them fails;
//! - rustic-bko: `BKO_HOLT_TEST_RUSTIC`, its path;
//! - bko-rescue: `BKO_HOLT_TEST_RESCUE`, the folder of its crate.
//!
//! gate:holt's step `backup-store` (testvm/test2/gate/holt-test.sh) has all
//! of it, and every test here must check something there.

use bko_holt::backupstore::scan::{Disk, FileSystem, Host, Mount, scan};
use bko_holt::backupstore::{Excluded, Machine, Readme, Store, snaps, system};
use bko_holt::json::{Value, parse};
use bko_holt::testutil::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/skip.rs"]
mod skip;
use skip::{NEED_STICK, skip_unless};

/// 2026-12-27T10:02:03Z, what both programs take for now.
const NOW: u64 = 1_798_365_723;

/// The folder bko-store and bko-stick-backup are in.
fn stick_bin() -> Option<PathBuf> {
    let p = std::env::var_os("BKO_HOLT_TEST_STICK_BIN").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../stick/layer/usr/local/bin"),
        PathBuf::from,
    );
    if !p.join("bko-store").is_file() {
        skip_unless(NEED_STICK, &format!("bko-store isn't in {}", p.display()));
        return None;
    }
    if Command::new("python3").arg("-V").output().is_err() {
        skip_unless(NEED_STICK, "python3 isn't here to run bko-store");
        return None;
    }
    Some(p)
}

/// CODE run in Python with bko-store as `mod`, its clock at `NOW`, and ARGS as
/// `args`: its standard output.
fn py(bin: &Path, code: &str, args: &[&str]) -> String {
    let head = "import sys, os, json, importlib.machinery, importlib.util\n\
        sys.dont_write_bytecode = True\n\
        path, now, args = sys.argv[1], int(sys.argv[2]), sys.argv[3:]\n\
        loader = importlib.machinery.SourceFileLoader('bko_store', path)\n\
        mod = importlib.util.module_from_spec(importlib.util.spec_from_loader('bko_store', loader))\n\
        loader.exec_module(mod)\n\
        mod.time.time = lambda: now\n";
    output(
        Command::new("python3")
            .args(["-I", "-c", &format!("{head}{code}\n")])
            .arg(bin.join("bko-store"))
            .arg(NOW.to_string())
            .args(args),
    )
}

/// The `bko-store ARGS` command line's standard output.
fn bko_store(bin: &Path, args: &[&str]) -> String {
    py(bin, "sys.exit(mod.main(args))", args)
}

fn output(c: &mut Command) -> String {
    let o = c.output().unwrap_or_else(|e| panic!("{c:?}: {e}"));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{c:?}: {err}");
    String::from_utf8(o.stdout).unwrap()
}

fn json(text: &str) -> Value {
    parse(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// Every file and folder under TOP: its path, its mode (as a umask of 022
/// leaves it, root's on the stick), its bytes.
fn tree(top: &Path) -> Vec<(String, u32, Vec<u8>)> {
    use std::os::unix::fs::PermissionsExt;
    let mut out = Vec::new();
    let mut todo = vec![top.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let m = std::fs::symlink_metadata(&p).unwrap();
            let bytes = if m.is_dir() {
                todo.push(p.clone());
                Vec::new()
            } else {
                std::fs::read(&p).unwrap()
            };
            let name = p.strip_prefix(top).unwrap().display().to_string();
            out.push((name, m.permissions().mode() & !0o022, bytes));
        }
    }
    out.sort();
    out
}

fn sid(n: u8) -> String {
    format!("{n:x}").repeat(64)
}

/// A `snapshots --json` with every kind of line backups.txt has.
fn snapshots() -> String {
    let row = |n: u8, time: &str, more: &str| {
        format!(
            r#"{{"time":"{time}","program_version":"rustic","tree":"{}","paths":["/"],"id":"{}"{more}}}"#,
            sid(0xf),
            sid(n)
        )
    };
    let a = [
        row(
            3,
            "2026-12-26T23:59:59.999999999Z",
            r#","hostname":"beastie","tags":["bko-unchecked","excluded:/home"]"#,
        ),
        row(
            1,
            "2026-12-20T01:30:00+02:00",
            r#","hostname":"my \t pc","tags":["excluded:/mnt/My\\040Data","mine","partial:12"]"#,
        ),
    ];
    let b = [
        row(
            4,
            "2026-12-26T23:59:59Z",
            r#","hostname":"","tags":["degraded:tank","restore-asks","left-empty:da0p3"]"#,
        ),
        row(
            5,
            "2026-12-27T00:00:00.1-0330",
            r#","label":"bko-raw","tags":["bko-unchecked"]"#,
        ),
        row(
            2,
            "2026-12-26T23:59:59Z",
            &format!(
                r#","hostname":"bü","original":"{}","tags":["excluded:tank/vm"]"#,
                sid(9)
            ),
        ),
        row(6, "2026-12-27T00:00:00Z", r#","hostname":"beastie""#),
    ];
    format!(
        r#"[{{"group_key":{{"hostname":"x"}},"snapshots":[{}]}},{{"group_key":{{}},"snapshots":[{}]}}]"#,
        a.join(","),
        b.join(",")
    )
}

/// File systems that are all mounted already.
struct Mounted(Vec<FileSystem>);

impl Host for Mounted {
    fn file_systems(&mut self) -> Result<Vec<FileSystem>, String> {
        Ok(self.0.clone())
    }
    fn mount_ro(&mut self, _: &FileSystem, _: &Path) -> Result<(), String> {
        Err("not here".into())
    }
    fn unmount(&mut self, _: &Path) -> Result<(), String> {
        Err("not here".into())
    }
    fn mounts(&mut self) -> Result<Vec<Mount>, String> {
        Ok(Vec::new())
    }
}

/// TOP's file system, on one disk, as the scan is told of it.
fn stick(device: &str, top: &Path, read_only: bool) -> FileSystem {
    FileSystem {
        device: device.into(),
        fstype: "ext4".into(),
        label: Some("BKO  BACKUP".into()),
        uuid: Some("5a1e77c0-0000-4000-8000-000000000001".into()),
        mounts: vec![Mount {
            at: top.to_path_buf(),
            read_only: Some(read_only),
        }],
        disk: Disk {
            name: "/dev/sdz".into(),
            model: Some("SanDisk Ultra ".into()),
            serial: Some("4C530001".into()),
            size_bytes: Some(62_008_590_336),
            tran: Some("usb".into()),
        },
    }
}

fn scanned(fs: Vec<FileSystem>) -> Value {
    scan(&mut Mounted(fs), Path::new("/run/bko-store"), false).unwrap()
}

/// bko-store's own scan of the same file systems: what it asks of lsblk and
/// of the kernel's mounts is answered from FS.
fn bko_store_scan(bin: &Path, fs: &[FileSystem]) -> Value {
    let text = |s: &Option<String>| s.clone().unwrap_or_default();
    let mut args = Vec::new();
    for f in fs {
        let d = &f.disk;
        let m = &f.mounts[0];
        args.extend([
            f.device.clone(),
            f.fstype.clone(),
            text(&f.label),
            text(&f.uuid),
            m.at.display().to_string(),
            if m.read_only == Some(true) {
                "ro"
            } else {
                "rw"
            }
            .into(),
            d.name.clone(),
            text(&d.model),
            text(&d.serial),
            d.size_bytes.unwrap().to_string(),
            text(&d.tran),
        ]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    json(&py(
        bin,
        "rows = [args[i:i + 11] for i in range(0, len(args), 11)]\n\
         kids = [dict(name=r[0], kname=r[0], type='part', fstype=r[1], label=r[2], uuid=r[3], mountpoints=[r[4]])\n\
         \x20       for r in rows]\n\
         r = rows[0]\n\
         mod.lsblk = lambda: [dict(name=r[6], kname=r[6], type='disk', fstype=None, model=r[7], serial=r[8],\n\
         \x20                         size=int(r[9]), tran=r[10], mountpoints=[None], children=kids)]\n\
         mod.mountinfo = lambda: [(r[4], [r[5]], []) for r in rows]\n\
         print(json.dumps(mod.scan('/run/bko-store', False)))",
        &args,
    ))
}

#[test]
fn the_same_store_as_bko_store() {
    let Some(bin) = stick_bin() else { return };
    let t = TempDir::new("bkstore-same");
    let (ours, theirs) = (t.path().join("ours"), t.path().join("theirs"));
    let list = t.path().join("snapshots.json");
    std::fs::write(&list, snapshots()).unwrap();
    let list = list.to_str().unwrap();
    let all = snaps::parse(&snapshots()).unwrap();

    // The store, made and opened again, and backups.txt with the machine's
    // name, without one, and for no backup at all.
    std::fs::create_dir(&ours).unwrap();
    std::fs::create_dir_all(theirs.join("backotter")).unwrap();
    let their = |p: &str| theirs.join("backotter").join(p).display().to_string();
    let store = Store::open(&ours, NOW).unwrap();
    Store::open(&ours, NOW + 60).unwrap();
    bko_store(&bin, &["store-init", &their("")]);
    let none = t.path().join("none.json");
    std::fs::write(&none, "[]").unwrap();
    for (id, list, all, host) in [
        ("a", list, &all[..], None),
        ("b", list, &all[..], Some("beastie")),
        ("c", none.to_str().unwrap(), &[][..], Some("")),
    ] {
        let m = store.machine(id).unwrap();
        m.write_backups_txt(all, host).unwrap();
        std::fs::create_dir(their(&format!("machines/{id}"))).unwrap();
        let out = their(&format!("machines/{id}/backups.txt"));
        let mut args = vec!["backups-txt", list, &out];
        if let Some(h) = host {
            args.extend(["--hostname", h]);
        }
        bko_store(&bin, &args);
    }
    let (a, b) = (tree(&ours), tree(&theirs));
    let names: Vec<&str> = a.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "backotter",
            "backotter/README.txt",
            "backotter/machines",
            "backotter/machines/a",
            "backotter/machines/a/backups.txt",
            "backotter/machines/b",
            "backotter/machines/b/backups.txt",
            "backotter/machines/c",
            "backotter/machines/c/backups.txt",
            "backotter/store.json",
        ]
    );
    for (x, y) in a.iter().zip(&b) {
        let show = |v: &(String, u32, Vec<u8>)| {
            format!("{} {:o}\n{}", v.0, v.1, String::from_utf8_lossy(&v.2))
        };
        assert_eq!(show(x), show(y));
    }
    assert_eq!(a, b);
    assert!(String::from_utf8_lossy(&a[4].2).lines().count() == 9 + 5);

    // What a run asks of the snapshots.
    let id = |s: Option<&snaps::Snapshot>| s.map(|s| s.id.clone()).unwrap_or_default();
    assert_eq!(
        id(snaps::newest_checked(&all)),
        bko_store(&bin, &["checked", list]).trim()
    );
    for n in [1, 9] {
        let theirs = bko_store(&bin, &["renamed", list, &sid(n)]);
        assert_eq!(id(snaps::renamed(&all, &sid(n))), theirs.trim());
    }
    for t in [
        "excluded:/home",
        "excluded:tank/vm",
        "left-empty:x",
        "partial:1",
        "degraded:x",
        "restore-asks",
        "restore-refused",
        "bko-unchecked",
    ] {
        let theirs = py(&bin, "print(mod.not_whole(args[0]))", &[t]);
        assert_eq!(snaps::not_whole(t), theirs.trim() == "True", "{t}");
    }
}

#[test]
#[allow(clippy::too_many_lines, reason = "one run, step after step")]
fn the_same_system_json_as_bko_store() {
    let Some(bin) = stick_bin() else { return };
    let t = TempDir::new("bkstore-system");
    let at = |n: &str| t.path().join(n).display().to_string();
    let dump = r#"{"format":"bko-holt","schema":1,"host":{"hostname":"bü"},"sizes":[1,2.5,-3,null],
        "keyboard":{"canonical":{"layout":"de"}},"time":{"zone":"Europe/Berlin"}}"#;
    std::fs::write(at("dump"), dump).unwrap();
    std::fs::write(
        at("os-release"),
        "NAME=FreeBSD\nVERSION_ID=\"15.1\"\nID=freebsd\nPRETTY_NAME=\"FreeBSD 15.1-RELEASE\"\n",
    )
    .unwrap();
    std::fs::write(at("list"), snapshots()).unwrap();
    let all = snaps::parse(&snapshots()).unwrap();

    let s = system::System {
        folder: "root-5f3a",
        hostname: Some("bü"),
        os_id: Some("freebsd"),
        os_version: Some("15.1"),
        os_name: Some("FreeBSD 15.1-RELEASE"),
        kernel: Some("15.1-RELEASE-p8"),
        boot_mode: Some("uefi"),
        repo_url: "/mnt/x/repo",
        repo_id: Some("abcdef0123"),
        sequence: 3,
        used: None,
        left_out: Vec::new(),
        layouts_since: Some("2026-12-01T01:00:00+01:00"),
        written: NOW,
        written_by: "bko-stick-backup (dev)",
    };
    let ours = system::system_json(&s, json(dump)).unwrap();
    bko_store(
        &bin,
        &[
            "system-json",
            "--dump",
            &at("dump"),
            "--install-id",
            s.folder,
            "--out",
            &at("full"),
            "--hostname",
            "bü",
            "--os-release",
            &at("os-release"),
            "--kernel",
            "15.1-RELEASE-p8",
            "--boot-mode",
            "uefi",
            "--repo-url",
            s.repo_url,
            "--repo-id",
            "abcdef0123",
            "--sequence",
            "3",
            "--layouts-since",
            "2026-12-01T01:00:00+01:00",
            "--written-by",
            s.written_by,
        ],
    );
    // The same JSON, its keys in the same order; printed otherwise.
    assert_eq!(
        json(&ours),
        json(&std::fs::read_to_string(at("full")).unwrap())
    );

    let bare = system::System {
        folder: s.folder,
        repo_url: "/r",
        sequence: 1,
        written: NOW,
        written_by: "x",
        ..system::System::default()
    };
    let plain = r#"{"format":"bko-holt"}"#;
    std::fs::write(at("plain"), plain).unwrap();
    bko_store(
        &bin,
        &[
            "system-json",
            "--dump",
            &at("plain"),
            "--install-id",
            s.folder,
            "--out",
            &at("bare"),
            "--repo-url",
            "/r",
            "--written-by",
            "x",
        ],
    );
    assert_eq!(
        json(&system::system_json(&bare, json(plain)).unwrap()),
        json(&std::fs::read_to_string(at("bare")).unwrap())
    );

    for folder in [
        "root-5f3a",
        "x",
        "root-0B7E3C52-8d1f-4a6e-9c3b-2f5d7a1e4b90",
        "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90",
        "root-13792561489023409876",
    ] {
        assert_eq!(
            system::system_id(folder),
            bko_store(&bin, &["system-id", folder]).trim()
        );
    }
    for (doc, id) in [
        (at("full"), sid(6)),
        (at("bare"), sid(1)),
        (at("plain"), sid(1)),
        (at("bare"), sid(8)),
    ] {
        let previous = json(&std::fs::read_to_string(&doc).unwrap());
        assert_eq!(
            system::layouts_since(&all, Some(&previous), &id).unwrap_or_default(),
            bko_store(&bin, &["layouts-since", &at("list"), &doc, &id]).trim(),
            "{doc}"
        );
    }
}

#[test]
fn excluded_txt_and_the_tags_as_bko_stick_backup_writes_them() {
    let Some(bin) = stick_bin() else { return };
    if Command::new("bash").arg("--version").output().is_err() {
        skip_unless(
            NEED_STICK,
            "bash isn't here to run bko-stick-backup's lines",
        );
        return;
    }
    let script = std::fs::read_to_string(bin.join("bko-stick-backup")).unwrap();
    // Its own lines: tag_name, and the one that writes excluded.txt.
    let from = script.find("\ntag_name() {").expect("tag_name");
    let tag_name = &script[from..from + script[from..].find("\n}\n").unwrap() + 3];
    let line = script
        .lines()
        .find(|l| l.contains(r#">"$MDIR/excluded.txt""#))
        .expect("the line that writes excluded.txt");
    let t = TempDir::new("bkstore-excluded");
    let left = [
        Excluded::new("/home", 6_442_450_944).unwrap(),
        Excluded::new("/mnt/My Data, \\old", 0).unwrap(),
    ];
    let said = output(
        Command::new("bash")
            .arg("-c")
            .arg(format!(
                "{tag_name}\ndeclare -A CAND; EXCL=()\n\
                 while [[ $# -gt 0 ]]; do EXCL+=(\"$1\"); CAND[$1]=$2; shift 2; done\n\
                 {line}\nfor p in \"${{EXCL[@]}}\"; do echo \"excluded:$(tag_name \"$p\")\"; done"
            ))
            .arg("bash")
            .args(
                left.iter()
                    .flat_map(|e| [e.path().to_string(), e.bytes().to_string()]),
            )
            .env("MDIR", t.path()),
    );
    let tags: Vec<String> = left.iter().map(Excluded::tag).collect();
    assert_eq!(said.lines().collect::<Vec<_>>(), tags);

    let m = Store::open(t.path(), NOW).unwrap().machine("x").unwrap();
    let list = format!(
        r#"[{{"time":"2026-12-27T00:00:00Z","tree":"t","id":"{}","tags":[{}]}}]"#,
        sid(6),
        tags.iter()
            .map(|t| Value::from(t.as_str()).compact())
            .collect::<Vec<_>>()
            .join(",")
    );
    let all = snaps::parse(&list).unwrap();
    let readme = Readme {
        excluded: &left,
        ..Readme::default()
    };
    m.record_checked(&all, &sid(6), &readme).unwrap();
    let bytes = |p: PathBuf| std::fs::read(p).unwrap();
    assert_eq!(
        bytes(m.path().join("excluded.txt")),
        bytes(t.path().join("excluded.txt"))
    );
    // And read back from the other's.
    std::fs::copy(t.path().join("excluded.txt"), m.path().join("excluded.txt")).unwrap();
    assert_eq!(m.excluded().unwrap(), left);
}

/// A machine with a repository's config file, but no repository.
fn machine(s: &Store, id: &str) -> Machine {
    let m = s.machine(id).unwrap();
    std::fs::create_dir(m.repo_path()).unwrap();
    std::fs::write(m.repo_path().join("config"), b"x").unwrap();
    m
}

#[test]
fn the_same_scan_as_bko_store() {
    let Some(bin) = stick_bin() else { return };
    let t = TempDir::new("bkstore-scans");
    let all = snaps::parse(&snapshots()).unwrap();
    let one = t.path().join("one");
    std::fs::create_dir(&one).unwrap();
    let s = Store::open(&one, NOW).unwrap();
    // A finished machine, whose README.txt bko-store reads as its own.
    let m = machine(&s, "root-5f3a");
    let readme = Readme {
        hostname: Some("beastie"),
        os: "FreeBSD 15.1-RELEASE",
        stamp: "20261227-000000",
        ..Readme::default()
    };
    m.record_checked(&all, &sid(6), &readme).unwrap();
    let said = py(
        &bin,
        "print(mod.readme_checked(args[0])[1])",
        &[m.path().join("README.txt").to_str().unwrap()],
    );
    assert_eq!(said.trim(), sid(6));
    // One that has made no backup, one whose first isn't checked, and
    // folders that are no machine.
    machine(&s, "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90");
    machine(&s, "first")
        .write_backups_txt(&all[2..3], None)
        .unwrap();
    s.machine("no-repository").unwrap();
    std::fs::create_dir_all(s.path().join("machines/a b/repo")).unwrap();
    std::fs::write(s.path().join("machines/a b/repo/config"), b"x").unwrap();
    // Files no program wrote so.
    for (i, (readme, backups)) in [
        ("Machine:x\n", "bko2612270000 checked a 1\r\nbko2612270001\tchecked b 2 partial:1\u{b}bko2612270002  odd  -  3"),
        ("Machine: no hostname, \u{202e}FreeBSD\t15\r\nMachine: y, z", "bko2602300000 checked a 1\nbko9912312359 checked c\u{a0}d 1\n # x\n#bko2612270000 checked a 1"),
        ("no such line", "bko261227000 checked a 1\nbko2612272400 checked a 1\nxbko2612270000 checked a 1\n"),
        ("Machine: \nMachine: y, z", "bko6812270000 checked a 1 excluded:/x mine\nbko6912270000 unchecked - 1"),
        ("Machine: , , x", ""),
    ]
    .iter()
    .enumerate()
    {
        let m = machine(&s, &format!("odd-{i}"));
        std::fs::write(m.path().join("README.txt"), readme).unwrap();
        std::fs::write(m.path().join("backups.txt"), backups).unwrap();
    }
    // A store with no machine, a file system with no store, and one that is
    // mounted for writing.
    let (two, three, four) = (
        t.path().join("two"),
        t.path().join("three"),
        t.path().join("four"),
    );
    for d in [&two, &three, &four] {
        std::fs::create_dir(d).unwrap();
    }
    Store::open(&two, NOW).unwrap();
    machine(&Store::open(&four, NOW).unwrap(), "x");
    let fs = vec![
        stick("/dev/sdz4", &one, true),
        stick("/dev/sdz5", &two, true),
        stick("/dev/sdz6", &three, true),
        stick("/dev/sdz7", &four, false),
    ];
    let theirs = bko_store_scan(&bin, &fs);
    let ours = scanned(fs);
    assert_eq!(ours.arr_at(&["stores"]).len(), 3);
    assert_eq!(
        ours.at(&["stores", "0", "machines"])
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        8
    );
    // (Machine by machine first: a shorter message.)
    let machines = |v: &Value| v.arr_at(&["stores", "0", "machines"]).to_vec();
    for (a, b) in machines(&ours).iter().zip(&machines(&theirs)) {
        assert_eq!(a.compact(), b.compact());
    }
    assert_eq!(ours.compact(), theirs.compact());
}

/// rustic-bko ARGS on the repository at REPO: its standard output.
fn rustic(exe: &Path, t: &Path, repo: &Path, args: &[&str]) -> String {
    output(
        Command::new(exe)
            .arg("-P")
            .arg(t.join("profile.toml"))
            .arg("-r")
            .arg(repo)
            .arg("--password-file")
            .arg(t.join("password"))
            .args(["--no-progress", "--no-cache"])
            .args(args)
            .env("HOME", t),
    )
}

#[test]
#[allow(clippy::too_many_lines, reason = "one run, step after step")]
fn a_real_repository_from_backup_to_scan() {
    let Some(exe) = std::env::var_os("BKO_HOLT_TEST_RUSTIC").map(PathBuf::from) else {
        skip::skip("BKO_HOLT_TEST_RUSTIC names no rustic-bko");
        return;
    };
    let t = TempDir::new("bkstore-rustic");
    let t = t.path();
    for (n, b) in [
        ("profile.toml", ""),
        ("password", "correct horse"),
        ("dump", r#"{"format":"bko-holt"}"#),
    ] {
        std::fs::write(t.join(n), b).unwrap();
    }
    let (top, src) = (t.join("stick"), t.join("src"));
    std::fs::create_dir(&top).unwrap();
    std::fs::create_dir(&src).unwrap();
    std::fs::write(src.join("file"), b"hello\n").unwrap();
    let store = Store::open(&top, NOW).unwrap();
    let m = store.machine("root-5f3a").unwrap();
    let run = |args: &[&str]| rustic(&exe, t, &m.repo_path(), args);
    run(&["init"]);
    assert!(m.has_repo().unwrap());
    let list = || snaps::parse(&run(&["snapshots", "--json"])).unwrap();
    let scan = || scanned(vec![stick("/dev/sdz4", &top, true)]);
    let info = |k: &str| {
        scan()
            .at(&["stores", "0", "machines", "0", k])
            .cloned()
            .unwrap()
    };
    assert!(info("backups").is_null(), "made, no backup yet");

    let mut seen = 0;
    for n in 1..=2u64 {
        let s = system::System {
            folder: m.id(),
            repo_url: "/r",
            sequence: n,
            written: NOW,
            written_by: "test",
            ..system::System::default()
        };
        let sys = system::system_json(&s, json(r#"{"format":"bko-holt"}"#)).unwrap();
        let file = t.join("system.json");
        std::fs::write(&file, &sys).unwrap();
        let add = format!("/.bko-holt/system.json={}", file.display());
        let before: Vec<String> = list().into_iter().map(|s| s.id).collect();
        run(&[
            "backup",
            "--as-path",
            "/",
            "--host",
            "beastie",
            "--tag",
            snaps::UNCHECKED,
            "--add-file",
            &add,
            src.to_str().unwrap(),
        ]);
        let all = list();
        let new = all.iter().find(|s| !before.contains(&s.id)).unwrap();
        let first = new.id.clone();
        m.record_unchecked(&all, &first, Some("beastie")).unwrap();
        assert_eq!(
            (info("backups").as_u64(), info("checked").as_u64()),
            (Some(n), Some(seen))
        );
        assert_eq!(
            info("finished").as_bool(),
            Some(n > 1),
            "README.txt only once one is checked"
        );
        assert_eq!(
            run(&["dump", &format!("{first}:/.bko-holt/system.json")]),
            sys
        );

        run(&["tag", "--remove", snaps::UNCHECKED, &first]);
        let all = list();
        let readme = Readme {
            hostname: Some("beastie"),
            os: "FreeBSD 15.1-RELEASE",
            stamp: "20261227-000000",
            ..Readme::default()
        };
        let now = m.record_checked(&all, &first, &readme).unwrap();
        assert_ne!(now, first, "a tag change saves it anew");
        seen += 1;
        assert_eq!(
            (info("backups").as_u64(), info("checked").as_u64()),
            (Some(n), Some(seen))
        );
    }
    assert_eq!(info("hostname").as_str(), Some("beastie"));
    assert_eq!(info("os").as_str(), Some("FreeBSD 15.1-RELEASE"));
    // The repository the scan names opens, as bko-rescue opens it.
    let repo = info("repo");
    let l = rustic(
        &exe,
        t,
        Path::new(repo.as_str().unwrap()),
        &["snapshots", "--json"],
    );
    assert_eq!(snaps::parse(&l).unwrap().len(), 2);

    // The same by the command, and by bko-store.
    let bin = Path::new(env!("CARGO_BIN_EXE_bko-holt"));
    let fs = t.join("fs.json");
    std::fs::write(&fs, format!(r#"[{{"device":"/dev/da0s4","fstype":"ufs","top":"{}","read_only":true,"disk":{{"name":"/dev/da0"}}}}]"#, top.display())).unwrap();
    let said = output(
        Command::new(bin)
            .args(["store", "scan", "--json", "--file-systems"])
            .arg(&fs),
    );
    assert_eq!(
        json(&said).at(&["stores", "0", "machines"]),
        scan().at(&["stores", "0", "machines"])
    );
    let snapshots = t.join("snapshots.json");
    std::fs::write(&snapshots, run(&["snapshots", "--json"])).unwrap();
    let written = std::fs::read(m.path().join("backups.txt")).unwrap();
    std::fs::remove_file(m.path().join("backups.txt")).unwrap();
    output(
        Command::new(bin)
            .args(["store", "record"])
            .arg(&top)
            .arg(m.id())
            .arg(&snapshots)
            .args(["--hostname", "beastie"]),
    );
    assert_eq!(
        std::fs::read(m.path().join("backups.txt")).unwrap(),
        written
    );
    if let Some(sticks) = stick_bin() {
        let fs = vec![stick("/dev/sdz4", &top, true)];
        assert_eq!(scan().compact(), bko_store_scan(&sticks, &fs).compact());
    }
}

/// A program of bko-rescue's crate: the document it is given, read by
/// bko-rescue's own reader (rescue/src/app/scan.rs).
const READER: &str = r#"
use bko_rescue::app::scan;
fn main() {
    let text = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let v = bko_rescue::json::parse(text.trim()).unwrap();
    for s in scan::read(&v).unwrap() {
        println!("store {} {} {:?} {}", s.device, s.top, s.fstype, s.read_only);
        println!("row {}", s.row());
        for m in s.machines {
            println!("machine {} {:?} {:?} {:?} {:?} {} {} {}", m.id, m.os, m.backups, m.checked, m.newest, m.old, m.finished, m.repo);
        }
    }
    for k in scan::skipped(&v) {
        println!("skipped {} {:?}", k.device, k.why);
    }
}
"#;

#[test]
fn bko_rescue_reads_the_scan() {
    let Some(rescue) = std::env::var_os("BKO_HOLT_TEST_RESCUE").map(PathBuf::from) else {
        skip::skip("BKO_HOLT_TEST_RESCUE names no folder of bko-rescue's crate");
        return;
    };
    let rescue = std::fs::canonicalize(&rescue)
        .unwrap_or_else(|e| panic!("BKO_HOLT_TEST_RESCUE, {}: {e}", rescue.display()));
    let t = TempDir::new("bkstore-rescue");
    let (crate_dir, top) = (t.path().join("reader"), t.path().join("top"));
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    std::fs::create_dir(&top).unwrap();
    std::fs::write(crate_dir.join("src/main.rs"), READER).unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"reader\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
             [dependencies]\nbko-rescue = {{ path = {:?} }}\n[workspace]\n",
            rescue.to_str().unwrap()
        ),
    )
    .unwrap();

    let all = snaps::parse(&snapshots()).unwrap();
    let s = Store::open(&top, NOW).unwrap();
    let m = machine(&s, "root-5f3a");
    let readme = Readme {
        hostname: Some("beastie"),
        os: "FreeBSD 15.1-RELEASE",
        ..Readme::default()
    };
    m.record_checked(&all, &sid(6), &readme).unwrap();
    machine(&s, "new");
    // One that isn't mounted: with mounting on, it is skipped, and says why.
    let mut gone = stick("/dev/sdz5", &top, true);
    gone.mounts.clear();
    let fs = vec![stick("/dev/sdz4", &top, true), gone];
    let v = scan(&mut Mounted(fs), &t.path().join("run"), true).unwrap();
    std::fs::write(t.path().join("scan.json"), v.pretty()).unwrap();

    let said = output(
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args(["run", "--quiet", "--offline", "--manifest-path"])
            .arg(crate_dir.join("Cargo.toml"))
            .arg("--")
            .arg(t.path().join("scan.json"))
            .env(
                "CARGO_TARGET_DIR",
                concat!(env!("CARGO_TARGET_TMPDIR"), "/rescue-reader"),
            ),
    );
    let top = top.display();
    assert_eq!(
        said,
        format!(
            "store /dev/sdz4 {top} Some(\"ext4\") true\n\
             row SanDisk Ultra, 62.0 GB: backups of new and beastie\n\
             machine new None None None None false false {top}/backotter/machines/new/repo\n\
             machine root-5f3a Some(\"FreeBSD 15.1-RELEASE\") Some(5) Some(1) Some(\"2026-12-27T00:00:00Z\") false true {top}/backotter/machines/root-5f3a/repo\n\
             skipped /dev/sdz5 Some(\"not here\")\n"
        )
    );
}
