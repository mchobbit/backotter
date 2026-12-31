//! What "checked" promises of the drive (docs/design/bko-backup.md, Run
//! steps 11 and 13, `check --repair`): whole runs and checks over a test
//! `Host` as `tests/run_whole.rs`'s (a corpus dump, a tree in a temporary
//! folder, a local store), its drive one that can fail, with the real
//! rustic-bko and bko-holt, named by `BKO_BACKUP_TEST_RUSTIC` and
//! `BKO_BACKUP_TEST_HOLT`; without them each test says so and passes.  Not
//! as root: a pack rustic-bko can't read is one with no right to read it.
//!
//! A bad sector under an old data pack: damage, and `check --repair` takes
//! the pack out; one more that can't be read for another reason: no repair;
//! the newest backup's own packs lost: the repair works all the same; the
//! only backup's trees lost, and the repair stopped: the next finishes it;
//! the index files lost, all or the one that names data packs alone: the
//! repair makes them anew first; a leftover pack in no index beside a
//! damaged one: no bar; an index or snapshot file gone bad after this machine cached it: seen;
//! nothing read back from memory; the next seventh of the old packs read
//! by each good run; what `prune` goes by, the drive's;
//! a pack that reads the second time: no finding; a drive that doesn't
//! answer: exit 1, nothing marked, nothing moved.

#![allow(
    clippy::too_many_lines,
    reason = "one run after another, as a machine makes them"
)]

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start, check};
use bko_backup::rustic::local::{Drive, LocalDrive, PackRead};
use bko_backup::rustic::{Cache, ReadData, Repo, Rustic, TagChange};
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID_A: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const EIO: &str = "Input/output error (os error 5)";

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

fn private_dir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
    mode(p, 0o700);
}

fn private(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    mode(p, 0o600);
}

/// What the drive does wrong.
#[derive(Default)]
struct Faults {
    /// The packs under a bad sector (whole IDs).
    bad: Vec<String>,
    /// The packs it gives when they are read once more.
    late: Vec<String>,
    /// Why it doesn't answer.
    dead: Option<String>,
    /// Why it can't be synced.
    unsynced: Option<String>,
}

struct Faulty {
    drive: LocalDrive,
    repo: PathBuf,
    calls: PathBuf,
    faults: Rc<RefCell<Faults>>,
}

impl Drive for Faulty {
    /// Noted among rustic-bko's calls.
    fn fresh(&self) -> Result<(), String> {
        use std::io::Write;
        let mut calls = std::fs::OpenOptions::new()
            .append(true)
            .open(&self.calls)
            .unwrap();
        writeln!(calls, "fresh").unwrap();
        match &self.faults.borrow().unsynced {
            Some(e) => Err(e.clone()),
            None => self.drive.fresh(),
        }
    }

    fn read_pack(&self, id: &str) -> PackRead {
        let f = self.faults.borrow();
        if f.bad.iter().any(|b| b == id) {
            return PackRead::Lost(EIO.into());
        }
        if f.late.iter().any(|b| b == id) {
            mode(&pack_at(&self.repo, id), 0o600);
        }
        self.drive.read_pack(id)
    }

    fn answers(&self) -> Result<(), String> {
        match &self.faults.borrow().dead {
            Some(e) => Err(e.clone()),
            None => self.drive.answers(),
        }
    }
}

struct Test {
    paths: Paths,
    drive: PathBuf,
    repo: PathBuf,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    /// rustic-bko's calls, one a line.
    calls: PathBuf,
    faults: Rc<RefCell<Faults>>,
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        None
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

    fn drive(&self, repo: &Path) -> Box<dyn Drive> {
        Box::new(Faulty {
            drive: LocalDrive::new(repo),
            repo: repo.to_path_buf(),
            calls: self.calls.clone(),
            faults: Rc::clone(&self.faults),
        })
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
}

/// A machine set up in TMP, its repository made and one run checked; None
/// without the tools, or as root.
fn machine(tmp: &TempDir) -> Option<Test> {
    let tool = |var: &str| {
        let p = std::env::var_os(var).map(PathBuf::from);
        if p.is_none() {
            eprintln!("{var} is not set: not tested");
        }
        p
    };
    let rustic_bko = tool("BKO_BACKUP_TEST_RUSTIC")?;
    let holt = tool("BKO_BACKUP_TEST_HOLT")?;
    if bko_holt::sys::euid() == 0 {
        eprintln!("root reads every file: not tested");
        return None;
    }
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
    // rustic-bko's calls noted, bko-holt's among them: whether the
    // environment takes the cache away, then its arguments.
    let calls = tp.join("calls");
    let noted = tp.join("noted");
    write(
        &noted,
        format!(
            "#!/bin/sh\necho \"${{RUSTIC_NO_CACHE-}} $*\" >> {}\nexec {} \"$@\"\n",
            calls.display(),
            rustic_bko.display()
        )
        .as_bytes(),
    );
    let mut sums = String::new();
    for (from, name) in [(&noted, run::bundle::RUSTIC), (&holt, run::bundle::HOLT)] {
        // By another process: one this test had open for writing can't be
        // run while another test's fork holds it (ETXTBSY).
        let to = paths.bundle.join(name);
        let made = std::process::Command::new("cp")
            .args([from, &to])
            .status()
            .unwrap();
        assert!(made.success());
        mode(&to, 0o755);
        let sum = bko_holt::bytes::sha256_file(&to).unwrap();
        sums = format!("{sums}{sum}  linux-amd64/{name}\n");
    }
    write(&paths.bundle.join(run::bundle::SUMS), sums.as_bytes());
    let drive = tp.join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let store = Store::open(&drive, "2026-12-16T00:00:00Z").unwrap();
    let m = store.machine(&InstallId::parse(ID_A).unwrap()).unwrap();
    private_dir(&paths.state);
    private_dir(&paths.work);
    private(&paths.state.join("password"), PW.as_bytes());
    private(
        &paths.state.join("install-id"),
        format!("{ID_A}\n").as_bytes(),
    );
    let mut header = b"LUKS\xba\xbe\x00\x02".to_vec();
    header.extend(noise(7, 16384 - 8));
    let mut t = Test {
        repo: m.path().join("repo"),
        layout: std::fs::read_to_string(format!(
            "{}/../holt/tests/corpus/debian13-4kn/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
        header,
        tree: tp.join("tree"),
        calls,
        faults: Rc::default(),
        paths,
        drive,
    };
    let cfg = rustic(&t).init().unwrap();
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
    write(&t.tree.join("srv/data/a"), &noise(1, 300_000));
    write(
        &t.tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"),
        &noise(6, 4096),
    );
    passes(&mut t);
    Some(t)
}

fn run(t: &mut Test) -> (Result<usize, Stop>, Report) {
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
    (done, rep)
}

/// A run that must pass; what it said.
fn passes(t: &mut Test) -> Vec<String> {
    let (d, rep) = run(t);
    assert_eq!(
        run::decide::exit_of(&d),
        Exit::Checked,
        "{d:?} {:?}",
        rep.said
    );
    rep.said
}

/// A run that must stop with CODE; its text.
fn stops(t: &mut Test, exit: Exit, code: &str) -> String {
    let (d, rep) = run(t);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (exit, code), "{e:?} {:?}", rep.said);
    e.text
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

/// A check that must fail with CODE; its text.
fn fails(t: &mut Test, full: bool, repair: bool, exit: Exit, code: &str) -> String {
    let e = check(t, full, repair).unwrap_err();
    assert_eq!((e.exit, e.code), (exit, code), "{e:?}");
    e.text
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

fn pack_at(repo: &Path, id: &str) -> PathBuf {
    repo.join("data").join(&id[..2]).join(id)
}

/// The packs the index names, of TYPE (`Data`, `Tree`).
fn packs(t: &Test, tpe: &str) -> Vec<String> {
    let r = rustic(t);
    let argv = r.argv(&["list".into(), "indexpacks".into()]).unwrap();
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
        .filter(|l| l.starts_with(&format!("{tpe} ")))
        .map(|l| {
            l.split_whitespace()
                .nth(1)
                .unwrap()
                .trim_start_matches("PackId(")
                .trim_end_matches(')')
                .to_string()
        })
        .collect()
}

/// The packs of TYPE a run of T adds.
fn added(t: &mut Test, tpe: &str) -> Vec<String> {
    let before = packs(t, tpe);
    passes(t);
    let mut now = packs(t, tpe);
    now.retain(|p| !before.contains(p));
    assert!(!now.is_empty());
    now
}

/// A file N of its own (SEED's bytes) backed up: the data pack the run
/// wrote it in.
fn backed_up(t: &mut Test, n: &str, seed: u64) -> String {
    let before = packs(t, "Data");
    write(&t.tree.join("srv/data").join(n), &noise(seed, 200_000));
    passes(t);
    packs(t, "Data")
        .into_iter()
        .filter(|p| !before.contains(p))
        .max_by_key(|p| std::fs::metadata(pack_at(&t.repo, p)).unwrap().len())
        .unwrap()
}

/// One more backup made, forgotten and pruned: its packs are still there,
/// and marked for deletion in the index.
fn marked_pack(t: &mut Test) {
    let r = rustic(t);
    let kept = r.snapshots().unwrap();
    let gone = backed_up(t, "gone", 17);
    std::fs::remove_file(t.tree.join("srv/data/gone")).unwrap();
    let mut ids: Vec<String> = r.snapshots().unwrap().into_iter().map(|s| s.id).collect();
    ids.retain(|id| kept.iter().all(|k| k.id != *id));
    r.forget(&ids).unwrap();
    r.prune().unwrap();
    assert!(pack_at(&t.repo, &gone).exists());
    assert!(!packs(t, "Data").contains(&gone));
    assert!(r.unindexed_packs().unwrap().is_empty());
}

/// Flips bytes in the middle of P.
fn damage(p: &Path) {
    let mut b = std::fs::read(p).unwrap();
    let mid = b.len() / 2;
    for x in &mut b[mid..mid + 16] {
        *x ^= 0x55;
    }
    mode(p, 0o600);
    std::fs::write(p, b).unwrap();
}

/// The state's damage mark, as text; None without one.
fn mark(t: &Test) -> Option<String> {
    std::fs::read_to_string(t.paths.state.join("damaged")).ok()
}

/// Whether pack ID was moved out of the repository, and is kept.
fn taken_out(t: &Test, id: &str) -> bool {
    let kept = t.repo.with_file_name("damaged-packs").join(id).exists();
    assert_ne!(kept, pack_at(&t.repo, id).exists());
    kept
}

/// QA 12: a pack the drive can't give, twice, while it still answers, is
/// damaged as one with wrong bytes is, and there is a way out.
#[test]
fn a_bad_sector_is_damage() {
    let tmp = TempDir::new("bkob-qa12");
    let Some(mut t) = machine(&tmp) else { return };
    // Under an old data pack that today's files still use.
    let old = backed_up(&mut t, "old", 11);
    backed_up(&mut t, "new", 13);
    mode(&pack_at(&t.repo, &old), 0o000);
    t.faults.borrow_mut().bad = vec![old.clone()];
    let text = fails(&mut t, true, false, Exit::Damaged, "damaged");
    assert!(text.contains(&old), "{text}");
    assert!(mark(&t).unwrap().contains(&old));
    stops(&mut t, Exit::Damaged, "damaged");
    check(&mut t, false, true).unwrap();
    assert_eq!(mark(&t), None);
    assert!(taken_out(&t, &old));
    // The next run uploads what was in it again.
    let said = passes(&mut t);
    assert!(
        said.iter().any(|l| l.contains("read again whole")),
        "{said:?}"
    );
    check(&mut t, true, false).unwrap();
}

/// QA 13: a repair with a pack left that couldn't be read isn't one: the
/// mark stays, nothing is moved; what the drive lost goes with the corrupt
/// one.
#[test]
fn a_repair_leaves_no_pack_unread() {
    let tmp = TempDir::new("bkob-qa13");
    let Some(mut t) = machine(&tmp) else { return };
    let corrupt = backed_up(&mut t, "a", 11);
    let unread = backed_up(&mut t, "b", 13);
    backed_up(&mut t, "c", 15);
    damage(&pack_at(&t.repo, &corrupt));
    mode(&pack_at(&t.repo, &unread), 0o000);
    // Not the drive's word on the second.
    for _ in 0..2 {
        let text = fails(&mut t, false, true, Exit::Failed, "check_failed");
        assert!(text.contains(&unread) && text.contains("denied"), "{text}");
        assert!(mark(&t).unwrap().contains(&corrupt));
        assert!(!taken_out(&t, &corrupt) && !taken_out(&t, &unread));
    }
    // A bad sector under it.
    t.faults.borrow_mut().bad = vec![unread.clone()];
    check(&mut t, false, true).unwrap();
    assert_eq!(mark(&t), None);
    assert!(taken_out(&t, &corrupt) && taken_out(&t, &unread));
    passes(&mut t);
    check(&mut t, true, false).unwrap();
}

/// QA 14: the newest backup's own packs lost or corrupt, its system.json
/// in them: the checks go past it, a run stops at the damage mark, and the
/// repair ends it.
#[test]
fn the_newest_backups_own_data() {
    let tmp = TempDir::new("bkob-qa14");
    let Some(mut t) = machine(&tmp) else { return };
    let mended = |t: &mut Test, lost: &[String]| {
        let text = stops(t, Exit::Failed, "snapshot_read");
        assert!(text.contains("`bko-backup check --repair`"), "{text}");
        fails(t, true, false, Exit::Damaged, "damaged");
        stops(t, Exit::Damaged, "damaged");
        fails(t, false, false, Exit::Damaged, "damaged");
        check(t, false, true).unwrap();
        assert_eq!(mark(t), None);
        assert!(lost.iter().all(|p| !pack_at(&t.repo, p).exists()));
        passes(t);
        check(t, true, false).unwrap();
    };
    // Every byte of the first backup's data changed: no snapshot is left
    // to say whose repository this is.
    let first = packs(&t, "Data");
    for p in &first {
        let p = pack_at(&t.repo, p);
        let b: Vec<u8> = std::fs::read(&p).unwrap().iter().map(|x| !x).collect();
        mode(&p, 0o600);
        std::fs::write(&p, b).unwrap();
    }
    mended(&mut t, &first);
    assert!(first.iter().all(|p| taken_out(&t, p)));
    // The newest one's gone from the drive.
    write(&t.tree.join("srv/data/b"), &noise(3, 1000));
    let newest = added(&mut t, "Data");
    for p in &newest {
        std::fs::remove_file(pack_at(&t.repo, p)).unwrap();
    }
    mended(&mut t, &newest);
    // Its trees under bad sectors, this machine's cache empty: rustic-bko
    // stops at them and names no pack.
    write(&t.tree.join("srv/more/x"), b"a small new file\n");
    let trees = added(&mut t, "Tree");
    for p in &trees {
        mode(&pack_at(&t.repo, p), 0o000);
    }
    t.faults.borrow_mut().bad.clone_from(&trees);
    std::fs::remove_dir_all(&t.paths.cache).unwrap();
    mended(&mut t, &trees);
    assert!(trees.iter().all(|p| taken_out(&t, p)));
    // An older snapshot still says whose it is: in another machine's
    // folder it is refused.
    write(&t.tree.join("srv/data/c"), &noise(5, 1000));
    for p in added(&mut t, "Data") {
        std::fs::remove_file(pack_at(&t.repo, &p)).unwrap();
    }
    let other = ID_A.replace("0f1e", "0f1f");
    let folder = t.repo.parent().unwrap().to_path_buf();
    std::fs::rename(&folder, folder.with_file_name(&other)).unwrap();
    t.repo = folder.with_file_name(&other).join("repo");
    private(
        &t.paths.state.join("install-id"),
        format!("{other}\n").as_bytes(),
    );
    for repair in [false, true] {
        let text = fails(&mut t, false, repair, Exit::Refused, "another_machine");
        assert!(text.contains(ID_A), "{text}");
    }
}

/// The only backup's tree pack damaged, and the mark left as by a repair
/// stopped after its tags: every check of that backup stops at its missing
/// root tree, and the next repair finishes all the same.
#[test]
fn a_stopped_repair_of_the_only_backup() {
    let tmp = TempDir::new("bkob-stopped");
    let Some(mut t) = machine(&tmp) else { return };
    // The packs a prune marked are in no `list indexpacks`: no bar all the same.
    marked_pack(&mut t);
    let trees = packs(&t, "Tree");
    for p in &trees {
        damage(&pack_at(&t.repo, p));
    }
    fails(&mut t, true, false, Exit::Damaged, "damaged");
    let left = mark(&t).unwrap();
    check(&mut t, false, true).unwrap();
    assert_eq!(mark(&t), None);
    assert!(trees.iter().all(|p| taken_out(&t, p)));
    // The one snapshot, and whether it is tagged.
    let snaps = |t: &Test| -> Vec<(String, bool)> {
        let all = rustic(t).snapshots().unwrap();
        all.iter()
            .map(|s| (s.id.clone(), s.has_tag("bko-damaged")))
            .collect()
    };
    let before = snaps(&t);
    assert!(matches!(before[..], [(_, true)]), "{before:?}");
    let data = packs(&t, "Data");

    private(&t.paths.state.join("damaged"), left.as_bytes());
    stops(&mut t, Exit::Damaged, "damaged");
    check(&mut t, false, true).unwrap();
    assert_eq!(mark(&t), None);
    assert!(rustic(&t).unindexed_packs().unwrap().is_empty());
    assert_eq!((snaps(&t), packs(&t, "Data")), (before, data));
    passes(&mut t);
    check(&mut t, true, false).unwrap();
}

/// The index files lost and every pack there: one repair makes them anew,
/// and no backup is tagged for what only the index had lost.
#[test]
fn a_repair_makes_lost_index_files_anew() {
    let tmp = TempDir::new("bkob-noindex");
    let Some(mut t) = machine(&tmp) else { return };
    // Two backups: the policy forgets no unchecked one.
    let r = rustic(&t);
    let first = r.snapshots().unwrap()[0].id.clone();
    r.tag(&first, &TagChange::Add(vec!["bko-unchecked".into()]))
        .unwrap();
    backed_up(&mut t, "b", 13);
    marked_pack(&mut t);
    let ids = || -> Vec<String> { r.snapshots().unwrap().into_iter().map(|s| s.id).collect() };
    let files = || {
        let mut packs = r.list_packs().unwrap();
        packs.sort();
        packs
    };
    let before = (ids(), files());
    assert_eq!(before.0.len(), 2);
    let index = t.repo.join("index");
    std::fs::remove_dir_all(&index).unwrap();
    std::fs::create_dir(&index).unwrap();
    let id = r.cat_config().unwrap().id;
    let left = format!(r#"{{"repository_id": "{id}", "packs": [], "found": "x"}}"#);
    private(&t.paths.state.join("damaged"), left.as_bytes());
    stops(&mut t, Exit::Damaged, "damaged");
    check(&mut t, false, true).unwrap();
    // The same IDs: no tag has changed.
    assert_eq!((mark(&t), (ids(), files())), (None, before));
    assert!(r.check(&ids(), ReadData::All).unwrap().passed);
    check(&mut t, true, false).unwrap();
    passes(&mut t);
}

/// An old backup of many small files (yesterday's, checked), and a new one
/// without them; then the index file lost that names data packs alone.  The
/// old one's first ID; None without the tools.
fn lost_data_index(tmp: &TempDir) -> Option<(Test, String)> {
    let mut t = machine(tmp)?;
    let r = rustic(&t);
    let own = r.snapshots().unwrap()[0].clone();
    let bko_backup::rustic::Dumped::Bytes(sj) =
        r.dump(&own.id, "/.bko-holt/system.json", 1 << 20).unwrap()
    else {
        panic!("no system.json");
    };
    let system = tmp.path().join("system.json");
    write(&system, &sj);
    let past = tmp.path().join("past");
    for n in 0..60_000_u32 {
        write(
            &past.join(format!("srv/many/{}/{n}", n % 100)),
            format!("file {n} of the old backup").as_bytes(),
        );
    }
    let b = bko_backup::rustic::Backup {
        tree: past,
        host: own.hostname.clone(),
        tags: vec!["bko-backup".into()],
        globs: Vec::new(),
        add_files: vec![bko_backup::rustic::AddFile {
            at: "/.bko-holt/system.json".into(),
            file: system,
        }],
    };
    let mut args = b.args().unwrap();
    let time = bko_holt::report::rfc3339(u64::try_from(t.now() - 86_400).unwrap());
    args.insert(1, format!("--time={} {}+0000", &time[..10], &time[11..19]));
    let known = r.snapshots().unwrap();
    let out = std::process::Command::new(r.exe())
        .args(r.argv(&args).unwrap())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUSTIC_REPOSITORY", &t.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let mut now = r.snapshots().unwrap();
    now.retain(|s| known.iter().all(|k| k.id != s.id));
    // `backup` adds `bko-unchecked`: this one was checked.
    let old = r
        .tag(&now[0].id, &TagChange::Remove(vec!["bko-unchecked".into()]))
        .unwrap();
    assert!(!old.has_tag("bko-unchecked") && !old.has_tag("bko-damaged"));
    passes(&mut t);
    check(&mut t, true, false).unwrap();

    // The index file that names data packs alone: without it blobs are
    // missing, and no tree.
    let ids: Vec<String> = r.snapshots().unwrap().into_iter().map(|s| s.id).collect();
    let aside = tmp.path().join("aside");
    let found = std::fs::read_dir(t.repo.join("index")).unwrap().any(|f| {
        let f = f.unwrap().path();
        std::fs::rename(&f, &aside).unwrap();
        let c = r.check(&ids, ReadData::None).unwrap().findings;
        let data_alone = c.missing_blobs > 0 && c.missing_trees == 0;
        if !data_alone {
            std::fs::rename(&aside, &f).unwrap();
        }
        data_alone
    });
    assert!(found, "no index file names data packs alone");
    // Nothing is damaged, and `check --full` says that blobs are missing.
    let text = fails(&mut t, true, false, Exit::Failed, "check_failed");
    assert!(text.contains("is missing in index"), "{text}");
    assert_eq!(mark(&t), None);
    Some((t, old.first_id().to_string()))
}

/// The backup first saved as FIRST, and its tags.
fn old_one(t: &Test, first: &str) -> Option<Vec<String>> {
    let all = rustic(t).snapshots().unwrap();
    all.into_iter()
        .find(|s| s.first_id() == first)
        .map(|s| s.tags)
}

/// The prune made due, and what a run that passes says.
fn due_prune(t: &mut Test) -> Vec<String> {
    let id = rustic(t).cat_config().unwrap().id;
    let then = t.now() - 8 * 86_400;
    run::forget::record_prune(&t.paths.state, &id, then).unwrap();
    passes(t)
}

/// `check --repair` makes the index anew, and tags no backup for what only
/// the index lost: the old one is still there after the next due prune.
#[test]
fn a_repair_makes_a_lost_index_file_of_data_packs_anew() {
    let tmp = TempDir::new("bkob-nodata");
    let Some((mut t, first)) = lost_data_index(&tmp) else {
        return;
    };
    check(&mut t, false, true).unwrap();
    let tags = old_one(&t, &first).unwrap();
    assert!(!tags.iter().any(|g| g == "bko-damaged"), "{tags:?}");
    assert!(rustic(&t).unindexed_packs().unwrap().is_empty());
    let said = due_prune(&mut t);
    assert!(said.iter().any(|l| l.starts_with("pruned")), "{said:#?}");
    assert!(old_one(&t, &first).is_some(), "{said:#?}");
    check(&mut t, true, false).unwrap();
}

/// A backup tagged `bko-damaged` for what only the index lost outlives a due
/// prune, and `check --repair` makes it whole again.
#[test]
fn a_damaged_backup_stays_while_a_pack_is_in_no_index() {
    let tmp = TempDir::new("bkob-stays");
    let Some((mut t, first)) = lost_data_index(&tmp) else {
        return;
    };
    let r = rustic(&t);
    let all = r.snapshots().unwrap();
    let old = all.iter().find(|s| s.first_id() == first).unwrap();
    let damaged = TagChange::Add(vec!["bko-unchecked".into(), "bko-damaged".into()]);
    r.tag(&old.id, &damaged).unwrap();
    let said = due_prune(&mut t);
    assert!(old_one(&t, &first).is_some(), "{said:#?}");
    let why = "no prune can pass while these bko-damaged snapshot(s) are kept";
    assert!(said.iter().any(|l| l.contains(why)), "{said:#?}");
    let why = " pack(s) that the index doesn't name: kept; `bko-backup check --repair`";
    let logs = std::fs::read_dir(&t.paths.logs).unwrap();
    let mut logs = logs.map(|d| std::fs::read_to_string(d.unwrap().path().join("run.log")));
    assert!(logs.any(|l| l.is_ok_and(|l| l.contains(why))));

    check(&mut t, false, true).unwrap();
    assert!(r.unindexed_packs().unwrap().is_empty());
    let said = due_prune(&mut t);
    assert!(said.iter().any(|l| l.starts_with("pruned")), "{said:#?}");
    assert!(old_one(&t, &first).is_some(), "{said:#?}");
}

/// A pack that a backup cut short left, unreadable and in no index, beside a
/// damaged one: the repair ends, also when it was stopped before its tags.
#[test]
fn a_leftover_pack_doesnt_stop_a_repair() {
    for stopped in [false, true] {
        let tmp = TempDir::new("bkob-leftover");
        let Some(mut t) = machine(&tmp) else { return };
        let old = backed_up(&mut t, "old", 11);
        backed_up(&mut t, "new", 13);
        let leftover = "5a".repeat(32);
        write(&pack_at(&t.repo, &leftover), &noise(19, 5000));
        damage(&pack_at(&t.repo, &old));
        fails(&mut t, true, false, Exit::Damaged, "damaged");
        if stopped {
            // As the repair leaves it once the pack is out of the index.
            let kept = t.repo.with_file_name("damaged-packs");
            private_dir(&kept);
            std::fs::rename(pack_at(&t.repo, &old), kept.join(&old)).unwrap();
            rustic(&t).repair_index().unwrap();
        }
        assert!(mark(&t).unwrap().contains(&old));
        check(&mut t, false, true).unwrap();
        assert_eq!(mark(&t), None);
        assert_eq!(rustic(&t).unindexed_packs().unwrap(), [leftover]);
        let all = rustic(&t).snapshots().unwrap();
        assert!(all.iter().any(|s| s.has_tag("bko-damaged")), "{all:?}");
        passes(&mut t);
        check(&mut t, true, false).unwrap();
    }
}

/// QA 15: what the checks read is the drive's, never this machine's cache:
/// an index or snapshot file that went bad there, at the same size, after
/// it was cached.
#[test]
fn a_bad_index_file_is_seen() {
    let tmp = TempDir::new("bkob-qa15");
    let Some(mut t) = machine(&tmp) else { return };
    write(&t.tree.join("srv/data/b"), &noise(3, 1000));
    passes(&mut t);
    // The cache for the backup, and none for its read-back, bko-holt's
    // calls the last of it.
    let calls = std::fs::read_to_string(&t.calls).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    let at = |what: &str| calls.iter().rposition(|l| l.contains(what)).unwrap();
    assert!(calls[at(" backup --json")].contains(" --cache-dir "));
    let read = &calls[at(" check ")..=at("/bko-holt-profile.")];
    assert!(read.iter().any(|l| l.contains(" dump ")), "{read:#?}");
    assert!(read.iter().any(|l| l.starts_with("true ")), "{read:#?}");
    for l in read {
        assert!(l.contains(" --no-cache ") || l.starts_with("true "), "{l}");
    }

    for (kind, code) in [("index", "check_failed"), ("snapshots", "snapshots")] {
        let first = std::fs::read_dir(t.repo.join(kind))
            .unwrap()
            .map(|e| e.unwrap().path())
            .min_by_key(|p| p.metadata().unwrap().modified().unwrap())
            .unwrap();
        let whole = std::fs::read(&first).unwrap();
        damage(&first);
        for (full, repair) in [(false, false), (true, false), (false, true)] {
            fails(&mut t, full, repair, Exit::Failed, code);
        }
        stops(&mut t, Exit::Failed, "readback_failed");
        // No pack is damaged.
        assert_eq!(mark(&t), None);
        std::fs::write(&first, whole).unwrap();
        check(&mut t, true, false).unwrap();
        passes(&mut t);
    }
}

/// QA 16: what a run wrote is read back from the drive, never from the
/// memory it was written through, and a drive that can't be synced fails
/// the check.
#[test]
fn nothing_is_read_back_from_memory() {
    let tmp = TempDir::new("bkob-qa16");
    let Some(mut t) = machine(&tmp) else { return };
    write(&t.tree.join("srv/data/b"), &noise(3, 1000));
    std::fs::write(&t.calls, "").unwrap();
    passes(&mut t);
    check(&mut t, false, true).unwrap();
    let calls = std::fs::read_to_string(&t.calls).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    let saved = calls
        .iter()
        .position(|l| l.contains(" backup --json"))
        .unwrap();
    // The read-back's list of snapshots; then its check, and each other
    // that reads packs.
    let after = calls[saved..].iter().position(|l| *l == "fresh").unwrap();
    assert!(calls[saved + after + 1].contains(" snapshots "));
    let reads: Vec<usize> = (0..calls.len())
        .filter(|i| calls[*i].contains(" check --read-data"))
        .collect();
    assert!(reads.len() >= 2, "{calls:#?}");
    for i in reads {
        assert_eq!(calls[i - 1], "fresh", "{}", calls[i]);
    }
    // The repair's: its list of snapshots, and what it tags by.
    let repair = calls.iter().rposition(|l| l.contains(" --help")).unwrap();
    let repair = &calls[repair..];
    let list = repair
        .iter()
        .position(|l| l.contains(" snapshots "))
        .unwrap();
    assert!(repair[..list].contains(&"fresh"), "{repair:#?}");
    let last = repair.iter().rposition(|l| *l == "fresh").unwrap();
    let tagging = |l: &&str| l.contains(" check ") && !l.contains("--read-data");
    assert!(!repair[..last].iter().any(tagging), "{repair:#?}");
    assert!(repair[last..].iter().any(tagging), "{repair:#?}");

    let e = "syncfs: Input/output error (os error 5)";
    t.faults.borrow_mut().unsynced = Some(e.into());
    let text = stops(&mut t, Exit::Failed, "readback_failed");
    assert!(text.contains(e) && text.contains("bko-unchecked"), "{text}");
    for (full, repair) in [(false, false), (true, false), (false, true)] {
        let text = fails(&mut t, full, repair, Exit::Failed, "check_failed");
        assert!(text.contains(e), "{text}");
    }
    assert_eq!(mark(&t), None);
    t.faults.borrow_mut().unsynced = None;
    passes(&mut t);
}

/// QA 15, 16 and 18: `prune` pays a read owed, and chooses what goes, from
/// the drive's own files, as a run's read-back does; only then does it use
/// the cache again.
#[test]
fn a_prune_goes_by_the_drive() {
    let tmp = TempDir::new("bkob-qa18");
    let Some(mut t) = machine(&tmp) else { return };
    let prune = |t: &mut Test| {
        std::fs::write(&t.calls, "").unwrap();
        let done = run::prune::prune(t, false, &mut Report::default());
        eprintln!("== prune: {done:?}");
        let calls = std::fs::read_to_string(&t.calls).unwrap();
        (done, calls.lines().map(str::to_string).collect::<Vec<_>>())
    };
    let r = rustic(&t);
    let id = r.snapshots().unwrap().pop().unwrap().id;
    r.tag(&id, &TagChange::Add(vec!["bko-read-owed".into()]))
        .unwrap();
    private(&t.paths.state.join("read-all"), b"");
    let (done, calls) = prune(&mut t);
    done.unwrap();
    let from = calls.iter().position(|l| l == "fresh").unwrap();
    let to = calls.iter().position(|l| l.contains(" prune ")).unwrap();
    let read = &calls[from..to];
    for what in [" check --read-data ", " tag ", " snapshots "] {
        assert!(read.iter().any(|l| l.contains(what)), "{what}: {calls:#?}");
    }
    assert!(read[read.len() - 1].contains(" snapshots "), "{calls:#?}");
    for l in read {
        assert!(l == "fresh" || l.contains(" --no-cache "), "{l}");
    }
    assert!(calls[to].contains(" --cache-dir "), "{}", calls[to]);

    let e = "syncfs: Input/output error (os error 5)";
    t.faults.borrow_mut().unsynced = Some(e.into());
    let (done, calls) = prune(&mut t);
    let stop = done.unwrap_err();
    assert_eq!((stop.exit, stop.code), (Exit::Failed, "sync_failed"));
    assert!(stop.text.contains(e), "{stop:?}");
    assert!(!calls.iter().any(|l| l.contains(" prune ")), "{calls:#?}");
}

/// QA 17: each good run reads the next seventh of the old packs, whatever
/// the day.
#[test]
fn each_good_run_reads_the_next_share() {
    let tmp = TempDir::new("bkob-qa17");
    let Some(mut t) = machine(&tmp) else { return };
    let file = t.paths.state.join("read-share");
    // The first run read all: no share yet.
    assert!(!file.exists());
    // The share the last run's check was given.
    let read = |t: &Test| -> u32 {
        let calls = std::fs::read_to_string(&t.calls).unwrap();
        let given = "--read-data-subset=";
        let l = calls.lines().rev().find(|l| l.contains(given)).unwrap();
        let (_, n) = l.split_once(given).unwrap();
        n.split_once("/7").unwrap().0.parse().unwrap()
    };
    let today = |t: &Test| run::decide::iso_weekday(t.now());
    let after = |n: u32| n % 7 + 1;
    // None recorded: the weekday's.
    let day = today(&t);
    passes(&mut t);
    let first = read(&t);
    assert!([day, today(&t)].contains(&first));
    // The same day, the next one.
    passes(&mut t);
    assert_eq!(read(&t), after(first));
    // A run that failed read none for good.  (Every tree pack bad: it
    // reads the ones its snapshot and the last checked one use, not one
    // that only a forgotten one did.)
    let third = after(after(first));
    t.faults.borrow_mut().dead = Some("gone".into());
    let mut whole = Vec::new();
    for p in packs(&t, "Tree") {
        let p = pack_at(&t.repo, &p);
        whole.push((p.clone(), std::fs::read(&p).unwrap()));
        damage(&p);
    }
    let (d, _) = run(&mut t);
    d.unwrap_err();
    for (p, b) in whole {
        std::fs::write(p, b).unwrap();
    }
    t.faults.borrow_mut().dead = None;
    passes(&mut t);
    assert_eq!(read(&t), third);
    // Broken, or another repository's: the weekday's, and mended.
    for text in ["nonsense", r#"{"repository_id": "x", "next": 2}"#] {
        private(&file, text.as_bytes());
        let day = today(&t);
        passes(&mut t);
        let n = read(&t);
        assert!([day, today(&t)].contains(&n), "{text}: {n}");
        passes(&mut t);
        assert_eq!(read(&t), after(n), "{text}");
    }
}

/// QA 12: a read that failed in passing is no damage, and no finding once
/// the pack read whole.
#[test]
fn a_pack_that_reads_the_second_time() {
    let tmp = TempDir::new("bkob-qa12b");
    let Some(mut t) = machine(&tmp) else { return };
    let p = backed_up(&mut t, "old", 11);
    backed_up(&mut t, "new", 13);
    mode(&pack_at(&t.repo, &p), 0o000);
    // Not the drive's word: no damage, and no pass.
    let text = fails(&mut t, true, false, Exit::Failed, "check_failed");
    assert!(text.contains(&p) && text.contains("denied"), "{text}");
    fails(&mut t, false, true, Exit::Failed, "check_failed");
    assert_eq!(mark(&t), None);
    t.faults.borrow_mut().late = vec![p.clone()];
    check(&mut t, true, false).unwrap();
    assert_eq!(mark(&t), None);
    assert!(!taken_out(&t, &p));
}

/// QA 12: a drive that was unplugged, went read-only or stopped answering
/// fails every read; nothing is marked, nothing moved.
#[test]
fn a_drive_that_is_gone_marks_nothing() {
    let tmp = TempDir::new("bkob-qa12c");
    let Some(mut t) = machine(&tmp) else { return };
    let [unread, wrong, gone, _] = [("p", 11), ("q", 13), ("r", 15), ("s", 17)].map(|(n, s)| {
        let id = backed_up(&mut t, n, s);
        let p = pack_at(&t.repo, &id);
        (id, p)
    });
    let folder = t.repo.parent().unwrap().to_path_buf();
    let says = |t: &mut Test, why: &str| {
        for repair in [false, true] {
            let text = fails(t, true, repair, Exit::Failed, "check_failed");
            assert!(text.contains("the backup drive doesn't answer"), "{text}");
            assert!(text.contains(why), "{text}");
        }
        assert_eq!(mark(t), None);
        assert!(!folder.join("damaged-packs").exists());
    };
    let dead = "a read from it failed: No such device (os error 19)";
    // A pack it can't read.
    mode(&unread.1, 0o000);
    t.faults.borrow_mut().bad = vec![unread.0.clone()];
    t.faults.borrow_mut().dead = Some(dead.into());
    says(&mut t, dead);
    mode(&unread.1, 0o600);
    // One with wrong bytes, one not there: as rustic-bko says each pack is
    // once a drive is gone.
    let whole = std::fs::read(&wrong.1).unwrap();
    damage(&wrong.1);
    says(&mut t, dead);
    std::fs::write(&wrong.1, whole).unwrap();
    let away = folder.join("away");
    std::fs::rename(&gone.1, &away).unwrap();
    says(&mut t, dead);
    // The drive itself takes no write, as one gone read-only.
    t.faults.borrow_mut().dead = None;
    mode(&folder, 0o500);
    says(&mut t, "a write to it failed: ");
    mode(&folder, 0o700);
    // Back again: the pack that isn't there is damage; put back, none is.
    fails(&mut t, true, false, Exit::Damaged, "damaged");
    assert!(mark(&t).unwrap().contains(&gone.0));
    std::fs::rename(&away, &gone.1).unwrap();
    check(&mut t, false, true).unwrap();
    assert_eq!(mark(&t), None);
    assert!(!folder.join("damaged-packs").exists());
    passes(&mut t);
}
