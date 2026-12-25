//! Build step BB11's whole runs (`docs/design/bko-backup.md`, Run steps
//! 11 and 14):
//! forget and prune over a test `Host` as `tests/run_whole.rs`'s (a corpus
//! dump, a tree in a temporary folder, a local store) with the real
//! rustic-bko and bko-holt, named by `BKO_BACKUP_TEST_RUSTIC` and
//! `BKO_BACKUP_TEST_HOLT`; without them the test says so and passes.  No
//! root needed.
//!
//! In order: a first run (no prune recorded: the days counted from it);
//! a month of older snapshots of mixed kinds (checked, unchecked,
//! `partial:N`, `inconsistent:boot`, `bko-damaged`) made by rustic-bko with
//! `--time`, then a run that forgets exactly what the keep policy leaves
//! out, the unchecked ones and the complete one beside a day's partial one
//! kept; a prune due, run, its packs read; a run stopped at
//! each point of step 14's items 1-6, the state and tags it leaves, and
//! the next run's read as step 14 says; the state restored from before a
//! prune whose read is still owed (the whole read) and from before a read
//! done since (stale, dropped); a damaged pack, `check --repair`, the dry
//! run's preview naming the `bko-damaged` snapshot as one a real run
//! forgets at a due prune if its blobs are still missing, the same file
//! backed up again: a run with no prune due keeps it, and the due prune
//! keeps it too, its blobs back, and passes (open question 19); the run's
//! own pack damaged (its system.json, which no backup writes again): kept
//! by a run with no prune due, then forgotten before the due prune (its
//! run.log lines with its ID and time), which passes; a bko-stick-backup
//! snapshot damaged so, which this tool never forgets: kept, said, and
//! rustic-bko's prune refuses (said, the run checked, nothing owed).

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one run after another, as a machine makes them"
)]

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::owed::Point;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start, check};
use bko_backup::rustic::{AddFile, Backup, Cache, Dumped, Repo, Rustic, Snapshot, TagChange};
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID_A: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const HOST: &str = "host-1";
const OWED: &str = "bko-read-owed";
const DAY: i64 = 86_400;

/// The run's stop flag, as the machine's signal handlers set it.
static STOP: AtomicBool = AtomicBool::new(false);

fn tool(var: &str) -> Option<PathBuf> {
    let p = std::env::var_os(var).map(PathBuf::from);
    if p.is_none() {
        eprintln!("{var} is not set: the whole run isn't tested");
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

struct Test {
    paths: Paths,
    drive: PathBuf,
    repo: PathBuf,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    /// Step 14's point at which the next run stops (as a power cut would).
    stop_at: Option<Point>,
    /// Step 14's point after which a signal comes: the stop flag set, the
    /// run going on as the machine's does (its next rustic-bko call not
    /// started).
    flag_at: Option<Point>,
    /// The points the last run passed.
    passed: Vec<Point>,
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        self.passed.clear();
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
        Ok(Some(self.drive.clone()))
    }

    fn pin(&mut self, _m: &Machine) -> Result<PathBuf, String> {
        Ok(self.repo.clone())
    }

    fn busy(&mut self) -> Vec<String> {
        Vec::new()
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

    fn listing(&mut self, from: &str) -> Result<bko_backup::snap::listing::Listing, String> {
        bko_backup::snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            bko_backup::snap::listing::LISTING_MAX,
        )
    }

    fn step14(&mut self, at: Point) -> Result<(), Stop> {
        self.passed.push(at);
        if self.flag_at == Some(at) {
            STOP.store(true, Ordering::SeqCst);
            return Ok(());
        }
        if self.stop_at == Some(at) {
            return Err(Stop::new(
                Exit::Failed,
                "interrupted",
                format!("stopped at {at:?} (a test's power cut)"),
            ));
        }
        Ok(())
    }
}

/// A run: its outcome, its report and its run.log.
fn run(t: &mut Test) -> (Result<usize, Stop>, Report, String) {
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
        "== run (stop at {:?}): {:?}",
        t.stop_at,
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    let log = rep
        .log
        .as_ref()
        .map(|d| std::fs::read_to_string(d.join("run.log")).unwrap_or_default())
        .unwrap_or_default();
    (done, rep, log)
}

/// A run that must pass.
fn passes(t: &mut Test) -> (Report, String) {
    let (d, rep, log) = run(t);
    if run::decide::exit_of(&d) != Exit::Checked {
        for s in rustic(t).snapshots().unwrap_or_default() {
            eprintln!("   {} {} {:?} {:?}", s.id, s.time, s.utc, s.tags);
        }
    }
    assert_eq!(
        run::decide::exit_of(&d),
        Exit::Checked,
        "{d:?}\n{}",
        tail(&log)
    );
    (rep, log)
}

fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(60)..].join("\n")
}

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

/// A snapshot of HOST saved by rustic-bko at SECS (`--time`), of a small
/// tree of its own (one file of SEED's), tagged `bko-unchecked` and TAGS;
/// CHECKED: `bko-unchecked` removed after.  Its ID now.
fn fabricate(t: &Test, r: &Rustic, secs: i64, seed: u64, tags: &[&str], checked: bool) -> String {
    fabricate_as(t, r, secs, seed, tags, checked, true)
}

/// `fabricate`'s; OWN: tagged `bko-backup` (this tool's), else as
/// bko-stick-backup saves one.
fn fabricate_as(
    t: &Test,
    r: &Rustic,
    secs: i64,
    seed: u64,
    tags: &[&str],
    checked: bool,
    own: bool,
) -> String {
    let tree = t.tree.parent().unwrap().join(format!("past/{seed}"));
    write(&tree.join(format!("srv/past/{seed}")), &noise(seed, 20_000));
    let b = Backup {
        tree: tree.clone(),
        host: HOST.into(),
        // This tool's own runs (a stick backup has no such tag).
        tags: own
            .then_some("bko-backup")
            .into_iter()
            .chain(tags.iter().copied())
            .map(str::to_string)
            .collect(),
        globs: Vec::new(),
        // The machine's own system.json (the first run's), as every
        // snapshot of this tool has: the install-ID check reads the newest
        // one's.
        add_files: vec![AddFile {
            at: "/.bko-holt/system.json".into(),
            file: t.tree.parent().unwrap().join("system.json"),
        }],
    };
    let mut args = b.args().unwrap();
    let time = bko_holt::report::rfc3339(u64::try_from(secs).unwrap());
    // "2026-12-01T12:00:00Z" as rustic-bko takes it.
    let time = format!("{} {}+0000", &time[..10], &time[11..19]);
    args.insert(1, format!("--time={time}"));
    let argv = r.argv(&args).unwrap();
    let out = std::process::Command::new(r.exe())
        .args(&argv)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUSTIC_REPOSITORY", &t.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v = bko_holt::json::parse(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    let s = bko_backup::rustic::parse::snapshot(&v).unwrap();
    if checked {
        r.tag(&s.id, &TagChange::Remove(vec!["bko-unchecked".into()]))
            .unwrap()
            .id
    } else {
        s.id
    }
}

fn first_ids(snaps: &[Snapshot]) -> BTreeSet<String> {
    snaps.iter().map(|s| s.first_id().to_string()).collect()
}

fn owed_tags(r: &Rustic) -> usize {
    r.snapshots()
        .unwrap()
        .iter()
        .filter(|s| s.has_tag(OWED))
        .count()
}

/// The prune made due: state's `pruned` 8 days back.
fn prune_due(t: &Test, repo_id: &str) {
    run::forget::record_prune(&t.paths.state, repo_id, now() - 8 * DAY).unwrap();
}

fn has(dir: &Path, name: &str) -> bool {
    dir.join(name).exists()
}

/// Every file of the state folder, to be put back (a restore of
/// `/var/lib/backotter` as a snapshot saved it).
fn save_state(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

fn restore_state(dir: &Path, saved: &[(String, Vec<u8>)]) {
    for e in std::fs::read_dir(dir).unwrap() {
        std::fs::remove_file(e.unwrap().path()).unwrap();
    }
    for (name, bytes) in saved {
        private(&dir.join(name), bytes);
    }
}

fn damage(p: &Path) {
    let mut b = std::fs::read(p).unwrap();
    let mid = b.len() / 2;
    for x in &mut b[mid..mid + 16] {
        *x ^= 0x55;
    }
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(p, b).unwrap();
}

/// The tree packs the index names (`list indexpacks`, its type first).
fn tree_packs(t: &Test, r: &Rustic) -> Vec<String> {
    let argv = r
        .argv(&["list".to_string(), "indexpacks".to_string()])
        .unwrap();
    let out = std::process::Command::new(r.exe())
        .args(&argv)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUSTIC_REPOSITORY", &t.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("Tree "))
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|w| {
            w.strip_prefix("PackId(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(w)
                .to_string()
        })
        .collect()
}

fn check(t: &mut Test, full: bool, repair: bool) -> Result<(), Stop> {
    let mut rep = Report::default();
    let done = check::check(t, full, repair, &mut rep);
    eprintln!(
        "== check full={full} repair={repair}: {:?}",
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    done
}

#[test]
fn forget_and_prune() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb11");
    let tp = tmp.path();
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
    let drive = tp.join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let id_a = InstallId::parse(ID_A).unwrap();
    let store = Store::open(&drive, "2026-12-16T00:00:00Z").unwrap();
    let m = store.machine(&id_a).unwrap();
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
    let mut t = Test {
        paths: paths.clone(),
        drive,
        repo: repo.clone(),
        layout,
        header: {
            let mut h = b"LUKS\xba\xbe\x00\x02".to_vec();
            h.extend(noise(7, 16384 - 8));
            h
        },
        tree: tp.join("tree"),
        stop_at: None,
        flag_at: None,
        passed: Vec::new(),
    };
    private_dir(&paths.work);
    let r = rustic(&t);
    let cfg = r.init().unwrap();
    let repo_id = cfg.id.clone();
    private(
        &paths.state.join("config.json"),
        format!(
            r#"{{"format": "bko-backup-config", "schema": 1,
                "target": {{"kind": "local", "uuid": "{UUID}"}},
                "repository_id": "{repo_id}", "disks": ["QM00001"], "asked_all": true}}"#
        )
        .as_bytes(),
    );
    let tree = t.tree.clone();
    write(&tree.join("etc/hostname"), b"debian13\n");
    write(&tree.join("srv/data/a"), &noise(1, 300_000));
    write(&tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"), &noise(6, 4096));
    let st = &paths.state;

    // The first run: nothing to forget; no prune recorded, so the days
    // are counted from now and no prune runs.
    let (_, log) = passes(&mut t);
    assert!(log.contains("forget: nothing falls out"), "{}", tail(&log));
    assert!(log.contains("no prune recorded"), "{}", tail(&log));
    let first = run::forget::last_prune(st, &repo_id).unwrap().unwrap();
    let Dumped::Bytes(sj) = r
        .dump(
            r.snapshots().unwrap()[0].id.as_str(),
            "/.bko-holt/system.json",
            1 << 20,
        )
        .unwrap()
    else {
        panic!("no system.json");
    };
    write(&tp.join("system.json"), &sj);
    assert!((now() - first).abs() < 600);
    assert!(t.passed.is_empty(), "no prune: none of items 1-6");

    // A month of older snapshots, as a machine's daily runs leave them:
    // most checked, some failed read-backs (unchecked), some failed
    // consistency checks (inconsistent:boot, unchecked), two bko-damaged
    // (tagged as `check --repair` tags, though nothing of them is missing:
    // kept by a run with no prune due, and by the due prune's run too,
    // whole).
    let today = now().div_euclid(DAY) * DAY;
    let mut unchecked = BTreeSet::new();
    let mut damaged = BTreeSet::new();
    let mut inconsistent = Vec::new();
    // Day 4's last run is partial (files it couldn't read), its earlier
    // one complete: in the 7 days, both are kept.  Day 8's two are both
    // complete: its earlier one goes.
    let mut earlier = std::collections::BTreeMap::new();
    for k in 1..=40_i64 {
        let secs = today - k * DAY + 12 * 3600;
        let seed = 100 + u64::try_from(k).unwrap();
        let id = match k % 9 {
            3 => fabricate(&t, &r, secs, seed, &[], false),
            5 => fabricate(&t, &r, secs, seed, &["inconsistent:boot"], false),
            7 if k < 20 => fabricate(&t, &r, secs, seed, &["bko-damaged"], false),
            _ if k == 4 => fabricate(&t, &r, secs, seed, &["partial:2"], true),
            _ => fabricate(&t, &r, secs, seed, &[], true),
        };
        let s = r
            .snapshots()
            .unwrap()
            .into_iter()
            .find(|s| s.id == id)
            .unwrap();
        if s.has_tag("inconsistent:boot") {
            inconsistent.push(s.first_id().to_string());
        } else if s.has_tag("bko-damaged") {
            damaged.insert(s.first_id().to_string());
        } else if s.has_tag("bko-unchecked") {
            unchecked.insert(s.first_id().to_string());
        }
        // A second checked run on some days, earlier that day.
        if k % 4 == 0 {
            let id = fabricate(&t, &r, secs - 3600, seed + 1000, &[], true);
            earlier.insert(k, id);
        }
    }
    // bko-stick-backup's backups in the same repository (the same host, no
    // label, checked, no bko-backup tag): never this tool's to forget.
    let mut stick = BTreeSet::new();
    for k in [2_i64, 9, 16, 23, 30, 37] {
        let id = fabricate_as(
            &t,
            &r,
            today - k * DAY + 20 * 3600,
            7000 + u64::try_from(k).unwrap(),
            &[],
            true,
            false,
        );
        stick.insert(id);
    }
    let before = r.snapshots().unwrap();
    // A run: the policy over the checked ones alone, run 1's snapshot
    // (today's older one) and every snapshot that falls out forgotten.
    write(&tree.join("srv/data/b"), &noise(3, 50_000));
    let (rep, log) = passes(&mut t);
    let after = r.snapshots().unwrap();
    let new = after
        .iter()
        .find(|s| Some(s.first_id()) == rep.first_id.as_deref())
        .unwrap()
        .clone();
    let mut all = before.clone();
    all.push(new.clone());
    let want = run::forget::select(
        &all,
        HOST,
        rep.first_id.as_deref(),
        &bko_backup::config::Keep::default(),
        now(),
    );
    assert!(want.forget.len() > 10, "{want:#?}");
    let gone: BTreeSet<String> = first_ids(&before)
        .difference(&first_ids(&after))
        .cloned()
        .collect();
    let want_gone: BTreeSet<String> = want
        .forget
        .iter()
        .map(|id| {
            all.iter()
                .find(|s| &s.id == id)
                .unwrap()
                .first_id()
                .to_string()
        })
        .collect();
    assert_eq!(gone, want_gone, "{}", tail(&log));
    let day4 = want.kept.iter().find(|(i, _)| *i == earlier[&4]).unwrap();
    assert!(day4.1.contains(&"complete daily"), "{want:#?}");
    let there = |id: &str| after.iter().any(|s| s.id == id);
    assert!(
        there(&earlier[&4]),
        "the complete one beside a partial slot"
    );
    assert!(!there(&earlier[&8]), "a complete slot keeps no second one");
    assert!(
        rep.said.iter().any(|l| l.contains("forgot")),
        "{:?}",
        rep.said
    );
    // Every unchecked one is kept; of the inconsistent ones the newest 3
    // (one under 7 days old), the 4th forgotten; the two bko-damaged ones
    // candidates, kept: no prune is due this run.
    let left = first_ids(&after);
    assert!(unchecked.is_subset(&left), "{unchecked:?}");
    assert_eq!(damaged.len(), 2);
    assert!(damaged.is_subset(&left), "{damaged:?}");
    assert_eq!(want.damaged.len(), 2, "{want:#?}");
    assert!(
        log.contains(
            "2 bko-damaged snapshot(s) kept until the next due prune (the prune isn't due): "
        ),
        "{}",
        tail(&log)
    );
    for d in &damaged {
        let s = before.iter().find(|s| s.first_id() == d).unwrap();
        assert!(!log.contains(&format!("forgot bko-damaged snapshot {}", s.id)));
    }
    assert!(
        !rep.said
            .iter()
            .any(|l| l.contains("bko-damaged snapshot(s) still missing")),
        "{:?}",
        rep.said
    );
    assert!(
        stick.iter().all(|i| after.iter().any(|s| &s.id == i)),
        "bko-stick-backup's are left alone"
    );
    let kept_inc: Vec<&String> = inconsistent.iter().filter(|i| left.contains(*i)).collect();
    assert_eq!(kept_inc, inconsistent.iter().take(3).collect::<Vec<_>>());
    // The newest checked is the run's own; 7 daily slots at most, so at
    // most 7 checked snapshots of the last 7 days with any.
    let checked: Vec<&Snapshot> = after
        .iter()
        .filter(|s| !s.has_tag("bko-unchecked") && s.has_tag("bko-backup"))
        .collect();
    assert!(checked.len() <= 7 + 5 + 12, "{}", checked.len());
    assert_eq!(
        run::decide::newest_checked(&after, HOST, None).unwrap().id,
        new.id
    );
    // Not due: no prune.
    assert!(
        log.contains("no prune this run: the last was at"),
        "{}",
        tail(&log)
    );
    assert!(t.passed.is_empty());

    // The prune due: run inside items 1-6, its packs read, nothing left
    // owed, the record moved on.
    prune_due(&t, &repo_id);
    let packs_before = r.list_packs().unwrap();
    let (rep, log) = passes(&mut t);
    assert!(log.contains("prune: the packs it writes"), "{}", tail(&log));
    assert!(
        rep.said.iter().any(|l| l.contains("pruned")),
        "{:?}",
        rep.said
    );
    // The two bko-damaged ones checked before the prune: whole, kept.
    assert!(
        log.contains("; none of them makes the prune refuse"),
        "{}",
        tail(&log)
    );
    let snaps_now = r.snapshots().unwrap();
    assert!(damaged.is_subset(&first_ids(&snaps_now)), "{damaged:?}");
    for d in &damaged {
        let s = snaps_now.iter().find(|s| s.first_id() == d).unwrap();
        assert!(
            log.contains(&format!(
                "{} ({}, {})",
                s.id,
                s.time,
                run::forget::BLOBS_BACK
            )),
            "{}",
            tail(&log)
        );
    }
    let wrote =
        !bko_backup::rustic::parse::added_packs(&packs_before, &r.list_packs().unwrap()).is_empty();
    eprintln!("== the first prune wrote packs: {wrote}");
    assert_eq!(
        t.passed.first(),
        Some(&Point::Listed),
        "items 1-6: {:?}",
        t.passed
    );
    assert!(!has(st, "read-all") && !has(st, "read-packs"));
    assert_eq!(owed_tags(&r), 0);
    assert!(run::forget::last_prune(st, &repo_id).unwrap().unwrap() > now() - 600);
    let snap = r.snapshots().unwrap();
    assert_eq!(
        rep.id.as_deref(),
        Some(
            run::decide::newest_checked(&snap, HOST, None)
                .unwrap()
                .id
                .as_str()
        ),
        "the run's ID after step 14's tag changes"
    );
    check(&mut t, true, false).unwrap();

    // A run stopped at each point of items 1-6 (a power cut), then the
    // next run's step 11 reads as step 14 says.  Each pruning run has a
    // forgotten snapshot's pack and its own small pack to repack.
    let mut seed = 5000;
    let mut wrote_any = wrote;
    for p in Point::ALL {
        seed += 1;
        fabricate(
            &t,
            &r,
            today - 2 * DAY + 3600 + i64::try_from(seed % 100).unwrap(),
            seed,
            &[],
            true,
        );
        write(
            &tree.join(format!("srv/data/n{seed}")),
            &noise(seed, 40_000),
        );
        prune_due(&t, &repo_id);
        let packs_before = r.list_packs().unwrap();
        t.stop_at = Some(p);
        let (d, _rep, log) = run(&mut t);
        t.stop_at = None;
        let added = bko_backup::rustic::parse::added_packs(&packs_before, &r.list_packs().unwrap());
        if !t.passed.contains(&p) {
            // The point isn't on this run's way (no pack written: 5's
            // read-packs points never come).
            assert_eq!(run::decide::exit_of(&d), Exit::Checked, "{p:?}: {d:?}");
            assert!(
                matches!(p, Point::ReadPacks | Point::ReadAllRemoved),
                "{p:?}"
            );
            eprintln!("== {p:?}: not reached (the prune wrote no pack)");
            continue;
        }
        let e = d.unwrap_err();
        assert_eq!(
            (e.exit, e.code),
            (Exit::Failed, "interrupted"),
            "{p:?} {e:?}"
        );
        wrote_any |= t.passed.contains(&Point::ReadPacks);
        let all_set = has(st, "read-all");
        let packs_set = has(st, "read-packs");
        let tagged = owed_tags(&r);
        let wrote_packs = t.passed.contains(&Point::ReadPacks);
        let (want_all, want_packs, want_tag) = match p {
            Point::Listed => (false, false, 0),
            Point::ReadAll => (true, false, 0),
            Point::Tagged | Point::Acted | Point::ListedAgain => (true, false, 1),
            Point::ReadPacks => (true, true, 1),
            Point::ReadAllRemoved => (false, true, 1),
            Point::Untagged => (!wrote_packs, wrote_packs, 0),
        };
        assert_eq!(
            (all_set, packs_set, tagged),
            (want_all, want_packs, want_tag),
            "{p:?}: read-all, read-packs, tags\n{}",
            tail(&log)
        );
        if packs_set {
            let text = std::fs::read_to_string(st.join("read-packs")).unwrap();
            let listed: Vec<String> = text.split_whitespace().map(str::to_string).collect();
            // The packs the prune wrote: new since before the run (whose
            // backup wrote some too, before the prune's before-list).
            assert!(
                !listed.is_empty() && listed.iter().all(|l| added.contains(l)),
                "{p:?}: read-packs {listed:?}, new since the run began {added:?}"
            );
        }
        // The snapshot the stopped run backed up is checked all the same.
        let snaps = r.snapshots().unwrap();
        let newest = snaps.iter().max_by_key(|s| s.utc).unwrap();
        assert!(!newest.has_tag("bko-unchecked"), "{p:?} {:?}", newest.tags);
        // The next run (no prune due when 3 was reached: it recorded it).
        let saved = save_state(st);
        let (rep, log) = passes(&mut t);
        let whole = log.contains("a whole read is owed");
        let named = log.contains("a read is owed: the");
        let stale = log.contains("is stale (no snapshot carries bko-read-owed)");
        let want = match p {
            Point::Listed => (false, false, false),
            // Stale: no tag, read-all or read-packs left.
            Point::ReadAll | Point::Untagged => (false, false, true),
            Point::Tagged | Point::Acted | Point::ListedAgain | Point::ReadPacks => {
                (true, false, false)
            }
            Point::ReadAllRemoved => (false, true, false),
        };
        assert_eq!(
            (whole, named, stale),
            want,
            "{p:?}: whole, named, stale\n{}",
            tail(&log)
        );
        assert!(!has(st, "read-all") && !has(st, "read-packs"), "{p:?}");
        assert_eq!(owed_tags(&r), 0, "{p:?}");
        let pruned_again = rep.said.iter().any(|l| l.contains("pruned"));
        assert_eq!(
            pruned_again,
            matches!(p, Point::Listed | Point::ReadAll | Point::Tagged),
            "{p:?}: a prune stopped before it ran runs again next time"
        );
        // A restore of the state the stopped run left (from before the
        // read done since): nothing owed any more, its files dropped.
        if p == Point::ReadPacks {
            restore_state(st, &saved);
            assert!(has(st, "read-all") && has(st, "read-packs"));
            let (_, log) = passes(&mut t);
            assert!(log.contains("is stale"), "{}", tail(&log));
            assert!(!log.contains("a whole read is owed"));
            assert!(!has(st, "read-all") && !has(st, "read-packs"));
        }
    }
    assert!(
        wrote_any,
        "no prune wrote a pack: item 6's read was never made"
    );

    // A signal during step 14 (the stop flag set just after a point, the
    // run going on as the machine's does): the next rustic-bko call isn't
    // started, the run exits 1 (interrupted), its result names its
    // snapshot by the ID it has now, and a prune that never ran isn't
    // recorded (due again).  The next run reads what is owed, then prunes.
    for p in [Point::Tagged, Point::ListedAgain, Point::ReadAllRemoved] {
        seed += 1;
        fabricate(&t, &r, today - 2 * DAY + 5400, seed, &[], true);
        write(
            &tree.join(format!("srv/data/s{seed}")),
            &noise(seed, 40_000),
        );
        prune_due(&t, &repo_id);
        let due_at = run::forget::last_prune(st, &repo_id).unwrap().unwrap();
        t.flag_at = Some(p);
        let (d, rep, log) = run(&mut t);
        t.flag_at = None;
        STOP.store(false, Ordering::SeqCst);
        if !t.passed.contains(&p) {
            assert_eq!(run::decide::exit_of(&d), Exit::Checked, "{p:?}: {d:?}");
            eprintln!("== signal after {p:?}: not reached (the prune wrote no pack)");
            continue;
        }
        let e = d.unwrap_err();
        assert_eq!(
            (e.exit, e.code),
            (Exit::Failed, "interrupted"),
            "signal after {p:?}: {e:?}\n{}",
            tail(&log)
        );
        let snaps = r.snapshots().unwrap();
        let own = snaps
            .iter()
            .find(|s| Some(s.first_id()) == rep.first_id.as_deref())
            .unwrap_or_else(|| panic!("{p:?}: the run's snapshot is gone"));
        assert_eq!(
            rep.id.as_deref(),
            Some(own.id.as_str()),
            "signal after {p:?}: the result names the snapshot's ID now"
        );
        assert!(!own.has_tag("bko-unchecked"), "{p:?}");
        if p == Point::Tagged {
            assert_eq!(
                run::forget::last_prune(st, &repo_id).unwrap(),
                Some(due_at),
                "a prune that never ran isn't recorded"
            );
        }
        let (rep, log) = passes(&mut t);
        assert!(
            log.contains("a whole read is owed") || log.contains("a read is owed: the"),
            "signal after {p:?}: the next run reads what is owed\n{}",
            tail(&log)
        );
        if p == Point::Tagged {
            assert!(
                rep.said.iter().any(|l| l.contains("pruned")),
                "the prune due again runs: {:?}",
                rep.said
            );
        }
        assert!(!has(st, "read-all") && !has(st, "read-packs"), "{p:?}");
        assert_eq!(owed_tags(&r), 0, "{p:?}");
    }

    // The state restored from before a prune whose read is still owed
    // (stopped once read-packs is written and read-all removed): the tag
    // in the repository keeps the read; the state has no read-packs, so
    // the whole read.
    seed += 1;
    fabricate(&t, &r, today - 2 * DAY + 7200, seed, &[], true);
    write(&tree.join("srv/data/r1"), &noise(seed, 40_000));
    prune_due(&t, &repo_id);
    let before_prune = save_state(st);
    t.stop_at = Some(Point::ReadAllRemoved);
    let (d, _, _) = run(&mut t);
    t.stop_at = None;
    if t.passed.contains(&Point::ReadAllRemoved) {
        assert_eq!(d.unwrap_err().code, "interrupted");
        assert_eq!(owed_tags(&r), 1);
        restore_state(st, &before_prune);
        assert!(!has(st, "read-packs") && !has(st, "read-all"));
        let (_, log) = passes(&mut t);
        assert!(
            log.contains("a whole read is owed (the state has no read-packs)"),
            "{}",
            tail(&log)
        );
        assert_eq!(owed_tags(&r), 0);
    } else {
        eprintln!("== the restore case: the prune wrote no pack");
        assert_eq!(run::decide::exit_of(&d), Exit::Checked);
    }

    // A bko-damaged snapshot whose blobs come back (open question 19).  A
    // checked snapshot F whose one data pack holds one file's blob: that
    // pack damaged, `check --repair` takes it out and tags F bko-damaged.
    // The dry run's preview names F as one a real run forgets at a due
    // prune if its blobs are still missing.  The same file then in the
    // machine's tree: the next backup uploads its blob again.  A run with
    // no prune due keeps F (said); the due prune's run checks F, finds it
    // whole, keeps it, and the prune (which walks every snapshot's trees,
    // F's too) passes.
    let trees_before = tree_packs(&t, &r);
    let packs_before = r.list_packs().unwrap();
    seed += 1;
    let f = fabricate(&t, &r, today - DAY + 23 * 3600, seed, &[], true);
    let f_first = r
        .snapshots()
        .unwrap()
        .into_iter()
        .find(|s| s.id == f)
        .unwrap()
        .first_id()
        .to_string();
    let trees_after = tree_packs(&t, &r);
    let data: Vec<String> =
        bko_backup::rustic::parse::added_packs(&packs_before, &r.list_packs().unwrap())
            .into_iter()
            .filter(|p| !trees_after.contains(p) && !trees_before.contains(p))
            .collect();
    assert_eq!(data.len(), 1, "{data:?}");
    damage(&repo.join("data").join(&data[0][..2]).join(&data[0]));
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!(e.exit, Exit::Damaged, "{e:?}");
    check(&mut t, false, true).unwrap();
    let damaged_now = |r: &Rustic, first: &str| {
        r.snapshots().unwrap().into_iter().find(|s| {
            s.first_id() == first && s.has_tag("bko-damaged") && s.has_tag("bko-unchecked")
        })
    };
    let fs = damaged_now(&r, &f_first).expect("F tagged bko-damaged");
    let keep = bko_backup::config::Keep::default();
    let mut preview = Vec::new();
    run::forget::preview(&r, st, &repo_id, HOST, &keep, now(), &mut |l| {
        preview.push(l.to_string());
    });
    assert!(
        preview.iter().any(|l| l.starts_with(&format!(
            "would forget snapshot {} ({}, bko-damaged) at the next due prune after a checked run, if a check then still finds its blobs missing",
            fs.id, fs.time
        ))),
        "{preview:#?}"
    );
    assert!(!preview.iter().any(|l| l == "would forget nothing"));
    write(&tree.join("srv/data/copy"), &noise(seed, 20_000));
    // No prune due: F kept, said.
    run::forget::record_prune(st, &repo_id, now()).unwrap();
    let (rep, log) = passes(&mut t);
    assert!(damaged_now(&r, &f_first).is_some(), "F kept");
    assert!(
        log.contains(
            "bko-damaged snapshot(s) kept until the next due prune (the prune isn't due): "
        ) && log.contains(&format!("{} ({})", fs.id, fs.time)),
        "{}",
        tail(&log)
    );
    assert!(
        !rep.said
            .iter()
            .any(|l| l.contains("bko-damaged snapshot(s) still missing"))
    );
    // The prune due: F whole again, kept; the prune passes.
    prune_due(&t, &repo_id);
    let (rep, log) = passes(&mut t);
    assert!(
        rep.said.iter().any(|l| l.starts_with("pruned")),
        "{:?}\n{}",
        rep.said,
        tail(&log)
    );
    assert!(damaged_now(&r, &f_first).is_some(), "F, whole again, kept");
    assert!(
        log.contains(&format!(
            "{} ({}, {})",
            fs.id,
            fs.time,
            run::forget::BLOBS_BACK
        )),
        "{}",
        tail(&log)
    );
    assert!(!log.contains(&format!("forgot bko-damaged snapshot {}", fs.id)));
    check(&mut t, true, false).unwrap();

    // The run's own pack damaged: it holds that run's system.json, which
    // no later backup writes again, so the damaged snapshot needs a blob
    // that never comes back, and kept it would make rustic-bko's prune
    // refuse the repository ("Blob ID ... is missing in index files") for
    // as long as it is kept.  A run with no prune due keeps it; the due
    // prune's run forgets it (its forget and forgot lines, ID and time)
    // and the prune passes, F still kept.
    let trees_before = tree_packs(&t, &r);
    let packs_before = r.list_packs().unwrap();
    write(&tree.join("srv/data/t"), &noise(9, 100_000));
    let (rep, _) = passes(&mut t);
    let own = rep.first_id.clone().unwrap();
    let trees_after = tree_packs(&t, &r);
    let data: Vec<String> =
        bko_backup::rustic::parse::added_packs(&packs_before, &r.list_packs().unwrap())
            .into_iter()
            .filter(|p| !trees_after.contains(p) && !trees_before.contains(p))
            .collect();
    assert!(!data.is_empty());
    for id in &data {
        damage(&repo.join("data").join(&id[..2]).join(id));
    }
    assert_eq!(check(&mut t, true, false).unwrap_err().exit, Exit::Damaged);
    check(&mut t, false, true).unwrap();
    let os = damaged_now(&r, &own).expect("the run's own tagged bko-damaged");
    run::forget::record_prune(st, &repo_id, now()).unwrap();
    let (_, log) = passes(&mut t);
    assert!(damaged_now(&r, &own).is_some(), "kept: no prune due");
    assert!(
        log.contains(
            "bko-damaged snapshot(s) kept until the next due prune (the prune isn't due): "
        ) && log.contains(&format!("{} ({})", os.id, os.time)),
        "{}",
        tail(&log)
    );
    prune_due(&t, &repo_id);
    let (rep, log) = passes(&mut t);
    assert!(!first_ids(&r.snapshots().unwrap()).contains(&own));
    assert!(
        log.contains(&format!(
            "forget: snapshot {} ({}, bko-damaged, still missing",
            os.id, os.time
        )),
        "{}",
        tail(&log)
    );
    assert!(
        log.contains(&format!(
            "forgot bko-damaged snapshot {} ({}): still missing",
            os.id, os.time
        )),
        "{}",
        tail(&log)
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.starts_with("forgot 1 bko-damaged snapshot(s) still missing blobs")),
        "{:?}",
        rep.said
    );
    assert!(
        rep.said.iter().any(|l| l.starts_with("pruned")),
        "{:?}\n{}",
        rep.said,
        tail(&log)
    );
    assert!(!rep.said.iter().any(|l| l.contains("the prune failed")));
    assert!(damaged_now(&r, &f_first).is_some(), "F still kept");
    assert!(!has(st, "read-all") && !has(st, "read-packs"));
    assert_eq!(owed_tags(&r), 0);
    check(&mut t, true, false).unwrap();

    // A bko-stick-backup snapshot damaged so (its own file's pack lost):
    // not this tool's, never forgotten by it.  Kept by every run, said
    // before the prune, which rustic-bko refuses before it writes
    // anything: said in the result, the run checked (exit 0), nothing
    // owed, the next prune tried once due again.
    let trees_before = tree_packs(&t, &r);
    let packs_before = r.list_packs().unwrap();
    // An odd seed no other file shares (`noise` takes `seed | 1`).
    let g = fabricate_as(&t, &r, today - DAY + 22 * 3600, 77_777, &[], true, false);
    let g = r
        .snapshots()
        .unwrap()
        .into_iter()
        .find(|s| s.id == g)
        .unwrap()
        .first_id()
        .to_string();
    let trees_after = tree_packs(&t, &r);
    let data: Vec<String> =
        bko_backup::rustic::parse::added_packs(&packs_before, &r.list_packs().unwrap())
            .into_iter()
            .filter(|p| !trees_after.contains(p) && !trees_before.contains(p))
            .collect();
    assert_eq!(data.len(), 1, "{data:?}");
    damage(&repo.join("data").join(&data[0][..2]).join(&data[0]));
    assert_eq!(check(&mut t, true, false).unwrap_err().exit, Exit::Damaged);
    check(&mut t, false, true).unwrap();
    let gs = damaged_now(&r, &g).expect("the stick's snapshot tagged bko-damaged");
    let mut preview = Vec::new();
    run::forget::preview(&r, st, &repo_id, HOST, &keep, now(), &mut |l| {
        preview.push(l.to_string());
    });
    assert!(
        preview
            .iter()
            .any(|l| l.starts_with("1 bko-damaged snapshot(s) kept: ") && l.contains(&gs.id)),
        "{preview:#?}"
    );
    assert!(
        !preview
            .iter()
            .any(|l| l.contains(&gs.id) && l.starts_with("would forget"))
    );
    passes(&mut t);
    assert!(damaged_now(&r, &g).is_some(), "another tool's is kept");
    prune_due(&t, &repo_id);
    let (rep, log) = passes(&mut t);
    assert!(
        log.lines().any(|l| l.contains("prune: ")
            && l.contains("bko-damaged snapshot(s) kept: ")
            && l.contains(&format!("{} ({}, another tool's", gs.id, gs.time))),
        "{}",
        tail(&log)
    );
    let failed = rep
        .said
        .iter()
        .find(|l| l.contains("the prune failed"))
        .unwrap_or_else(|| panic!("{:?}\n{}", rep.said, tail(&log)));
    assert!(failed.contains("missing in index"), "{failed}");
    assert!(
        rep.said
            .iter()
            .any(|l| l.starts_with("no prune can pass while") && l.contains(&gs.id)),
        "{:?}",
        rep.said
    );
    // F's blobs are back: not among those that make it refuse.
    assert!(
        !rep.said
            .iter()
            .any(|l| l.starts_with("no prune can pass while") && l.contains(&fs.id)),
        "{:?}",
        rep.said
    );
    assert!(!rep.said.iter().any(|l| l.starts_with("pruned")));
    assert!(!has(st, "read-all") && !has(st, "read-packs"));
    assert_eq!(owed_tags(&r), 0);
    assert!(damaged_now(&r, &g).is_some());
    assert!(run::forget::last_prune(st, &repo_id).unwrap().unwrap() > now() - 600);
    let (_, log) = passes(&mut t);
    assert!(
        log.contains("no prune this run: the last was at"),
        "{}",
        tail(&log)
    );
}
