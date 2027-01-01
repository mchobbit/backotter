//! The end of a run and its tags (`docs/design/bko-backup.md`, Run steps
//! 10, 12 and 14), over a test `Host` as `tests/run_whole.rs`'s (a corpus
//! dump, a tree in a temporary folder, a local store) with the real
//! rustic-bko and bko-holt, named by `BKO_BACKUP_TEST_RUSTIC` and
//! `BKO_BACKUP_TEST_HOLT`; without them the tests say so and pass.  No
//! root needed.
//!
//! A drive that drops out, found by each of the run's syncs in turn: exit
//! 1, never called checked before its tag change is on the drive, and the
//! run after it passes with what the drive kept; the same at the end of a
//! `check --repair`, the damage mark left.  A power cut inside a tag
//! change, which leaves the snapshot's old copy beside the new one: one
//! backup to `check`, `check --repair` and the next run, which forgets the
//! copy left over.  A third dump that fails: one more finding, tagged and
//! said with the others, a signal or not.  The list of the snapshots that
//! fails right after the save, or that a signal stops: step 10's findings
//! are tagged, and the saved snapshot is named.  The newest checked backup's
//! system.json not to be read: the state isn't given a `layouts-since` of
//! the run's own.

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start, check};
use bko_backup::rustic::{Cache, Repo, Rustic};
use bko_backup::snap;
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";

/// What the machine's `sync_target` says of a drive that dropped out.
const LOST: &str = "the backup drive at /mnt/b couldn't be synced: Input/output error (os error 5)";

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

fn private(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn private_dir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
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

/// Flips bytes in the middle of the biggest pack of REPO.
fn damage(repo: &Path) {
    let mut packs = Vec::new();
    for d in std::fs::read_dir(repo.join("data")).unwrap() {
        for p in std::fs::read_dir(d.unwrap().path()).unwrap() {
            let p = p.unwrap();
            packs.push((p.metadata().unwrap().len(), p.path()));
        }
    }
    let (_, p) = packs.into_iter().max().unwrap();
    let mut b = std::fs::read(&p).unwrap();
    let mid = b.len() / 2;
    for x in &mut b[mid..mid + 16] {
        *x ^= 0x55;
    }
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(p, b).unwrap();
}

/// When a signal comes in Run step 10.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Signal {
    Never,
    /// During the third dump.
    Dump,
    /// During the tag change, once it saved the new copy.
    Saved,
    /// The same, once it deleted the old one.
    Deleted,
}

struct Test {
    _tmp: TempDir,
    paths: Paths,
    drive: PathBuf,
    repo: PathBuf,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    /// Written in the tree once the backup read it.
    after_read: Vec<(PathBuf, Vec<u8>)>,
    /// The sync of a run's, counted from 1, that finds the drive gone:
    /// the one, since the kernel reports a lost write once.
    lost_at: Option<usize>,
    syncs: Cell<usize>,
    /// The repository's snapshot files at the last sync that passed: what
    /// a drive that dropped out after it is sure to have.
    kept: RefCell<BTreeMap<String, Vec<u8>>>,
    /// Every snapshot file a sync ever saw.
    seen: RefCell<BTreeMap<String, Vec<u8>>>,
    /// What the last check said.
    check_log: String,
    /// The LVM snapshots a run finds overflowed.
    overflowed: Vec<String>,
    /// The run's dumps so far; its third fails.
    dumps: usize,
    third_fails: bool,
    signal: Signal,
    stop: &'static AtomicBool,
}

impl Test {
    /// A machine whose layout is the corpus's NAME, set up with an empty
    /// repository; None without the tools.
    fn new(name: &str) -> Option<Test> {
        let tool = |var: &str| {
            let p = std::env::var_os(var).map(PathBuf::from);
            if p.is_none() {
                eprintln!("{var} is not set: the end of a run isn't tested");
            }
            p
        };
        let (rustic_bko, holt) = (
            tool("BKO_BACKUP_TEST_RUSTIC")?,
            tool("BKO_BACKUP_TEST_HOLT")?,
        );
        let tmp = TempDir::new("bkob-end");
        let tp = tmp.path().to_path_buf();
        let paths = Paths {
            state: tp.join("state"),
            logs: tp.join("logs"),
            bundle: tp.join("bundle"),
            cache: tp.join("cache/rustic"),
            work: tp.join("run/work"),
            pin: tp.join("run/machine"),
            hooks_pending: tp.join("run/backotter/hooks-pending"),
        };
        std::fs::create_dir_all(&paths.bundle).unwrap();
        let mut sums = String::new();
        for (from, name) in [
            (&rustic_bko, run::bundle::RUSTIC),
            (&holt, run::bundle::HOLT),
        ] {
            let to = paths.bundle.join(name);
            std::fs::copy(from, &to).unwrap();
            let sum = bko_holt::bytes::sha256_hex(&std::fs::read(&to).unwrap());
            sums = format!("{sums}{sum}  linux-amd64/{name}\n");
        }
        write(&paths.bundle.join(run::bundle::SUMS), sums.as_bytes());
        let drive = tp.join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        let store = Store::open(&drive, "2026-12-16T00:00:00Z").unwrap();
        let machine = store.machine(&InstallId::parse(ID).unwrap()).unwrap();
        for d in [&tp.join("run"), &paths.work, &paths.state] {
            private_dir(d);
        }
        private(&paths.state.join("password"), b"correct horse battery");
        private(
            &paths.state.join("install-id"),
            format!("{ID}\n").as_bytes(),
        );
        let t = Test {
            repo: machine.path().join("repo"),
            drive,
            layout: std::fs::read_to_string(format!(
                "{}/../holt/tests/corpus/{name}/src.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap(),
            header: [b"LUKS\xba\xbe\x00\x02".to_vec(), noise(7, 16384 - 8)].concat(),
            tree: tp.join("tree"),
            after_read: Vec::new(),
            lost_at: None,
            syncs: Cell::new(0),
            kept: RefCell::default(),
            seen: RefCell::default(),
            check_log: String::new(),
            overflowed: Vec::new(),
            dumps: 0,
            third_fails: false,
            signal: Signal::Never,
            stop: Box::leak(Box::new(AtomicBool::new(false))),
            paths,
            _tmp: tmp,
        };
        let cfg = t.rustic().init().unwrap();
        private(
            &t.paths.state.join("config.json"),
            format!(
                r#"{{"format": "bko-backup-config", "schema": 1,
                    "target": {{"kind": "local", "uuid": "{UUID}"}},
                    "repository_id": "{}", "disks": ["QM00001"], "asked_all": true}}"#,
                cfg.id
            )
            .as_bytes(),
        );
        write(&t.tree.join("etc/hostname"), b"debian13\n");
        write(&t.tree.join("srv/a"), &noise(1, 100_000));
        write(&t.tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"), b"efi");
        write(
            &t.tree.join("var/lib/dpkg/status"),
            b"Package: base-files\n",
        );
        Some(t)
    }

    fn rustic(&self) -> Rustic {
        Rustic::new(
            self.paths.rustic(),
            &self.paths.work.join("t"),
            self.paths.state.join("password"),
            Repo::local(&self.repo).unwrap(),
            Cache::None,
        )
        .unwrap()
    }

    /// BYTES as the bundle's rustic-bko.
    fn put_rustic(&self, bytes: &[u8]) {
        let to = self.paths.rustic();
        write(&to, bytes);
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sums = self.paths.bundle.join(run::bundle::SUMS);
        let at = format!("/{}", run::bundle::RUSTIC);
        let old = std::fs::read_to_string(&sums).unwrap();
        let new = old.lines().map(|l| {
            let sum = bko_holt::bytes::sha256_hex(bytes);
            let name = l.split_once("  ").unwrap().1;
            let sum = if l.ends_with(&at) { &sum } else { &l[..64] };
            format!("{sum}  {name}\n")
        });
        write(&sums, new.collect::<String>().as_bytes());
    }

    /// The repository's snapshot files.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(self.repo.join("snapshots"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().into_string().unwrap(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect()
    }

    /// The drive plugged in again after it dropped out: the snapshot files
    /// of the last sync that passed, none after it.
    fn plug_in_again(&self) {
        let dir = self.repo.join("snapshots");
        for name in self.files().into_keys() {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        for (name, bytes) in self.kept.borrow().iter() {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }

    /// The snapshot ID back, as a power cut leaves it: the copy with its
    /// new tags saved, the old one not yet deleted.
    fn put_back(&self, id: &str) {
        let seen = self.seen.borrow();
        std::fs::write(self.repo.join("snapshots").join(id), &seen[id]).unwrap();
    }

    /// A run: how it ended, its report, its result.json and its run.log.
    fn run(&mut self, dry_run: bool) -> (Result<usize, Stop>, Report, Value, String) {
        self.syncs.set(0);
        self.dumps = 0;
        self.stop.store(false, Ordering::SeqCst);
        let mut rep = Report::default();
        let done = run::run(
            self,
            &Options {
                dry_run,
                no_stick: true,
            },
            &mut rep,
        );
        eprintln!(
            "== run, the drive gone at sync {:?} of {}: {done:?}",
            self.lost_at,
            self.syncs.get()
        );
        let text = |name: &str| {
            rep.log.as_ref().map_or_else(String::new, |d| {
                std::fs::read_to_string(d.join(name)).unwrap()
            })
        };
        let result = bko_holt::json::parse(&text("result.json")).unwrap_or(Value::Null);
        let log = text("run.log");
        (done, rep, result, log)
    }

    fn check(&mut self, full: bool, repair: bool) -> Result<(), Stop> {
        self.syncs.set(0);
        let dir = self.paths.work.clone();
        let log = dir.join("check.log");
        let mut rep = Report::default();
        rep.log_to(std::fs::File::create(&log).unwrap(), dir);
        let done = check::check(self, full, repair, &mut rep);
        self.check_log = std::fs::read_to_string(log).unwrap();
        eprintln!("== check full={full} repair={repair}: {done:?}");
        done
    }

    /// A run that must pass.
    fn passes(&mut self) -> (Report, String) {
        let (done, rep, _, log) = self.run(false);
        assert_eq!(done, Ok(0), "{log}");
        (rep, log)
    }
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        Some(self.stop)
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap())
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
        self.dumps += 1;
        if self.dumps == 3 {
            if self.signal == Signal::Dump {
                self.stop.store(true, Ordering::SeqCst);
            }
            if self.third_fails {
                return Err(bko_holt::DumpError {
                    code: 1,
                    message: "lsblk was killed by signal 2".into(),
                    usage: false,
                    report_hint: false,
                });
            }
        }
        // As dump --keep-luks-header=all: one header kept in the run's
        // folder, named in storage.luks_headers.  The dumps after it (Run
        // steps 6 and 10) keep none.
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
        for (p, b) in self.after_read.drain(..) {
            write(&p, &b);
        }
        Vec::new()
    }

    fn snapshot_faults(&mut self) -> snap::lvm::Faults {
        // The backup is saved: a file more, or one gone, is the tag's.
        if [Signal::Saved, Signal::Deleted].contains(&self.signal) {
            let (dir, was) = (self.repo.join("snapshots"), self.files());
            let (deleted, stop) = (self.signal == Signal::Deleted, self.stop);
            std::thread::spawn(move || {
                for _ in 0..60_000 {
                    let now: Vec<String> = std::fs::read_dir(&dir)
                        .unwrap()
                        .map(|e| e.unwrap().file_name().into_string().unwrap())
                        .collect();
                    if deleted && was.keys().any(|k| !now.contains(k))
                        || !deleted && now.iter().any(|k| !was.contains_key(k))
                    {
                        return stop.store(true, Ordering::SeqCst);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
        }
        snap::lvm::Faults {
            overflowed: self.overflowed.clone(),
            ..Default::default()
        }
    }

    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            snap::listing::LISTING_MAX,
        )
    }

    fn package_marks(&mut self, paths: &[String]) -> BTreeMap<String, String> {
        snap::listing::package_marks(&self.tree, paths)
    }

    fn sync_target(&self) -> Option<String> {
        let n = self.syncs.get() + 1;
        self.syncs.set(n);
        if self.lost_at == Some(n) {
            return Some(LOST.into());
        }
        // Once the drive is gone, a sync that passes keeps nothing.
        if self.lost_at.is_none_or(|at| n < at) {
            *self.kept.borrow_mut() = self.files();
            self.seen.borrow_mut().extend(self.files());
        }
        None
    }
}

/// The drive drops out (a loose cable) and one of the run's syncs finds
/// it, each in turn: the run fails and says why, in result.json too; its
/// snapshot is called checked, and older ones forgotten, only once a sync
/// passed with `bko-unchecked` off it; and the run after, the drive back
/// with what it kept, passes.
#[test]
fn a_failed_sync_fails_the_run() {
    let Some(mut t) = Test::new("debian13-4kn") else {
        return;
    };
    let (rep, _) = t.passes();
    assert!(rep.checked);
    let last = t.syncs.get();
    for at in 1..last {
        write(
            &t.tree.join(format!("srv/{at}")),
            &noise(100 + at as u64, 50_000),
        );
        t.lost_at = Some(at);
        let (done, rep, result, log) = t.run(false);
        let e = done.expect_err("the drive couldn't be synced");
        assert_eq!((e.exit, e.code), (Exit::Failed, "sync_failed"), "{e:?}");
        assert!(e.text.contains(LOST), "{e:?}");
        assert_eq!(result.get_u64("exit"), Some(1), "{result:?}");
        assert_eq!(result.get_str("code"), Some("sync_failed"), "{result:?}");
        assert_eq!(
            result.get_str("text"),
            Some(e.text.as_str()),
            "the reason in result.json"
        );
        let id = rep.id.clone().unwrap();
        let checked_on_drive =
            t.kept.borrow().contains_key(&id) && rep.first_id.as_ref() != Some(&id);
        assert_eq!(rep.checked, checked_on_drive, "sync {at}: {e:?}");
        assert_eq!(result.get_bool("checked"), Some(rep.checked));
        assert_eq!(log.contains("forget: "), rep.checked, "{log}");
        t.lost_at = None;
        t.plug_in_again();
        t.passes();
    }
    // The last sync is for the log just copied, the result written: the
    // run stands, the failure in the log here.
    t.lost_at = Some(last);
    let (_, log) = t.passes();
    assert!(log.contains(LOST), "{log}");
    // A run that failed keeps its own reason, the sync's beside it.
    t.lost_at = Some(1);
    t.after_read = vec![(t.tree.join("boot/efi/EFI/BOOT/new.efi"), b"x".to_vec())];
    let (done, _, result, _) = t.run(false);
    let e = done.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "inconsistent"), "{e:?}");
    let said = result.arr_at(&["said"]);
    assert!(
        said.iter()
            .any(|l| l.as_str().is_some_and(|l| l.contains(LOST))),
        "{said:?}"
    );
    // A dry run writes nothing to the drive.
    let (done, rep, _, _) = t.run(true);
    assert_eq!(done, Ok(0));
    assert!(rep.said.iter().any(|l| l.contains(LOST)), "{:?}", rep.said);
}

/// The newest checked backup's system.json can't be read, and no other says
/// since when the backups hold their layout: a run that passes doesn't write
/// its own time for it, and the run after it, which can read that one, finds
/// the first backup's.
#[test]
fn an_unread_backup_keeps_the_layouts_since() {
    let Some(mut t) = Test::new("debian13-4kn") else {
        return;
    };
    let file = t.paths.state.join("layouts-since");
    let since = || std::fs::read_to_string(&file).ok();
    t.passes();
    let first = since().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let second = t.passes().0.id.unwrap();
    // One that stays unchecked: the newest, which a run reads to start.
    t.lost_at = Some(1);
    assert!(t.run(false).0.is_err());
    t.lost_at = None;
    std::fs::remove_file(&file).unwrap();
    // (Step 14 may have saved the second anew.)
    let snaps = t.rustic().snapshots().unwrap();
    let now = snaps
        .iter()
        .find(|s| s.id == second || s.original.as_ref() == Some(&second));
    let bad = now.unwrap().id.clone();
    let real = t.paths.rustic();
    let aside = real.with_file_name("real");
    std::fs::rename(&real, &aside).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a; do case $a in {bad}:*) echo 'a bad sector' >&2; exit 1 ;; esac; done\nexec '{}' \"$@\"\n",
        aside.display()
    );
    t.put_rustic(script.as_bytes());
    let (rep, _) = t.passes();
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains(&bad) && l.contains("isn't known now")),
        "{:?}",
        rep.said
    );
    assert_eq!(since(), None);
    t.put_rustic(&std::fs::read(&aside).unwrap());
    t.passes();
    assert_eq!(since(), Some(first));
}

/// The drive drops out at the end of a `check --repair`: the damage mark
/// stays (the drive may still have the bad pack, which the next backups
/// would reuse), and a second repair clears it.
#[test]
fn a_repair_that_cant_be_synced_keeps_the_mark() {
    let Some(mut t) = Test::new("debian13-4kn") else {
        return;
    };
    t.passes();
    damage(&t.repo);
    let mark = t.paths.state.join("damaged");
    assert_eq!(t.check(true, false).unwrap_err().exit, Exit::Damaged);
    assert!(mark.exists());
    t.lost_at = Some(1);
    let e = t.check(false, true).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "sync_failed"), "{e:?}");
    assert!(e.text.contains(LOST), "{e:?}");
    assert!(mark.exists());
    t.lost_at = None;
    assert_eq!(t.check(false, true), Ok(()));
    assert!(!mark.exists());
    t.passes();
}

/// The power cut while `bko-unchecked` came off a snapshot: its old copy
/// is there beside the checked one.  A damaged pack found then is repaired
/// at the first try, both copies tagged; and the next run forgets the copy
/// left over, never the one that stands, and counts one backup.
#[test]
fn a_cut_tag_change_leaves_one_backup() {
    let Some(mut t) = Test::new("debian13-4kn") else {
        return;
    };
    let ids = |t: &Test| -> Vec<String> {
        let mut v: Vec<String> = t.files().into_keys().collect();
        v.sort();
        v
    };
    let (rep, _) = t.passes();
    let (old, now) = (rep.first_id.unwrap(), rep.id.unwrap());
    t.put_back(&old);
    assert_eq!(ids(&t).len(), 2);
    assert_eq!(t.check(true, false), Ok(()));
    let said = "reading all the data of 1 snapshot(s)";
    assert!(t.check_log.contains(said), "{}", t.check_log);
    damage(&t.repo);
    assert_eq!(t.check(true, false).unwrap_err().exit, Exit::Damaged);
    assert_eq!(t.check(false, true), Ok(()));
    let said = " 1 snapshot(s) tagged bko-damaged";
    assert!(t.check_log.contains(said), "{}", t.check_log);
    let snaps = t.rustic().snapshots().unwrap();
    assert_eq!(snaps.len(), 2, "{snaps:?}");
    for s in &snaps {
        assert_eq!(s.original.as_ref(), Some(&old));
        assert!(
            s.has_tag("bko-damaged") && s.has_tag("bko-unchecked"),
            "{s:?}"
        );
        assert_ne!(s.id, now);
    }
    // The next run: of the two damaged copies one is left for the next due
    // prune's check, as any damaged snapshot is.
    let (rep, log) = t.passes();
    let snaps = t.rustic().snapshots().unwrap();
    assert_eq!(snaps.len(), 2, "{log}");
    assert_eq!(snaps.iter().filter(|s| s.has_tag("bko-damaged")).count(), 1);
    // The cut again, the repository whole: the checked copy stays.
    let (old, now) = (rep.first_id.unwrap(), rep.id.unwrap());
    t.put_back(&old);
    let (rep, log) = t.passes();
    let after = ids(&t);
    assert!(after.contains(&now) && !after.contains(&old), "{log}");
    assert!(after.contains(rep.id.as_ref().unwrap()));
    let forgot: Vec<&String> = rep.said.iter().filter(|l| l.contains("forgot ")).collect();
    assert_eq!(forgot.len(), 1, "{:?}", rep.said);
    assert!(
        forgot[0].contains("forgot 1 snapshot(s) left over"),
        "{forgot:?}"
    );
}

/// Step 10 found an LVM snapshot overflowed and the boot file system
/// changed, then its third dump fails: the snapshot is tagged with all
/// three and the run says all three.  A signal, whenever it comes (it may
/// be what killed the dump's tool), ends the run once the tags are
/// written, as without them the snapshot would be kept for good; with
/// nothing found too, it names the snapshot saved.
#[test]
fn a_failed_third_dump_is_one_more_finding() {
    let Some(mut t) = Test::new("biglinux") else {
        return;
    };
    t.passes();
    assert_eq!(t.dumps, 3, "its btrfs is read live");
    for (n, (found, fails, signal)) in [
        (true, true, Signal::Never),
        (false, true, Signal::Never),
        (true, true, Signal::Dump),
        (false, true, Signal::Dump),
        (true, false, Signal::Dump),
        (false, false, Signal::Dump),
        (true, false, Signal::Saved),
        (true, false, Signal::Deleted),
    ]
    .into_iter()
    .enumerate()
    {
        let case = format!("found {found}, the dump fails {fails}, signal {signal:?}");
        eprintln!("== {case}");
        let mut tags = Vec::new();
        let mut why = Vec::new();
        if found {
            t.overflowed = vec!["LVM snapshot vg/bko-backup-20261221-101500.0 of vg/srv".into()];
            t.after_read = vec![(t.tree.join(format!("boot/efi/new{n}")), b"x".to_vec())];
            tags.extend(["inconsistent:overflow", "inconsistent:boot"]);
            why.extend([
                "vg/bko-backup-20261221-101500.0 of vg/srv overflowed",
                "the boot file system /boot/efi changed",
            ]);
        }
        if fails {
            tags.push("inconsistent:layout");
            // (A signal the dump took is the run's: `dump_failed`.)
            why.push(if signal == Signal::Dump {
                "the layout couldn't be read a third time (stopped by a signal)"
            } else {
                "the layout couldn't be read a third time (bko-holt dump: lsblk was killed by signal 2)"
            });
        }
        (t.third_fails, t.signal) = (fails, signal);
        let (done, rep, result, log) = t.run(false);
        (t.third_fails, t.signal) = (false, Signal::Never);
        t.overflowed.clear();
        let e = done.expect_err(&case);
        let code = if signal == Signal::Never {
            "inconsistent"
        } else {
            why.push("stopped by a signal");
            "interrupted"
        };
        assert_eq!((e.exit, e.code), (Exit::Failed, code), "{case}: {e:?}");
        for w in why {
            assert!(e.text.contains(w), "{case}: {w}: {e:?}");
        }
        let stays = format!("{} stays bko-unchecked", rep.snapshot_words());
        assert!(e.text.ends_with(&stays), "{case}: {stays}: {e:?}");
        assert_eq!(result.get_str("text"), Some(e.text.as_str()), "{case}");
        // Tagged, each copy of it, and the result's ID one of them.
        let first = rep.first_id.unwrap();
        let mut snaps = t.rustic().snapshots().unwrap();
        snaps.retain(|s| s.first_id() == first);
        assert!(
            snaps.iter().any(|s| Some(&s.id) == rep.id.as_ref()),
            "{log}"
        );
        for s in &snaps {
            let mut want = [&tags[..], &["bko-backup", "bko-unchecked"]].concat();
            let mut has: Vec<&str> = s.tags.iter().map(String::as_str).collect();
            want.sort_unstable();
            has.sort_unstable();
            assert_eq!(has, want, "{case}: {log}");
        }
    }
    t.passes();
}

/// The first list of the snapshots after the save fails (a server's
/// hiccup), or a signal stops it: what step 10 found is said all the same,
/// and tagged after a signal (a hiccup there is the tag change's own, and
/// said); with nothing found the run names the snapshot it saved, with a
/// signal's own code.
#[test]
fn a_failed_list_after_the_save_hides_nothing() {
    let Some(mut t) = Test::new("debian13-4kn") else {
        return;
    };
    let real = std::env::var("BKO_BACKUP_TEST_RUSTIC").unwrap();
    let (saved, listing) = (t.drive.join("../saved"), t.drive.join("../listing"));
    let script = format!(
        "#!/bin/sh
case \" $* \" in
*' --help '*) ;; # (The version check's.)
*' backup '*) {real} \"$@\" && : >{saved}; exit ;;
*' snapshots '*) if [ -e {saved} ]; then
    /bin/rm {saved}; : >{listing}
    [ ! -e {listing}.hangs ] || exec /bin/sleep 600
    echo '[ERROR] the server hiccuped' >&2; exit 1
fi ;;
esac
exec {real} \"$@\"
",
        saved = saved.display(),
        listing = listing.display(),
    );
    t.put_rustic(script.as_bytes());
    let hangs = t.drive.join("../listing.hangs");
    for (n, (found, signal)) in [(true, true), (true, false), (false, true), (false, false)]
        .into_iter()
        .enumerate()
    {
        let case = format!("found {found}, signal {signal}");
        eprintln!("== {case}");
        let mut tags = vec!["bko-backup", "bko-unchecked"];
        if found {
            t.overflowed = vec!["LVM snapshot vg/bko-backup-20261221-101500.0 of vg/srv".into()];
            t.after_read = vec![(t.tree.join(format!("boot/efi/new{n}")), b"x".to_vec())];
            if signal {
                tags.extend(["inconsistent:boot", "inconsistent:overflow"]);
            }
        }
        for f in [&listing, &hangs] {
            let _ = std::fs::remove_file(f);
        }
        if signal {
            write(&hangs, b"");
            let (listing, stop) = (listing.clone(), t.stop);
            std::thread::spawn(move || {
                for _ in 0..60_000 {
                    if listing.exists() {
                        return stop.store(true, Ordering::SeqCst);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
        }
        let (done, rep, result, log) = t.run(false);
        t.overflowed.clear();
        let e = done.expect_err(&case);
        let (code, why) = match (found, signal) {
            (_, true) => ("interrupted", "stopped by a signal"),
            (true, _) => ("inconsistent", "the server hiccuped"),
            _ => ("readback_failed", "the server hiccuped"),
        };
        assert_eq!((e.exit, e.code), (Exit::Failed, code), "{case}: {e:?}");
        let stays = format!("{} stays bko-unchecked", rep.snapshot_words());
        assert!(e.text.contains(why) && e.text.ends_with(&stays), "{e:?}");
        let boot = "the boot file system /boot/efi changed";
        assert_eq!(e.text.contains(boot), found, "{e:?}");
        assert!(!e.text.contains("nothing saved"), "{e:?}");
        assert_eq!(result.get_str("code"), Some(code), "{case}");
        let snaps = t.rustic().snapshots().unwrap();
        let s = snaps.iter().find(|s| Some(&s.id) == rep.id.as_ref());
        let mut has: Vec<&str> = s.unwrap().tags.iter().map(String::as_str).collect();
        has.sort_unstable();
        assert_eq!(has, tags, "{case}: {log}");
    }
    t.put_rustic(&std::fs::read(real).unwrap());
    t.passes();
}
