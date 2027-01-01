//! `bko-backup prune` and a full backup drive (`docs/design/bko-backup.md`,
//! "CLI" and Run steps 9 and 14), over a test `Host` as
//! `tests/forget_whole.rs`'s with the real rustic-bko and bko-holt, named
//! by `BKO_BACKUP_TEST_RUSTIC` and `BKO_BACKUP_TEST_HOLT`; without them
//! the tests say so and pass.  No root needed: the full drive is a small
//! tmpfs in a user and mount namespace of the test's own (none to be had:
//! said, and passed over).

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::struct_excessive_bools,
    reason = "one command after another, as a person gives them; short-lived values"
)]

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::decide::{Verdict, verdict};
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start, TargetRoom, forget, owed};
use bko_backup::rustic::{
    AddFile, Backup, Cache, Dumped, ReadData, Repo, Rustic, Snapshot, TagChange, UNCHECKED,
};
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;

mod restserver;

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID_A: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const HOST: &str = "host-1";
const DAY: i64 = 86_400;
const MIB: usize = 1 << 20;

static STOP: AtomicBool = AtomicBool::new(false);

fn tool(var: &str) -> Option<PathBuf> {
    let p = std::env::var_os(var).map(PathBuf::from);
    if p.is_none() {
        eprintln!("{var} is not set: nothing tested");
    }
    p
}

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

fn private_dir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn private(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap())
}

fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()[3]
        })
        .collect()
}

struct Test {
    paths: Paths,
    drive: PathBuf,
    repo: PathBuf,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    /// Another run holds the lock.
    locked: bool,
    /// The drive is the target (`mount_target`), not a REST server.
    mounted: bool,
    /// At each sync of the drive: its snapshots, its packs.
    synced: RefCell<Vec<(usize, usize)>>,
    /// The bundle's programs replaced once the command has checked them (at
    /// `mount_target`, which is right after).
    replace: bool,
    /// Who is at work on the system.
    busy: Vec<String>,
    /// The upgrade ends while the run asks who is at work.
    mend: bool,
}

/// Both programs of the bundle replaced, its sums not yet: by a rename, as
/// dpkg, rpm and setup do it (the earlier files are gone), with ones that
/// only fail.
fn half_upgraded(bundle: &Path) {
    for n in [run::bundle::RUSTIC, run::bundle::HOLT] {
        std::fs::copy(bundle.join(n), bundle.join(format!("{n}.was"))).unwrap();
        let new = bundle.join(format!("{n}.new"));
        write(&new, b"#!/bin/sh\necho the new one ran >&2\nexit 99\n");
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&new, bundle.join(n)).unwrap();
    }
}

/// The bundle whole again.
fn mended(bundle: &Path) {
    for n in [run::bundle::RUSTIC, run::bundle::HOLT] {
        std::fs::rename(bundle.join(format!("{n}.was")), bundle.join(n)).unwrap();
    }
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        if self.locked {
            return Err(Stop::new(Exit::Deferred, "busy", "another run"));
        }
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        Some(&STOP)
    }

    fn now(&self) -> i64 {
        now()
    }

    fn mount_target(
        &mut self,
        uuid: &str,
        _dry: bool,
        _say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        assert_eq!(uuid, UUID);
        self.mounted = true;
        if std::mem::take(&mut self.replace) {
            half_upgraded(&self.paths.bundle);
        }
        Ok(Some(self.drive.clone()))
    }

    fn pin(&mut self, _m: &Machine) -> Result<PathBuf, String> {
        Ok(self.repo.clone())
    }

    fn busy(&mut self) -> Vec<String> {
        if std::mem::take(&mut self.mend) {
            mended(&self.paths.bundle);
        }
        self.busy.clone()
    }

    fn hold_awake(&mut self, _say: &mut dyn FnMut(&str)) {}

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        if let Some(dir) = &req.luks.dir {
            std::fs::write(Path::new(dir).join("luks-vdb1.img"), &self.header).unwrap();
        }
        let mut v = bko_holt::json::parse(&self.layout).unwrap();
        let entry = bko_holt::json::parse(&format!(
            r#"{{"device": "/dev/vdb1", "file": "luks-vdb1.img", "bytes": {}, "sha256": "{}"}}"#,
            self.header.len(),
            bko_holt::bytes::sha256_hex(&self.header)
        ))
        .unwrap();
        if let Value::Obj(top) = &mut v {
            if let Some((_, Value::Obj(storage))) = top.iter_mut().find(|(k, _)| k == "storage") {
                storage.retain(|(k, _)| k != "luks_headers");
                storage.push(("luks_headers".into(), Value::Arr(vec![entry])));
            }
        }
        Ok(v.compact())
    }

    fn special(&self) -> bko_backup::special::Live {
        bko_backup::special::Live::default()
    }

    fn others(&mut self, _layout: &Value, _setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        Ok(Vec::new())
    }

    fn root_meta(&self) -> Result<Value, String> {
        bko_backup::rootmeta::root_meta(&self.tree)
    }

    fn build_tree(&mut self, _plan: &Plan, _say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
        Ok(self.tree.clone())
    }

    fn release_tree(&mut self) -> Vec<String> {
        Vec::new()
    }

    fn sync_target(&self) -> Option<String> {
        let n = |dir| files(&self.repo.join(dir)).len();
        self.synced.borrow_mut().push((n("snapshots"), n("data")));
        None
    }

    fn target_room(&self) -> Option<TargetRoom> {
        if !self.mounted {
            return None;
        }
        let (size, free, _) = bko_holt::sys::Sys::host().statvfs(&self.drive.to_string_lossy())?;
        Some(TargetRoom { size, free })
    }

    fn host_facts(&self) -> Value {
        // (As the dump says it.)
        bko_holt::json::parse(&self.layout).unwrap()
    }

    fn listing(&mut self, from: &str) -> Result<bko_backup::snap::listing::Listing, String> {
        bko_backup::snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            bko_backup::snap::listing::LISTING_MAX,
        )
    }
}

/// A machine in TP set up to back up to DRIVE, with a small tree; None
/// without the tools.
fn machine(tp: &Path, drive: &Path) -> Option<Test> {
    let (rustic_bko, holt) = (
        tool("BKO_BACKUP_TEST_RUSTIC")?,
        tool("BKO_BACKUP_TEST_HOLT")?,
    );
    let paths = Paths {
        state: tp.join("state"),
        logs: tp.join("logs"),
        bundle: tp.join("bundle"),
        cache: tp.join("cache/rustic"),
        work: tp.join("run/work"),
        pin: tp.join("run/machine"),
        hooks_pending: tp.join("run/backotter/hooks-pending"),
    };
    private_dir(&tp.join("run"));
    std::fs::create_dir_all(&paths.bundle).unwrap();
    let mut sums = String::new();
    for (from, name) in [
        (&rustic_bko, run::bundle::RUSTIC),
        (&holt, run::bundle::HOLT),
    ] {
        let to = paths.bundle.join(name);
        std::fs::copy(from, &to).unwrap();
        let b = std::fs::read(&to).unwrap();
        sums = format!(
            "{sums}{}  linux-amd64/{name}\n",
            bko_holt::bytes::sha256_hex(&b)
        );
    }
    write(&paths.bundle.join(run::bundle::SUMS), sums.as_bytes());
    std::fs::create_dir_all(drive).unwrap();
    let store = Store::open(drive, "2026-12-16T00:00:00Z").unwrap();
    let m = store.machine(&InstallId::parse(ID_A).unwrap()).unwrap();
    let repo = m.path().join("repo");
    private_dir(&paths.state);
    private(&paths.state.join("password"), PW.as_bytes());
    private(
        &paths.state.join("install-id"),
        format!("{ID_A}\n").as_bytes(),
    );
    let layout = std::fs::read_to_string(format!(
        "{}/../holt/tests/corpus/debian13-4kn/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let t = Test {
        drive: drive.to_path_buf(),
        repo,
        layout,
        header: {
            let mut h = b"LUKS\xba\xbe\x00\x02".to_vec();
            h.extend(noise(7, 16384 - 8));
            h
        },
        tree: tp.join("tree"),
        paths,
        locked: false,
        mounted: false,
        synced: RefCell::default(),
        replace: false,
        busy: Vec::new(),
        mend: false,
    };
    private_dir(&t.paths.work);
    rustic(&t).init().unwrap();
    configure(&t, "");
    write(&t.tree.join("etc/hostname"), b"debian13\n");
    write(&t.tree.join("srv/data/a"), &noise(1, 300_000));
    write(
        &t.tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"),
        &noise(6, 4096),
    );
    Some(t)
}

/// config.json, its target the drive, with MORE (`, "key": value`) in it.
fn configure(t: &Test, more: &str) {
    target(
        t,
        &format!(r#"{{"kind": "local", "uuid": "{UUID}"}}"#),
        more,
    );
}

fn target(t: &Test, target: &str, more: &str) {
    let repo_id = rustic(t).cat_config().unwrap().id;
    private(
        &t.paths.state.join("config.json"),
        format!(
            r#"{{"format": "bko-backup-config", "schema": 1, "target": {target},
                "repository_id": "{repo_id}", "disks": ["QM00001"], "asked_all": true{more}}}"#
        )
        .as_bytes(),
    );
}

/// A keep policy that keeps the newest day's alone.
const KEEP_1: &str = r#", "keep": {"daily": 1, "weekly": 0, "monthly": 0, "prune_days": 7}"#;

fn rustic(t: &Test) -> Rustic {
    Rustic::new(
        t.paths.rustic(),
        &t.paths.work.join("t"),
        t.paths.state.join("password"),
        Repo::local(&t.repo).unwrap(),
        Cache::None,
    )
    .unwrap()
}

/// A run: its outcome and its run.log.
fn run(t: &mut Test) -> (Result<usize, Stop>, String) {
    let mut rep = Report::default();
    let done = run::run(
        t,
        &Options {
            dry_run: false,
            no_stick: true,
        },
        &mut rep,
    );
    eprintln!(
        "== run: {:?}",
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    let log = rep
        .log
        .as_ref()
        .map(|d| std::fs::read_to_string(d.join("run.log")).unwrap_or_default())
        .unwrap_or_default();
    (done, log)
}

/// A run that must pass.
fn passes(t: &mut Test) -> String {
    let (d, log) = run(t);
    assert_eq!(run::decide::exit_of(&d), Exit::Checked, "{d:?}\n{log}");
    log
}

/// `bko-backup prune`: its outcome and what it said.
fn prune(t: &mut Test, dry: bool) -> (Result<(), Stop>, String) {
    let p = t.paths.logs.join("prune.log");
    std::fs::create_dir_all(&t.paths.logs).unwrap();
    let mut rep = Report::default();
    rep.log_to(std::fs::File::create(&p).unwrap(), t.paths.logs.clone());
    t.synced.borrow_mut().clear();
    let done = run::prune::prune(t, dry, &mut rep);
    eprintln!(
        "== prune dry={dry}: {:?}",
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    (done, std::fs::read_to_string(&p).unwrap())
}

/// A prune that must pass; what it said.
fn prunes(t: &mut Test) -> String {
    let (d, said) = prune(t, false);
    assert!(d.is_ok(), "{d:?}\n{said}");
    said
}

/// A prune that must stop with EXIT and leave the drive as it is; why.
fn holds_off(t: &mut Test, exit: Exit) -> String {
    let before = files(&t.repo);
    let (d, said) = prune(t, false);
    let e = d.expect_err(&said);
    assert_eq!(e.exit, exit, "{}\n{said}", e.text);
    assert_eq!(files(&t.repo), before, "nothing gone, nothing written");
    e.text
}

/// A run on a drive or server with no room: one line, the cause and the
/// way out in it.
fn full(t: &mut Test, what: &str) {
    let (d, log) = run(t);
    let e = d.expect_err(&log);
    assert_eq!((e.exit, e.code), (Exit::Failed, "target_full"), "{log}");
    assert!(
        e.text.starts_with(what)
            && e.text.contains("nothing saved")
            && e.text.contains("`bko-backup prune`")
            && e.text.contains("state/config.json")
            && !e.text.contains('\n'),
        "{}",
        e.text
    );
}

/// The files under DIR (from it) and their sizes.
fn files(dir: &Path) -> BTreeMap<PathBuf, u64> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else {
                out.insert(e.path().strip_prefix(dir).unwrap().to_path_buf(), m.len());
            }
        }
    }
    out
}

fn snapshots(t: &Test) -> Vec<Snapshot> {
    rustic(t).snapshots().unwrap()
}

fn ids(snaps: &[Snapshot]) -> BTreeSet<String> {
    snaps.iter().map(|s| s.id.clone()).collect()
}

/// Every snapshot read back whole.
fn all_whole(t: &Test) {
    let all: Vec<String> = ids(&snapshots(t)).into_iter().collect();
    assert!(!all.is_empty());
    let c = rustic(t).check(&all, ReadData::All).unwrap();
    assert_eq!(verdict(&c), Verdict::Passed);
}

/// The first run, and its system.json, which `old`'s snapshots carry.
fn first_run(t: &mut Test) {
    passes(t);
    let s = snapshots(t);
    let doc = rustic(t).dump(&s[0].id, run::SYSTEM_JSON_AT, 1 << 24);
    let Ok(Dumped::Bytes(b)) = doc else {
        panic!("{doc:?}");
    };
    write(&t.tree.with_file_name("system.json"), &b);
}

/// A snapshot of HOST's saved DAYS ago as a run saves one, tagged TAGS and
/// `bko-unchecked` (taken off when CHECKED), of a file of its own of SIZE
/// bytes: its ID now.
fn old(t: &Test, days: i64, size: usize, host: &str, tags: &[&str], checked: bool) -> String {
    let r = rustic(t);
    let tree = t.tree.with_file_name("past");
    let _ = std::fs::remove_dir_all(&tree);
    let seed = u64::try_from(days).unwrap() * 1000 + u64::try_from(size % 997).unwrap();
    write(&tree.join(format!("srv/{days}-{size}")), &noise(seed, size));
    let b = Backup {
        tree,
        host: host.into(),
        tags: tags.iter().map(ToString::to_string).collect(),
        globs: Vec::new(),
        add_files: vec![AddFile {
            at: run::SYSTEM_JSON_AT.into(),
            file: t.tree.with_file_name("system.json"),
        }],
    };
    let time = bko_holt::report::rfc3339(u64::try_from(now() - days * DAY).unwrap());
    let mut args = b.args().unwrap();
    args.insert(1, format!("--time={} {}+0000", &time[..10], &time[11..19]));
    let out = Command::new(r.exe())
        .args(r.argv(&args).unwrap())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUSTIC_REPOSITORY", &t.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v = bko_holt::json::parse(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    let id = bko_backup::rustic::parse::snapshot(&v).unwrap().id;
    if checked {
        r.tag(&id, &TagChange::Remove(vec![UNCHECKED.into()]))
            .unwrap()
            .id
    } else {
        id
    }
}

/// This tool's own snapshot, checked.
fn own(t: &Test, days: i64, size: usize) -> String {
    old(t, days, size, HOST, &["bko-backup"], true)
}

/// A drive of its own size: a tmpfs in the user and mount namespace of a
/// process that waits for its standard input to end, reached through
/// that process's root.
struct SmallDrive {
    at: PathBuf,
    holder: Child,
}

impl SmallDrive {
    /// SIZE MiB, mounted at DIR in its namespace; None (said) where no
    /// such namespace is to be had.
    fn new(dir: &Path, size: usize) -> Option<Self> {
        std::fs::create_dir_all(dir).unwrap();
        let mut holder = Command::new("unshare")
            .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
            .arg("mount -t tmpfs -o size=$1m,mode=755 tmpfs \"$2\" && echo ready && exec cat")
            .arg("sh")
            .arg(size.to_string())
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut line = String::new();
        let _ = BufReader::new(holder.stdout.take()?).read_line(&mut line);
        if line.trim() != "ready" {
            let _ = holder.wait();
            eprintln!("no user namespace with a tmpfs to be had here: no full drive tested");
            return None;
        }
        let at = PathBuf::from(format!("/proc/{}/root{}", holder.id(), dir.display()));
        Some(SmallDrive { at, holder })
    }
}

impl Drop for SmallDrive {
    fn drop(&mut self) {
        drop(self.holder.stdin.take());
        let _ = self.holder.wait();
    }
}

/// Old backups are dropped only after one that passed, so a drive once
/// full stays so: every run says it, and what helps, which does.
#[test]
fn a_full_drive_recovers() {
    let tmp = TempDir::new("bkob-full");
    let tp = tmp.path();
    let Some(small) = SmallDrive::new(&tp.join("drive"), 160) else {
        return;
    };
    let Some(mut t) = machine(tp, &small.at) else {
        return;
    };
    let big = |t: &Test, seed, mib| write(&t.tree.join("srv/data/big"), &noise(seed, mib * MIB));
    let free = |t: &Test| usize::try_from(t.target_room().unwrap().free).unwrap() / MIB;
    // The very first backup doesn't fit: nothing to drop, what it left goes.
    big(&t, 1, 200);
    full(&mut t, "the backup drive is full (");
    assert!(free(&t) < 100, "{}", free(&t));
    let half = t.repo.join("data/00").join("0".repeat(64) + "-tmp-");
    write(&half, b"cut off");
    let said = prunes(&mut t);
    assert!(said.contains("half written"), "{said}");
    assert!(said.contains("no smaller keep policy drops more"), "{said}");
    assert!(free(&t) > 150, "{}: {said}", free(&t));
    assert!(files(&t.repo.join("data")).is_empty(), "{said}");
    // Four days of 30 MiB each, then one of 60.
    big(&t, 3, 30);
    first_run(&mut t);
    let past: BTreeSet<String> = [4, 3, 2].map(|d| own(&t, d, 30 * MIB)).into();
    big(&t, 5, 60);
    full(&mut t, "the backup drive is full (");
    full(&mut t, "the backup drive is full (");
    // The keep policy drops none: the failed runs' own packs go, no more.
    let said = prunes(&mut t);
    assert!(
        said.contains("nothing falls out of the keep policy"),
        "{said}"
    );
    assert!(said.contains("drops up to 3 more snapshot(s)"), "{said}");
    assert_eq!(snapshots(&t).len(), 4);
    assert!((30..60).contains(&free(&t)), "{}: {said}", free(&t));
    all_whole(&t);
    full(&mut t, "the backup drive is full (");
    // A smaller one, as the run says: first only told, then done.
    configure(&t, KEEP_1);
    let before = files(&t.repo);
    let (d, said) = prune(&mut t, true);
    assert!(d.is_ok(), "{d:?}");
    assert_eq!(files(&t.repo), before, "a dry run writes nothing");
    assert_eq!(said.matches("would forget snapshot").count(), 3, "{said}");
    assert!(past.iter().all(|i| said.contains(i.as_str())), "{said}");
    assert!(said.contains("would free about "), "{said}");
    let said = prunes(&mut t);
    assert!(past.iter().all(|i| said.contains(i.as_str())), "{said}");
    assert!(ids(&snapshots(&t)).is_disjoint(&past), "{said}");
    assert!(free(&t) > 120, "{}: {said}", free(&t));
    all_whole(&t);
    passes(&mut t);
    all_whole(&t);
}

/// A backup that fails for something else: its own words, and the drive
/// named only when there is hardly any room left on it.
#[test]
fn another_failure() {
    let tmp = TempDir::new("bkob-other");
    let tp = tmp.path();
    let Some(small) = SmallDrive::new(&tp.join("small"), 40) else {
        return;
    };
    for (drive, code) in [
        (small.at.clone(), "target_full"),
        (tp.join("drive"), "backup_failed"),
    ] {
        let Some(mut t) = machine(&tp.join(code), &drive) else {
            return;
        };
        first_run(&mut t);
        let index = t.repo.join("index");
        let allow = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&index, mode).unwrap();
        };
        allow(0o500);
        if std::fs::write(index.join("x"), b"").is_ok() {
            eprintln!("root writes there all the same: nothing tested");
            return;
        }
        let (d, log) = run(&mut t);
        allow(0o700);
        let e = d.expect_err(&log);
        assert_eq!((e.exit, e.code), (Exit::Failed, code), "{}", e.text);
        assert!(
            e.text.starts_with("rustic-bko backup exited 1: "),
            "{}",
            e.text
        );
        assert!(e.text.contains("nothing saved"), "{}", e.text);
        for says in [
            "the backup drive has hardly any room left (",
            "`bko-backup prune`",
        ] {
            assert_eq!(e.text.contains(says), code == "target_full", "{}", e.text);
        }
    }
}

/// What goes is the keep policy's choice, step 14's own, the newest
/// checked and the newest complete one never; and the room of all that no
/// kept snapshot uses, at once, no pack written.
#[test]
fn what_goes() {
    let tmp = TempDir::new("bkob-goes");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    first_run(&mut t);
    let run_s = snapshots(&t)[0].id.clone();
    let partial = |d, n| old(&t, d, 40_000, HOST, &["bko-backup", n], true);
    let gone: BTreeSet<String> = [own(&t, 7, 50_000), own(&t, 6, 50_000), {
        let day_4 = partial(4, "partial:2");
        own(&t, 5, 50_000);
        day_4
    }]
    .into();
    let r = rustic(&t);
    partial(3, "partial:1");
    old(&t, 2, 30_000, HOST, &["bko-backup"], false);
    old(&t, 6, 30_000, HOST, &["bko-stick-backup"], true);
    old(&t, 6, 20_000, "host-2", &["bko-backup"], true);
    // The first run's own, its packs marked by a prune just now (as the
    // weekly one leaves them); a pack in no index.
    r.forget(&[run_s]).unwrap();
    r.prune().unwrap();
    let stray = t.repo.join("data/ab").join("ab".repeat(32));
    write(&stray, &noise(9, 70_000));
    let kept: BTreeSet<String> = ids(&snapshots(&t)).difference(&gone).cloned().collect();
    assert_eq!((gone.len(), kept.len()), (3, 5));
    // Step 14's selection says the same.
    configure(&t, KEEP_1);
    let keep = bko_backup::state::load(&t.paths.state).unwrap().config.keep;
    let sel = forget::select(&snapshots(&t), HOST, None, &keep, now());
    assert_eq!(sel.forget.iter().cloned().collect::<BTreeSet<_>>(), gone);
    let packs = files(&t.repo.join("data"));
    let said = prunes(&mut t);
    assert_eq!(ids(&snapshots(&t)), kept, "{said}");
    for id in &gone {
        assert!(said.contains(&format!("forget: snapshot {id} (")), "{said}");
    }
    let after = files(&t.repo.join("data"));
    assert!(after.keys().all(|p| packs.contains_key(p)), "none written");
    assert!(!stray.exists());
    let on_disk: BTreeSet<String> = r.list_packs().unwrap().into_iter().collect();
    let indexed: BTreeSet<String> = r.list_index_packs().unwrap().into_iter().collect();
    assert_eq!(on_disk, indexed, "nothing left marked, nothing unindexed");
    let size = |m: &BTreeMap<PathBuf, u64>| m.values().sum::<u64>();
    assert!(size(&packs) - size(&after) > 50_000 * 2 + 40_000 + 300_000);
    all_whole(&t);
    // Off the drive before the packs only they used.
    assert_eq!(t.synced.borrow()[0].0, kept.len());
    assert!(t.synced.borrow()[0].1 > after.len());
    let listed = std::fs::read_to_string(t.repo.with_file_name("backups.txt")).unwrap();
    assert!(kept.iter().all(|i| listed.contains(&i[..8])), "{listed}");
    assert!(!gone.iter().any(|i| listed.contains(&i[..8])), "{listed}");
    let repo_id = r.cat_config().unwrap().id;
    let pruned = forget::last_prune(&t.paths.state, &repo_id).unwrap();
    assert!(pruned.is_some_and(|p| now() - p < 600));
    // Again: nothing more.
    let before = files(&t.repo);
    let said = prunes(&mut t);
    assert!(said.contains("no smaller keep policy drops more"), "{said}");
    assert_eq!(files(&t.repo), before);
}

/// The reasons a run holds off for stop it before anything is deleted.
#[test]
fn holds_off_as_a_run_does() {
    let tmp = TempDir::new("bkob-holds");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    let a = r#""product_uuid": "4C4C4544-0000-1111-2222-333344445555""#;
    t.layout = t.layout.replace(r#""product_uuid": null"#, a);
    assert!(t.layout.contains(a));
    first_run(&mut t);
    own(&t, 5, 30_000);
    own(&t, 4, 30_000);
    configure(&t, KEEP_1);
    // A run at work.
    t.locked = true;
    holds_off(&mut t, Exit::Deferred);
    t.locked = false;
    // A restic at work in the repository, started by hand.
    let lock = t.repo.join("locks").join("e".repeat(64));
    write(&lock, b"restic's");
    assert!(holds_off(&mut t, Exit::Deferred).contains("a restic is at work"));
    std::fs::remove_file(&lock).unwrap();
    // The repository marked damaged.
    let repo_id = rustic(&t).cat_config().unwrap().id;
    let mark = format!(
        r#"{{"repository_id": "{repo_id}", "packs": ["{}"], "found": "2026-12-20T00:00:00Z", "found_by": "a run"}}"#,
        "ab".repeat(32)
    );
    private(&t.paths.state.join("damaged"), mark.as_bytes());
    let why = holds_off(&mut t, Exit::Damaged);
    assert!(why.contains("`bko-backup check --repair`"), "{why}");
    std::fs::remove_file(t.paths.state.join("damaged")).unwrap();
    // Another machine's backup, the newest.
    let mine = std::fs::read_to_string(tp.join("system.json")).unwrap();
    assert!(mine.contains(ID_A));
    let theirs = mine.replace(ID_A, "1f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b");
    write(&tp.join("system.json"), theirs.as_bytes());
    let other = old(&t, 0, 30_000, HOST, &["bko-backup"], true);
    holds_off(&mut t, Exit::Refused);
    rustic(&t).forget(&[other]).unwrap();
    // A second machine under this install ID: their backups alternate.
    let b = mine.replace("4C4C4544-0000", "4C4C4544-9999");
    assert_ne!(b, mine);
    write(&tp.join("system.json"), b.as_bytes());
    let other = old(&t, 0, 30_000, HOST, &["bko-backup"], true);
    assert!(holds_off(&mut t, Exit::Refused).contains("two machines"));
    rustic(&t).forget(&[other]).unwrap();
    // None of them: the two old ones go, with an exclude in config.json that
    // only a run stops at.
    configure(
        &t,
        &format!(r#"{KEEP_1}, "excludes": ["/srv/Smith, John"]"#),
    );
    let (d, _) = run(&mut t);
    assert_eq!(d.expect_err("the exclude taken").code, "bad_state");
    let said = prunes(&mut t);
    assert_eq!(snapshots(&t).len(), 1, "{said}");
}

/// A bundle replaced in the middle of a command: it goes on with the
/// programs it checked.  Replaced in part when a command starts, it is
/// refused; a run is put off when that is an upgrade at work.
#[test]
fn a_replaced_bundle_mixes_nothing() {
    let tmp = TempDir::new("bkob-replaced");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    let bundle = t.paths.bundle.clone();
    // (`mended` fails unless it was replaced.)
    t.replace = true;
    let log = passes(&mut t);
    assert!(log.contains("read back"), "{log}");

    // The next command finds it half replaced.
    let (d, _) = run(&mut t);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"), "{e:?}");
    assert!(e.text.contains("isn't the one installed"), "{e:?}");
    assert!(holds_off(&mut t, Exit::Failed).contains("isn't the one installed"));
    let e = run::check::check(&mut t, false, false, &mut Report::default()).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"), "{e:?}");
    // By an upgrade still at work: put off.
    t.busy = vec!["apt-get holds /var/lib/dpkg/lock-frontend".into()];
    let (d, _) = run(&mut t);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Deferred, "busy"), "{e:?}");
    assert!(e.text.contains("apt-get holds") && e.text.contains("isn't the one installed"));
    // By one that has just ended: checked again.
    t.busy.clear();
    t.mend = true;
    passes(&mut t);

    first_run(&mut t);
    own(&t, 5, 30_000);
    own(&t, 4, 30_000);
    configure(&t, KEEP_1);
    t.replace = true;
    prunes(&mut t);
    mended(&bundle);
    assert_eq!(snapshots(&t).len(), 1);
    t.replace = true;
    run::check::check(&mut t, true, false, &mut Report::default()).unwrap();
    mended(&bundle);
}

/// A read owed comes first: what a prune deletes may be the only good copy
/// of what the packs not read yet hold.
#[test]
fn an_owed_read_comes_first() {
    let tmp = TempDir::new("bkob-owed-prune");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    first_run(&mut t);
    own(&t, 5, 30_000);
    own(&t, 4, 30_000);
    configure(&t, KEEP_1);
    let r = rustic(&t);
    let owe = |t: &Test| {
        let newest = snapshots(t).last().unwrap().id.clone();
        r.tag(&newest, &TagChange::Add(vec!["bko-read-owed".into()]))
            .unwrap();
        private(&t.paths.state.join("read-all"), b"");
    };
    // A pack that fails that read: the mark, nothing dropped.  Its middle is
    // a file's, never system.json's, which a prune reads before.
    owe(&t);
    let data = files(&t.repo.join("data"));
    let (pack, _) = data.iter().max_by_key(|(_, n)| **n).unwrap();
    let pack = t.repo.join("data").join(pack);
    let good = std::fs::read(&pack).unwrap();
    let mut bad = good.clone();
    bad[good.len() / 2] ^= 0x55;
    std::fs::set_permissions(&pack, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&pack, &bad).unwrap();
    holds_off(&mut t, Exit::Damaged);
    assert!(
        owed::damage(&t.paths.state, &r.cat_config().unwrap().id)
            .unwrap()
            .is_some()
    );
    std::fs::remove_file(t.paths.state.join("damaged")).unwrap();
    std::fs::write(&pack, &good).unwrap();
    // It passes: paid, then pruned.
    let (d, said) = prune(&mut t, true);
    assert!(d.is_ok(), "{d:?}");
    assert!(said.contains("the read owed comes first"), "{said}");
    let said = prunes(&mut t);
    let at = |w: &str| said.find(w).unwrap_or_else(|| panic!("{w}: {said}"));
    assert!(at("the whole read passed") < at("forget: snapshot"));
    let left = snapshots(&t);
    assert_eq!(left.len(), 1, "{said}");
    assert!(!left[0].has_tag("bko-read-owed"));
    assert!(!t.paths.state.join("read-all").exists());
    all_whole(&t);
}

/// What goes is chosen from the drive's own files: a snapshot file gone bad
/// there, at the same size, after this machine cached it, is the newest
/// backup lost, and the older ones stay.
#[test]
fn a_bad_snapshot_file_costs_no_other() {
    let tmp = TempDir::new("bkob-bad-snapshot");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    first_run(&mut t);
    own(&t, 5, 30_000);
    own(&t, 4, 30_000);
    configure(&t, KEEP_1);
    let mut r = rustic(&t);
    r.use_cache(Cache::Dir(t.paths.cache.clone()));
    let newest = r.snapshots().unwrap().last().unwrap().id.clone();
    let file = t.repo.join("snapshots").join(newest);
    let good = std::fs::read(&file).unwrap();
    let mut bad = good.clone();
    bad[good.len() / 2] ^= 0x55;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&file, &bad).unwrap();
    assert_eq!(r.snapshots().unwrap().len(), 3, "the cache hides it");
    let why = holds_off(&mut t, Exit::Failed);
    assert!(why.contains("rustic-bko snapshots"), "{why}");
    std::fs::write(&file, &good).unwrap();
    let said = prunes(&mut t);
    assert_eq!(snapshots(&t).len(), 1, "{said}");
}

/// A tag change that a power cut stopped left two copies of one backup.
/// The one left over goes, said, whatever its tags; the other stays, and
/// they count as one, here and of a host whose snapshots are left alone.
#[test]
fn a_cut_tag_change_s_copy_goes() {
    let tmp = TempDir::new("bkob-copy");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    first_run(&mut t);
    let day_5 = own(&t, 5, 30_000);
    let day_4 = own(&t, 4, 30_000);
    let theirs = old(&t, 3, 30_000, "host-2", &["bko-backup"], true);
    // As the copies were before `bko-unchecked` came off: a tag change that
    // got no further than its new copy.
    let r = rustic(&t);
    let cut = |id: &str| {
        let file = t.repo.join("snapshots").join(id);
        let was = std::fs::read(&file).unwrap();
        let copy = r.tag(id, &TagChange::Add(vec![UNCHECKED.into()]));
        write(&file, &was);
        copy.unwrap().id
    };
    let (over, other_s) = (cut(&day_4), cut(&theirs));
    assert_eq!(snapshots(&t).len(), 6);
    let why = format!("tag change that was cut short: snapshot {day_4} is the same backup");
    let more = "drops up to 2 more snapshot(s)";
    let (d, said) = prune(&mut t, true);
    assert!(d.is_ok(), "{d:?}");
    assert_eq!(said.matches("would forget snapshot").count(), 1, "{said}");
    assert!(
        said.contains(&format!("would forget snapshot {over} (")),
        "{said}"
    );
    assert!(said.contains(&why) && said.contains(more), "{said}");
    let said = prunes(&mut t);
    assert!(said.contains(&why) && said.contains(more), "{said}");
    assert!(said.contains("forgot 1 snapshot(s); 4 kept"), "{said}");
    let left = ids(&snapshots(&t));
    assert!(!left.contains(&over), "{said}");
    for id in [&day_5, &day_4, &theirs, &other_s] {
        assert!(left.contains(id), "{said}");
    }
    all_whole(&t);
}

/// A kept snapshot whose blobs are lost makes rustic refuse every prune:
/// that costs no snapshot, and says which.
#[test]
fn lost_blobs_cost_no_snapshot() {
    let tmp = TempDir::new("bkob-lost");
    let tp = tmp.path();
    let Some(mut t) = machine(tp, &tp.join("drive")) else {
        return;
    };
    first_run(&mut t);
    own(&t, 5, 30_000);
    let before: BTreeSet<PathBuf> = files(&t.repo.join("data")).into_keys().collect();
    let hurt = own(&t, 4, 300_000);
    let r = rustic(&t);
    let new = files(&t.repo.join("data"));
    let (its, _) = new
        .iter()
        .filter(|(p, _)| !before.contains(*p))
        .max_by_key(|(_, n)| **n)
        .unwrap();
    std::fs::remove_file(t.repo.join("data").join(its)).unwrap();
    r.repair_index().unwrap();
    let tags = vec![UNCHECKED.to_string(), "bko-damaged".into()];
    let hurt = r.tag(&hurt, &TagChange::Add(tags)).unwrap().id;
    configure(&t, KEEP_1);
    let (d, said) = prune(&mut t, true);
    assert!(d.is_err_and(|e| e.text.contains(&hurt)), "{said}");
    let why = holds_off(&mut t, Exit::Failed);
    assert!(
        why.contains("no snapshot was dropped") && why.contains(&hurt),
        "{why}"
    );
}

/// Not even room for the prune's new index: it fails, and every snapshot is
/// as it was; with a little room it passes.
#[test]
fn no_room_for_the_new_index() {
    let tmp = TempDir::new("bkob-index");
    let tp = tmp.path();
    let Some(small) = SmallDrive::new(&tp.join("drive"), 40) else {
        return;
    };
    let Some(mut t) = machine(tp, &small.at) else {
        return;
    };
    first_run(&mut t);
    own(&t, 5, 3 * MIB);
    own(&t, 4, 3 * MIB);
    configure(&t, KEEP_1);
    // Something else on the drive takes all that is left.
    let filler = t.drive.join("photos");
    let mut f = std::fs::File::create(&filler).unwrap();
    let block = [7u8; 4096];
    while f.write_all(&block).is_ok() {}
    drop(f);
    assert_eq!(t.target_room().unwrap().free, 0);
    let was = ids(&snapshots(&t));
    let why = holds_off(&mut t, Exit::Failed);
    assert!(
        why.contains("no room left") && why.contains("delete something else"),
        "{why}"
    );
    assert_eq!(ids(&snapshots(&t)), was);
    all_whole(&t);
    std::fs::remove_file(&filler).unwrap();
    let said = prunes(&mut t);
    assert_eq!(snapshots(&t).len(), 1, "{said}");
    all_whole(&t);
}

/// On a REST server nothing is deleted at once: another machine could be
/// at work in the repository.  A full one is said as a drive is.
#[test]
fn a_rest_server() {
    let tmp = TempDir::new("bkob-rest-prune");
    let tp = tmp.path();
    let Some(small) = SmallDrive::new(&tp.join("drive"), 60) else {
        return;
    };
    let Some(mut t) = machine(tp, &small.at) else {
        return;
    };
    let port = restserver::rest_server(t.repo.clone(), None);
    let url = format!(r#"{{"kind": "rest", "url": "rest:http://127.0.0.1:{port}/m"}}"#);
    target(&t, &url, "");
    first_run(&mut t);
    own(&t, 5, 3 * MIB);
    own(&t, 4, 3 * MIB);
    target(&t, &url, KEEP_1);
    let packs = files(&t.repo.join("data"));
    let (d, said) = prune(&mut t, true);
    assert!(d.is_ok(), "{d:?}");
    assert!(said.contains("mark about"), "{said}");
    let said = prunes(&mut t);
    assert_eq!(snapshots(&t).len(), 1, "{said}");
    assert!(said.contains("marked 6 MiB: "), "{said}");
    let said = prunes(&mut t);
    assert!(said.contains("marked 6 MiB: "), "{said}");
    assert_eq!(files(&t.repo.join("data")), packs, "marked, not deleted");
    all_whole(&t);
    write(&t.tree.join("srv/data/big"), &noise(3, 80 * MIB));
    full(&mut t, "the backup server is full: ");
}
