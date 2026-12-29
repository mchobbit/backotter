//! BB7's whole setup (docs/design/bko-backup.md, "Setup"): `setup
//! --answers FILE` over a test `SetupHost` (a corpus dump, the facts of a
//! machine with one internal disk and a USB drive, a tree in a temporary
//! folder, a local store) with the real rustic-bko and bko-holt, named by
//! `BKO_BACKUP_TEST_RUSTIC` and `BKO_BACKUP_TEST_HOLT`; without them the
//! test says so and passes.  No root needed.
//!
//! In order: a first setup (the bundle installed from a backup-bin set,
//! the repository made, a recovery key added, the state written, the timer
//! asked for); its recovery words open the repository through `bko-holt
//! recovery-words`; a run with what setup wrote passes; `status`; setup
//! again (the repository adopted: its newest backup is this machine's;
//! the recovery key kept); a wrong password (exit 1, nothing changed); a
//! token-only LUKS volume (exit 3, before anything is written); a store
//! whose `root-<uuid>` folder holds another machine's repository (exit 3);
//! one whose `root-<uuid>` folder holds an empty repository (adopted, its
//! install ID taken); an empty repository not confirmed (exit 3); recovery
//! words files refused where they would be lost or lie beside the
//! repository (exit 2, nothing made); a setup that stops after making a
//! repository (the bundle's link refused), then setup again taking that
//! repository without being asked.
//!
//! And BB12's: a rest-server that wants a login, set up, run, checked and
//! asked its status with that login, which is in no argument of rustic-bko
//! or bko-holt, no log, no message, nothing on the rescue stick the run
//! and `bko-backup stick` write, and nothing kept but `rest-url`; a login
//! file others may read refused; and a person at a terminal who mistypes
//! the login's password asked for it again before anything else is.

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one setup after another, as a machine makes them"
)]

use bko_backup::config::{Config, Keyboard, LeftOut, LeftOutId, Target};
use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::lock;
use bko_backup::run::place::Places;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start};
use bko_backup::rustic::{Cache, Probe, Repo, Rustic, TagChange};
use bko_backup::setup::answers::{Answers, TargetAnswer};
use bko_backup::setup::ask::{Ask, FromFile, Pw, TargetOffer};
use bko_backup::setup::install::Links;
use bko_backup::setup::schedule::Scheduler;
use bko_backup::setup::{self, Done, SetupHost};
use bko_backup::snap;
use bko_backup::stick::fixture::{Fixture, StickKind};
use bko_backup::store::Machine;
use bko_backup::tree::others::{Disk, Facts};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::mounts::Mount;
use bko_holt::testutil::TempDir;
use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

mod restserver;

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ROOT_UUID: &str = "bc000000-0000-4000-8000-000000000006";
const DRIVE_LUKS: &str = "5a5a5a5a-0000-4000-8000-000000000005";
const RUNNING: &[u8] = b"the bundle's bko-backup\n";

fn tool(var: &str) -> Option<PathBuf> {
    let p = std::env::var_os(var).map(PathBuf::from);
    if p.is_none() {
        eprintln!("{var} is not set: the whole setup isn't tested");
    }
    p
}

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

/// A file with a password in it, as setup takes one.
fn write_secret(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn private_dir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn mount(target: &str, fstype: &str, source: &str, devno: &str) -> Mount {
    Mount {
        id: 1,
        parent: 0,
        devno: devno.into(),
        root: "/".into(),
        target: target.into(),
        options: "rw".into(),
        fstype: fstype.into(),
        source: source.into(),
        super_options: String::new(),
    }
}

/// vda the system's (QM00001: /, /boot/efi), sdc the USB backup drive.
fn facts() -> Facts {
    let mut f = Facts::default();
    let disk = |usb: bool, serial: &str| Disk {
        usb,
        model: Some("QEMU".into()),
        serial: Some(serial.into()),
        size_bytes: 8 << 30,
        ..Disk::default()
    };
    f.disks.insert("vda".into(), disk(false, "QM00001"));
    f.disks.insert("sdc".into(), disk(true, "USB0001"));
    for (dev, d, u) in [
        ("vda1", "vda", "BC00-0001"),
        ("vda3", "vda", ROOT_UUID),
        ("sdc1", "sdc", UUID),
    ] {
        f.disks_of.insert(dev.into(), vec![d.into()]);
        f.resolve.insert(format!("/dev/{dev}"), dev.into());
        f.uuid_of.insert(dev.into(), u.into());
    }
    f.mounts = vec![
        mount("/", "ext4", "/dev/vda3", "254:3"),
        mount("/boot/efi", "vfat", "/dev/vda1", "254:1"),
        mount("/media/backup", "ext4", "/dev/sdc1", "8:33"),
    ];
    f
}

struct Test {
    paths: Paths,
    drive: PathBuf,
    /// The backup drive is encrypted: a LUKS container on sdc1, unlocked.
    luks_drive: bool,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    running: PathBuf,
    sbin: PathBuf,
    places: Places,
    /// The package upgraded whole in the middle of setup, once it checked
    /// the bundle (`mount_target` is after that).
    upgrade: bool,
    /// A file put at the bundle's link's place at that same moment, after
    /// setup looked there: setup stops as it puts the bundle in place.
    block_link: Option<PathBuf>,
    /// `upgrade` just before that check, its bko-backup too (`others` is
    /// between setup's first check and it).
    upgrade_first: bool,
    scheduled: Vec<(Scheduler, PathBuf)>,
    dbs: Vec<bko_backup::hook::db::Db>,
    /// A rescue stick plugged in.
    stick: Option<Fixture>,
    /// A run's lock, and what `status` said in the middle of the first run.
    lock: Option<lock::Lock>,
    during: Option<bko_backup::status::Status>,
}

impl Test {
    fn lock_dir(&self) -> &Path {
        self.paths.hooks_pending.parent().unwrap()
    }
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn stick_media(&mut self) -> Option<&mut dyn bko_backup::stick::Media> {
        self.stick
            .as_mut()
            .map(|f| f as &mut dyn bko_backup::stick::Media)
    }

    fn start(&mut self, how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        if matches!(how, Start::Run { .. }) {
            self.lock = None;
            self.lock = lock::take(self.lock_dir(), lock::LOCK_FILE).unwrap();
        }
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static std::sync::atomic::AtomicBool> {
        None
    }

    fn databases(&mut self) -> Vec<bko_backup::hook::db::Db> {
        if self.lock.is_some() && self.during.is_none() {
            self.during = Some(bko_backup::status::gather(self).unwrap());
        }
        self.dbs.clone()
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
        assert!(uuid.eq_ignore_ascii_case(UUID), "{uuid}");
        if std::mem::take(&mut self.upgrade) {
            let fails = b"#!/bin/sh\nexit 99\n".to_vec();
            packaged(
                &self.places.package,
                &[RUNNING.to_vec(), fails.clone(), fails],
            );
        }
        if let Some(link) = self.block_link.take() {
            std::fs::remove_file(&link).unwrap();
            write(&link, b"#!/bin/sh\n");
        }
        Ok(Some(self.drive.clone()))
    }

    fn drive_facts(&mut self, _uuid: &str) -> bko_backup::system::DriveFacts {
        bko_backup::system::DriveFacts {
            luks_uuid: self.luks_drive.then(|| DRIVE_LUKS.to_string()),
            ..Default::default()
        }
    }

    fn pin(&mut self, m: &Machine) -> Result<PathBuf, String> {
        Ok(m.path().join("repo"))
    }

    fn busy(&mut self) -> Vec<String> {
        Vec::new()
    }

    fn hold_awake(&mut self, _say: &mut dyn FnMut(&str)) {}

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        let mut v = bko_holt::json::parse(&self.layout).unwrap();
        // A run's dump (--keep-luks-header=all) keeps one header.
        if let Some(dir) = req.luks.dir.clone() {
            std::fs::write(Path::new(&dir).join("luks-vdb1.img"), &self.header).unwrap();
            let entry = bko_holt::json::parse(&format!(
                r#"{{"device": "/dev/vdb1", "file": "luks-vdb1.img", "bytes": {}, "sha256": "{}"}}"#,
                self.header.len(),
                bko_holt::bytes::sha256_hex(&self.header)
            ))
            .unwrap();
            if let Value::Obj(top) = &mut v {
                if let Some((_, Value::Obj(storage))) = top.iter_mut().find(|(k, _)| k == "storage")
                {
                    storage.retain(|(k, _)| k != "luks_headers");
                    storage.push(("luks_headers".into(), Value::Arr(vec![entry])));
                }
            }
        }
        // The dump of every disk has the backup drive's.
        if self.luks_drive && req.only.is_empty() {
            let sdc = bko_holt::json::parse(&format!(
                r#"{{"name": "sdc", "partitions": [{{"name": "sdc1", "content": {{"type": "crypto_LUKS",
                    "version": "2", "uuid": "{DRIVE_LUKS}", "keyslots": [{{"id": "0"}}], "tokens": []}}}}]}}"#
            ))
            .unwrap();
            if let Some(Value::Arr(disks)) = v.get_mut("storage").and_then(|s| s.get_mut("disks")) {
                disks.push(sdc);
            }
        }
        Ok(v.compact())
    }

    fn special(&self) -> bko_backup::special::Live {
        bko_backup::special::Live::default()
    }

    fn others(&mut self, _layout: &Value, _setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        if std::mem::take(&mut self.upgrade_first) {
            let next = b"the next bko-backup".to_vec();
            let prints = b"#!/bin/sh\n".to_vec();
            packaged(&self.places.package, &[next, prints.clone(), prints]);
        }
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

    // A run's step 6 and 10 listings of the ESP (read live), in the tree.
    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            snap::listing::LISTING_MAX,
        )
    }
}

impl SetupHost for Test {
    fn host(&mut self) -> &mut dyn Host {
        self
    }

    /// Every tool of the examples is there (PostgreSQL's isn't, here).
    fn hook_tool(&self, _name: &str) -> bool {
        true
    }

    fn facts(&mut self) -> Result<Facts, Stop> {
        Ok(facts())
    }

    fn needed(&self, disks: &[String]) -> Vec<(String, String)> {
        disks
            .iter()
            .filter(|d| *d == "vda")
            .map(|d| (d.clone(), "/ is on it".into()))
            .collect()
    }

    fn running(&self) -> Result<(PathBuf, Vec<u8>), Stop> {
        Ok((self.running.clone(), RUNNING.to_vec()))
    }

    fn links(&self) -> Option<Links> {
        Some(Links {
            sbin: self.sbin.clone(),
            bin: self.sbin.with_file_name("bin"),
        })
    }

    fn places(&self) -> Places {
        self.places.clone()
    }

    fn fs_type(&self, _p: &Path) -> Option<String> {
        Some("ext4".into())
    }

    fn scheduler(&mut self) -> Result<Scheduler, Stop> {
        Ok(Scheduler::Systemd)
    }

    fn schedule(
        &mut self,
        s: &Scheduler,
        exe: &Path,
        _seed: u32,
        _stop_s: u64,
    ) -> Result<Vec<String>, Stop> {
        self.scheduled.push((s.clone(), exe.to_path_buf()));
        Ok(vec!["bko-backup.timer is active (a test's)".into()])
    }

    fn next_run(&self) -> Option<String> {
        Some("tomorrow".into())
    }

    #[cfg(target_os = "linux")]
    fn lock_holder(&self) -> Option<i64> {
        run::busy::flock_holder(&self.lock_dir().join(lock::LOCK_FILE))
    }

    fn random(&self) -> [u8; 4] {
        [1, 2, 3, 4]
    }
}

/// The turn of a test that makes a run, kept until its `Report` is dropped:
/// `status` tells which run is going on by the `run.log` its process has
/// open, a `Report` keeps its run's open, and these tests are one process.
fn turn() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn answers(tp: &Path, name: &str, extra: &str) -> PathBuf {
    let p = tp.join(format!("{name}.json"));
    write(
        &p,
        format!(
            r#"{{"format": "bko-backup-answers", "schema": 1,
                "target": {{"kind": "local", "uuid": "{}"}},
                "password_file": "{}", "keyboard": {{"layout": "de", "variant": "nodeadkeys"}}{extra}}}"#,
            UUID.to_uppercase(),
            tp.join("pw").display()
        )
        .as_bytes(),
    );
    // Only its owner may write it (whatever the umask), or it is refused.
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    p
}

fn set_up(t: &mut Test, file: &Path, new_id: bool) -> (Result<Done, Stop>, Report) {
    let mut rep = Report::default();
    let mut ask = FromFile::new(Answers::read(file).unwrap());
    let done = setup::setup(t, &setup::Options { new_id }, &mut ask, &mut rep);
    eprintln!(
        "== setup {}: {:?}",
        file.display(),
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    (done, rep)
}

fn opens(t: &Test, repo: &Path, pw_file: &Path) -> Option<String> {
    let r = Rustic::new(
        t.paths.rustic(),
        &t.paths.work.join("t"),
        pw_file.to_path_buf(),
        Repo::local(repo).unwrap(),
        Cache::None,
    )
    .unwrap();
    match r.probe() {
        Probe::Opens(c) => Some(c.id),
        _ => None,
    }
}

fn config(t: &Test) -> Config {
    Config::parse(&std::fs::read_to_string(t.paths.state.join("config.json")).unwrap()).unwrap()
}

fn install_id(t: &Test) -> InstallId {
    InstallId::parse(&std::fs::read_to_string(t.paths.state.join("install-id")).unwrap()).unwrap()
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

/// A machine in TP: its folders, a backup-bin set of `RUSTIC_BKO` and HOLT,
/// its password file and its tree.
fn machine(tp: &Path, rustic_bko: &Path, holt: &Path) -> Test {
    std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
    let paths = Paths {
        state: tp.join("state"),
        logs: tp.join("logs"),
        bundle: tp.join("lib/backotter"),
        cache: tp.join("cache/rustic"),
        work: tp.join("run/work"),
        pin: tp.join("run/machine"),
        hooks_pending: tp.join("run/backotter/hooks-pending"),
    };
    private_dir(&tp.join("run"));
    std::fs::create_dir_all(&paths.logs).unwrap();
    private_dir(&paths.work);
    // A backup-bin set: SHA256SUMS at its top naming linux-ARCH/NAME.
    let arch = setup::install::arch();
    let set = tp.join("backotter-backup");
    let sub = set.join(format!("linux-{arch}"));
    std::fs::create_dir_all(&sub).unwrap();
    let mut sums = String::new();
    for (name, bytes) in [
        ("bko-backup", RUNNING.to_vec()),
        ("bko-holt", std::fs::read(holt).unwrap()),
        ("rustic-bko", std::fs::read(rustic_bko).unwrap()),
    ] {
        write(&sub.join(name), &bytes);
        std::fs::set_permissions(sub.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = writeln!(
            sums,
            "{}  linux-{arch}/{name}",
            bko_holt::bytes::sha256_hex(&bytes)
        );
    }
    write(&set.join("SHA256SUMS"), sums.as_bytes());
    let drive = tp.join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    write_secret(&tp.join("pw"), format!("{PW}\n").as_bytes());
    let layout = std::fs::read_to_string(format!(
        "{}/../holt/tests/corpus/debian13-4kn/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let t = Test {
        paths,
        drive,
        luks_drive: false,
        layout,
        header: {
            let mut h = b"LUKS\xba\xbe\x00\x02".to_vec();
            h.extend(noise(7, 16384 - 8));
            h
        },
        tree: tp.join("tree"),
        running: sub.join("bko-backup"),
        sbin: tp.join("sbin"),
        places: Places {
            local: tp.join("lib/backotter"),
            package: tp.join("libexec/backotter"),
        },
        upgrade: false,
        upgrade_first: false,
        block_link: None,
        scheduled: Vec::new(),
        dbs: vec![bko_backup::hook::db::Db::new(
            bko_backup::hook::db::Kind::PostgreSql,
            "postgresql@16-main.service",
            "/var/lib/postgresql/16/main",
        )],
        stick: None,
        lock: None,
        during: None,
    };
    write(&t.tree.join("etc/hostname"), b"debian13\n");
    write(&t.tree.join("srv/data/a"), &noise(1, 200_000));
    write(&t.tree.join("srv/skip/big"), &noise(2, 50_000));
    write(
        &t.tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"),
        &noise(3, 4096),
    );
    t
}

/// A package's bundle put in DIR (bko-backup, bko-holt and rustic-bko, each
/// file by a rename), with its flat sums: its bko-backup.
fn packaged(dir: &Path, files: &[Vec<u8>; 3]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    // Closed to others, whatever the umask.
    for d in [dir.parent().unwrap(), dir] {
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let put = |name: &str, bytes: &[u8]| {
        let new = dir.join(".dpkg-new");
        write(&new, bytes);
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&new, dir.join(name)).unwrap();
    };
    let mut sums = String::new();
    for (name, bytes) in ["bko-backup", "bko-holt", "rustic-bko"].iter().zip(files) {
        put(name, bytes);
        let _ = writeln!(sums, "{}  {name}", bko_holt::bytes::sha256_hex(bytes));
    }
    put("SHA256SUMS", sums.as_bytes());
    dir.join("bko-backup")
}

/// Every file and link under DIRS, with its inode and what it holds.
fn all_of(dirs: &[&Path]) -> Vec<(PathBuf, u64, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut left: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
    while let Some(p) = left.pop() {
        let Ok(m) = p.symlink_metadata() else {
            continue;
        };
        let holds = if m.is_dir() {
            left.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            Vec::new()
        } else if m.is_symlink() {
            let to = std::fs::read_link(&p).unwrap();
            to.into_os_string().into_encoded_bytes()
        } else {
            std::fs::read(&p).unwrap()
        };
        out.push((p, m.ino(), holds));
    }
    out.sort();
    out
}

/// The package's bundle: set up where it is.  One bundle on a machine: two
/// are refused, and so is adding the second, with nothing written.  With
/// the tarball's removed, setup from the package goes on with its settings.
#[test]
fn the_packages_bundle() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-di1");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    let (local, package) = (t.places.local.clone(), t.places.package.clone());
    let whole = || {
        [
            RUNNING.to_vec(),
            std::fs::read(&holt).unwrap(),
            std::fs::read(&rustic_bko).unwrap(),
        ]
    };
    let from_tarball = t.running.clone();
    // (Its own repository, still empty at each setup.)
    let extra = r#", "recovery_key": false, "adopt_empty": true, "excludes": ["/srv/skip"]"#;
    let a = answers(tp, "answers", extra);
    let (d, _) = set_up(&mut t, &a, false);
    d.unwrap();
    assert_eq!(t.scheduled.last().unwrap().1, local.join("bko-backup"));
    // A setting only config.json has, which setup keeps.
    let at = t.paths.state.join("config.json");
    let text = std::fs::read_to_string(&at).unwrap();
    assert!(text.contains(r#""daily": 7"#), "{text}");
    write_secret(
        &at,
        text.replace(r#""daily": 7"#, r#""daily": 3"#).as_bytes(),
    );
    let (cfg, id) = (config(&t), install_id(&t));

    // The package's beside it.
    let from_package = packaged(&package, &whole());
    let state = t.paths.state.clone();
    let (sbin, drive) = (t.sbin.clone(), t.drive.clone());
    let places = [&state, &local, &package, &sbin, &drive].map(PathBuf::as_path);
    let was = all_of(&places);
    let refused = |t: &mut Test, exe: &Path, a: &Path, exit: Exit, code: &str| {
        let was = all_of(&places);
        let n = t.scheduled.len();
        t.running = exe.to_path_buf();
        let (d, _) = set_up(t, a, false);
        let e = d.unwrap_err();
        assert_eq!((e.exit, e.code), (exit, code), "{e:?}");
        assert!(all_of(&places) == was, "something was written");
        assert_eq!(t.scheduled.len(), n);
        e.text
    };
    for exe in [&from_tarball, &local.join("bko-backup"), &from_package] {
        let why = refused(&mut t, exe, &a, Exit::Refused, "two_bundles");
        assert!(
            why.contains(&format!("remove {}", local.display())),
            "{why}"
        );
    }
    assert!(all_of(&places) == was);

    // The tarball's gone, its link left: no second one is added; the
    // package's is taken as it is.
    std::fs::remove_dir_all(&local).unwrap();
    let why = refused(
        &mut t,
        &from_tarball,
        &a,
        Exit::Refused,
        "package_installed",
    );
    assert!(
        why.contains(&format!("`{} setup`", from_package.display())),
        "{why}"
    );
    let other = format!(
        r#"{extra}, "bundle": "{}""#,
        tp.join("backotter-backup").display()
    );
    let other = answers(tp, "other", &other);
    refused(&mut t, &from_package, &other, Exit::Usage, "bad_answers");
    write(&package.join("bko-holt"), b"changed");
    refused(&mut t, &from_package, &a, Exit::Failed, "bundle");
    packaged(&package, &whole());

    let was = all_of(&[&package, &sbin]);
    let (d, rep) = set_up(&mut t, &a, false);
    let done = d.unwrap();
    assert_eq!(done.repository_id, cfg.repository_id);
    assert_eq!(t.scheduled.last().unwrap().1, from_package);
    assert_eq!((config(&t), install_id(&t)), (cfg, id));
    assert!(!local.exists());
    assert!(
        all_of(&[&package, &sbin]) == was,
        "the package's own, and the link"
    );
    let link = t.sbin.join("bko-backup").display().to_string();
    assert!(
        rep.said
            .iter()
            .any(|n| n.starts_with(&link) && n.contains("is gone")),
        "{:?}",
        rep.said
    );

    // Upgraded whole meanwhile: the rustic-bko setup checked goes on.
    std::fs::remove_file(t.sbin.join("bko-backup")).unwrap();
    t.upgrade = true;
    let (d, rep) = set_up(&mut t, &a, false);
    d.unwrap();
    assert!(!t.upgrade && !rep.said.iter().any(|n| n.contains(&link)));
    assert_eq!(
        std::fs::read_dir(&t.sbin).unwrap().count(),
        0,
        "no link made"
    );
    // Upgraded whole before that check, its bko-backup too: no mix, stopped
    // before the target is touched.
    packaged(&package, &whole());
    t.upgrade_first = true;
    let kept = [&state, &sbin, &drive].map(PathBuf::as_path);
    let was = all_of(&kept);
    let (d, _) = set_up(&mut t, &a, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Deferred, "upgraded"), "{e:?}");
    assert!(!t.upgrade_first && all_of(&kept) == was);
    // And a run from the package's folder.
    packaged(&package, &whole());
    t.paths.bundle = package;
    let _turn = turn();
    let mut rep = Report::default();
    let done = run::run(&mut t, &Options::default(), &mut rep);
    assert_eq!(
        run::decide::exit_of(&done),
        Exit::Checked,
        "{done:?} {:?}",
        rep.said
    );
}

/// `bko-backup install` (docs/design/distribution.md, "Built (DI4)"): the
/// bundle put in its place, and nothing else.  Its programs aren't started,
/// so any files do.
#[test]
fn installed_without_setup() {
    let tmp = TempDir::new("bkob-di4");
    let tp = tmp.path();
    let program = tp.join("program");
    write(&program, b"a program\n");
    let mut t = machine(tp, &program, &program);
    let (local, package) = (t.places.local.clone(), t.places.package.clone());
    let (set, sbin, bin) = (tp.join("backotter-backup"), t.sbin.clone(), tp.join("bin"));
    let tarballs = t.running.clone();
    // The set's bko-holt and backotter-get replaced: another version.
    let release = |tag: &str| {
        let sub = tarballs.parent().unwrap();
        let arch = sub.file_name().unwrap().to_str().unwrap();
        write(&sub.join("bko-holt"), format!("holt {tag}\n").as_bytes());
        write(
            &sub.join("backotter-get"),
            format!("get {tag}\n").as_bytes(),
        );
        let mut sums = String::new();
        for n in ["bko-backup", "bko-holt", "rustic-bko", "backotter-get"] {
            let sum = bko_holt::bytes::sha256_hex(&std::fs::read(sub.join(n)).unwrap());
            let _ = writeln!(sums, "{sum}  {arch}/{n}");
        }
        write(&set.join("SHA256SUMS"), sums.as_bytes());
    };
    let place = |t: &mut Test, switch: bool| {
        let mut rep = Report::default();
        let done = setup::place_only::place_only(t, switch, &mut rep);
        assert!(t.scheduled.is_empty() && !t.paths.state.exists());
        done
    };
    let refused = |t: &mut Test, switch: bool, exit: Exit, code: &str, why: &str| {
        let at = [&local, &package, &sbin, &bin].map(PathBuf::as_path);
        let was = all_of(&at);
        let e = place(t, switch).unwrap_err();
        assert_eq!((e.exit, e.code), (exit, code), "{e:?}");
        assert!(e.text.contains(why), "{e:?}");
        assert!(all_of(&at) == was, "something was written");
    };
    let holds = |tag: &str| {
        run::bundle::verify(&local).unwrap();
        for (n, dir) in [("bko-backup", "sbin"), ("backotter-get", "bin")] {
            let link = tp.join(dir).join(n);
            assert_eq!(std::fs::read_link(link).unwrap(), local.join(n));
        }
        let get = std::fs::read_to_string(local.join("backotter-get")).unwrap();
        assert_eq!(get, format!("get {tag}\n"));
        let left: Vec<_> = std::fs::read_dir(local.parent().unwrap())
            .unwrap()
            .collect();
        assert_eq!(left.len(), 1, "{left:?}");
    };

    // A system that setup refuses: no copy on it.
    release("1");
    let good = t.layout.clone();
    let mut nixos = bko_holt::json::parse(&good).unwrap();
    *nixos.at_mut(&["os", "id"]).unwrap() = Value::Str("nixos".into());
    t.layout = nixos.compact();
    refused(&mut t, false, Exit::Refused, "nixos", "NixOS");
    t.layout = good;
    place(&mut t, false).unwrap();
    holds("1");
    // Again, and an upgrade: asked of no layout.
    t.layout = "not read".into();
    place(&mut t, false).unwrap();
    release("2");
    place(&mut t, false).unwrap();
    holds("2");

    // Killed after the bundles changed places: put right from the installed
    // folder, with nothing downloaded.
    let beside = [".backotter.new", ".backotter.old"].map(|n| local.with_file_name(n));
    for d in &beside {
        write(&d.join("bko-backup"), b"an earlier one");
    }
    std::fs::remove_file(t.sbin.join("bko-backup")).unwrap();
    std::fs::remove_file(bin.join("backotter-get")).unwrap();
    t.running = local.join("bko-backup");
    place(&mut t, false).unwrap();
    holds("2");

    // A file at the link's place: refused, and the old bundle stays.
    t.running = tarballs.clone();
    release("3");
    let link = t.sbin.join("bko-backup");
    std::fs::remove_file(&link).unwrap();
    write(&link, b"#!/bin/sh\n");
    let why = "isn't a link to the bundle's: move it away";
    refused(&mut t, false, Exit::Failed, "bundle", why);
    std::fs::remove_file(&link).unwrap();

    // Someone's own file in the folder would go with the old bundle:
    // refused.  Nothing is replaced from the installed folder: it stays.
    let own = local.join("hooks/dump-db.sh");
    write(&own, b"mine");
    refused(&mut t, false, Exit::Refused, "other_files", "hooks (move");
    t.running = local.join("bko-backup");
    place(&mut t, false).unwrap();
    assert_eq!(std::fs::read(&own).unwrap(), b"mine");
    std::fs::remove_dir_all(own.parent().unwrap()).unwrap();
    t.running = tarballs.clone();

    // Others can write in the folder of backotter-get's link: no link is
    // made there, and the install is done.  One that is there stays.
    let open = |mode| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let link = bin.join("backotter-get");
    open(0o775);
    place(&mut t, false).unwrap();
    holds("3");
    std::fs::remove_file(&link).unwrap();
    place(&mut t, false).unwrap();
    assert!(!link.exists());
    open(0o755);
    place(&mut t, false).unwrap();
    holds("3");

    // The package beside it: only for a switch, and never from its folder.
    let packages = packaged(&package, &[RUNNING.to_vec(), b"h".to_vec(), b"r".to_vec()]);
    refused(
        &mut t,
        false,
        Exit::Refused,
        "two_bundles",
        "installed twice",
    );
    let was = all_of(&[&package]);
    place(&mut t, true).unwrap();
    holds("3");
    std::fs::remove_dir_all(&local).unwrap();
    let why = "would add a second one";
    refused(&mut t, false, Exit::Refused, "package_installed", why);
    place(&mut t, true).unwrap();
    holds("3");
    assert!(all_of(&[&package]) == was, "the package's");
    t.running = packages;
    for switch in [false, true] {
        let why = "the system's package manager puts it in its place";
        refused(&mut t, switch, Exit::Refused, "package_installed", why);
    }
}

/// QA 7: the backup drive is encrypted, unlocked now.  Setup takes it, and
/// says what a restore will need to open it.
#[test]
fn an_encrypted_drive_is_said_to_need_its_passphrase() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-qa7");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    t.luks_drive = true;
    let a = answers(tp, "luks", r#", "recovery_key": false"#);
    let (d, rep) = set_up(&mut t, &a, false);
    d.unwrap();
    assert!(
        rep.said.iter().any(|l| l.starts_with(
            "the backup drive is encrypted (LUKS, /dev/sdc1): a restore needs its passphrase"
        )),
        "{:?}",
        rep.said
    );
}

#[test]
fn whole_setup() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb7");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    let (paths, drive, layout) = (t.paths.clone(), t.drive.clone(), t.layout.clone());

    // A token-only LUKS volume: refused before anything is written.
    let mut v = bko_holt::json::parse(&layout).unwrap();
    if let Value::Obj(top) = &mut v {
        let (_, Value::Obj(storage)) = top.iter_mut().find(|(k, _)| k == "storage").unwrap() else {
            panic!()
        };
        let other = bko_holt::json::parse(
            r#"[{"name": "vdc", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "cc-1",
                "keyslots": [{"id": "0"}], "tokens": [{"type": "systemd-tpm2", "keyslots": ["0"]}]}}]"#,
        )
        .unwrap();
        storage.retain(|(k, _)| k != "other_devices");
        storage.push(("other_devices".into(), other));
    }
    t.layout = v.compact();
    let first = answers(
        tp,
        "first",
        &format!(
            r#", "recovery_words_file": "{}", "password_hint": "the blue notebook", "excludes": ["/srv/skip"]"#,
            tp.join("words").display()
        ),
    );
    let (d, _) = set_up(&mut t, &first, false);
    let e = d.unwrap_err();
    assert_eq!(
        (e.exit, e.code),
        (Exit::Refused, "luks_token_only"),
        "{e:?}"
    );
    assert!(!paths.state.exists() && !paths.bundle.exists());
    t.layout = layout.clone();

    // A hint that gives the password away: stopped before any repository
    // is made.
    let bad = answers(
        tp,
        "bad-hint",
        &format!(r#", "recovery_key": false, "password_hint": "it is {PW}""#),
    );
    let (d, _) = set_up(&mut t, &bad, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"), "{e:?}");
    let machines = drive.join("backotter/machines");
    for m in std::fs::read_dir(&machines).unwrap() {
        assert!(!m.unwrap().path().join("repo/config").exists());
    }
    assert!(!paths.state.join("config.json").exists());

    // A recovery words file in setup's own folder, on the backup drive, or
    // in a folder that isn't there: refused before any repository is made.
    for (name, w) in [
        ("words-run", tp.join("run/words")),
        ("words-drive", drive.join("words")),
        ("words-nofolder", tp.join("nofolder/words")),
    ] {
        let a = answers(
            tp,
            name,
            &format!(r#", "recovery_words_file": "{}""#, w.display()),
        );
        let (d, _) = set_up(&mut t, &a, false);
        let e = d.unwrap_err();
        assert_eq!(
            (e.exit, e.code),
            (Exit::Usage, "bad_answers"),
            "{name}: {e:?}"
        );
        assert!(!w.exists(), "{name}");
        let folders: Vec<PathBuf> = std::fs::read_dir(&machines)
            .unwrap()
            .map(|m| m.unwrap().path())
            .collect();
        assert_eq!(
            folders,
            Vec::<PathBuf>::new(),
            "{name}: a machine folder made"
        );
    }
    assert!(
        !paths.bundle.exists(),
        "the bundle only once the repository is judged"
    );

    // The first setup.
    let (d, rep) = set_up(&mut t, &first, false);
    let done = d.unwrap();
    assert!(!done.first_run);
    // ext4 and the ESP: no snapshot to make, nothing of BB8 said (its
    // capture table is the run's).
    assert!(
        !rep.said.iter().any(|l| l.contains("BB8")),
        "{:?}",
        rep.said
    );
    assert!(
        rep.said.iter().any(|l| l.contains("contents are left out")),
        "{:?}",
        rep.said
    );
    // The database running: its example shown, none added, the warning.
    assert!(
        rep.said.iter().any(
            |l| l.starts_with("an example hook for postgresql@16-main.service")
                && l.contains("pg_dumpall")
        ),
        "{:?}",
        rep.said
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.starts_with("database: postgresql@16-main.service")
                && l.contains("read live")),
        "{:?}",
        rep.said
    );
    let id = install_id(&t);
    assert_eq!(id, done.install_id);
    assert!(
        !id.as_str().starts_with("root-"),
        "no root-<uuid> folder: a new ID"
    );
    let c = config(&t);
    assert_eq!(c.repository_id, done.repository_id);
    assert_eq!(c.target, Target::Local { uuid: UUID.into() });
    assert_eq!(c.disks, ["QM00001"]);
    assert!(c.left_out.is_empty());
    assert_eq!(c.excludes, ["/srv/skip"]);
    assert_eq!(
        c.keyboard_at_setup,
        Some(Keyboard::Xkb {
            layout: "de".into(),
            variant: "nodeadkeys".into()
        })
    );
    assert_eq!(c.password_hint.as_deref(), Some("the blue notebook"));
    assert!(c.recovery_key);
    assert!(c.hooks.is_empty());
    assert_eq!(
        std::fs::read_to_string(paths.state.join("password")).unwrap(),
        PW
    );
    for f in ["password", "config.json", "install-id"] {
        let m = std::fs::metadata(paths.state.join(f)).unwrap();
        assert_eq!(m.permissions().mode() & 0o077, 0, "{f}");
    }
    // The bundle installed, flat, and the link to it.
    for n in ["bko-backup", "bko-holt", "rustic-bko", "SHA256SUMS"] {
        assert!(paths.bundle.join(n).is_file(), "{n}");
    }
    run::bundle::verify(&paths.bundle).unwrap();
    assert_eq!(
        std::fs::read_link(t.sbin.join("bko-backup")).unwrap(),
        paths.bundle.join("bko-backup")
    );
    assert_eq!(
        t.scheduled,
        [(Scheduler::Systemd, paths.bundle.join("bko-backup"))],
        "the timer runs the bundle's own program"
    );
    assert!(!paths.state.join("setup-made").exists());
    // The work folder holds no password.
    for n in ["setup-password", "probe-password", "recovery-password"] {
        assert!(!paths.work.join(n).exists(), "{n}");
    }
    let repo = drive
        .join("backotter/machines")
        .join(id.as_str())
        .join("repo");
    assert_eq!(
        opens(&t, &repo, &paths.state.join("password")).as_deref(),
        Some(c.repository_id.as_str())
    );
    // The recovery words open it, through bko-holt recovery-words.
    let words = std::fs::read_to_string(tp.join("words")).unwrap();
    assert_eq!(words.split_whitespace().count(), 12);
    assert_eq!(
        std::fs::metadata(tp.join("words"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let out_dir = tp.join("recovered");
    private_dir(&out_dir);
    let out = out_dir.join("pw");
    let mut child = std::process::Command::new(&holt)
        .args([
            "recovery-words".as_ref(),
            out.as_os_str(),
            "--json".as_ref(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), words.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{o:?}");
    assert_eq!(
        opens(&t, &repo, &out).as_deref(),
        Some(c.repository_id.as_str()),
        "the recovery key opens the repository"
    );

    // A run with what setup wrote.
    let _turn = turn();
    let mut rep = Report::default();
    let r = run::run(
        &mut t,
        &Options {
            dry_run: false,
            no_stick: false,
        },
        &mut rep,
    );
    assert_eq!(
        run::decide::exit_of(&r),
        Exit::Checked,
        "{r:?} {:?}",
        rep.said
    );

    // status, in the middle of that run and after it.
    #[cfg(target_os = "linux")]
    {
        let s = t.during.take().unwrap();
        let runs = s.runs.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].code, bko_backup::status::RUNNING);
        assert_eq!(s.running.unwrap().run.as_ref(), Some(&runs[0].name));
    }
    t.lock = None;
    let s = bko_backup::status::gather(&mut t).unwrap();
    assert_eq!(s.running, None);
    assert_eq!(s.install_id, id.to_string());
    let runs = s.runs.as_ref().unwrap();
    assert_eq!((runs.len(), runs[0].exit), (1, Some(0)));
    let b = s.backups.as_ref().unwrap();
    assert_eq!(b.snapshots, 1);
    assert!(b.checked.is_some() && b.unchecked.is_empty());
    assert_eq!(
        b.checked.as_ref().unwrap().2,
        Some(1),
        "system.json's sequence"
    );
    assert_eq!(s.next_run.as_deref(), Some("tomorrow"));
    let h = bko_backup::status::human(&s);
    assert!(h.contains("newest checked backup:"), "{h}");
    let doc = bko_backup::status::doc(&s);
    assert_eq!(doc.get_str("format"), Some("bko-backup-status"));
    // Its backup tagged as one that lacks two files: said, and that no
    // complete one is left.
    let (snap, time, _) = b.checked.clone().unwrap();
    assert_eq!((b.missing, &b.complete), (0, &Some((snap.clone(), time))));
    let r = Rustic::new(
        paths.rustic(),
        &paths.work.join("t"),
        paths.state.join("password"),
        Repo::local(&repo).unwrap(),
        Cache::None,
    )
    .unwrap();
    let two = vec!["partial:2".to_string()];
    let tagged = r.tag(&snap, &TagChange::Add(two.clone())).unwrap();
    let s = bko_backup::status::gather(&mut t).unwrap();
    let b = s.backups.as_ref().unwrap();
    assert_eq!((b.missing, &b.complete), (2, &None));
    r.tag(&tagged.id, &TagChange::Remove(two)).unwrap();

    // Damage recorded for a repository set up before this one doesn't stop
    // the runs, nor does status say so; this one's does.
    for (repo, stops) in [("another", false), (c.repository_id.as_str(), true)] {
        let mark = format!(r#"{{"repository_id": "{repo}", "packs": [], "found": "?"}}"#);
        bko_backup::state::write_file(&t.paths.state, "damaged", mark.as_bytes()).unwrap();
        let s = bko_backup::status::gather(&mut t).unwrap();
        assert_eq!(s.damaged_mark, stops, "{repo}");
    }
    bko_backup::state::remove_file(&t.paths.state, "damaged").unwrap();

    // A thin LV a run stopped at its pool's ceiling (state's lvm-live):
    // status says it; setup again removes it (BB8).
    let held = bko_backup::state::HeldLv {
        lv: "vg/srv".into(),
        path: "/srv".into(),
        pool: "vg/pool".into(),
        run: "20261221-101500".into(),
        why: "its data is 90.40% full".into(),
    };
    bko_backup::state::write_lvm_live(&t.paths.state, std::slice::from_ref(&held)).unwrap();
    let s = bko_backup::status::gather(&mut t).unwrap();
    assert_eq!(s.lvm_live, [held]);
    assert!(
        bko_backup::status::human(&s)
            .contains("LVM vg/srv (/srv) is read live since run 20261221-101500")
    );

    // Setup again: the repository adopted, the recovery key kept.
    let again = answers(
        tp,
        "again",
        r#", "recovery_key": false,
            "hooks": [{"name": "pg", "pre": ["sh", "-c", "pg_dumpall > /var/backups/pg.sql"],
                       "covers": ["postgresql@.service"]}]"#,
    );
    let (d, rep) = set_up(&mut t, &again, false);
    let done = d.unwrap();
    // A hook covers the database: no example, no warning.
    assert!(
        !rep.said
            .iter()
            .any(|l| l.starts_with("an example hook") || l.starts_with("database:")),
        "{:?}",
        rep.said
    );
    assert_eq!(config(&t).hooks.len(), 1);
    assert!(
        !t.paths.state.join(bko_backup::state::LVM_LIVE).exists(),
        "setup removes lvm-live"
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("has been read live since run 20261221-101500")),
        "{:?}",
        rep.said
    );
    assert_eq!(done.install_id, id);
    let c2 = config(&t);
    assert_eq!(c2.repository_id, c.repository_id);
    assert!(c2.recovery_key, "the earlier recovery key still opens it");
    // The answers' own excludes, none: the earlier one is named.
    assert!(c2.excludes.is_empty() && c2.password_hint.is_none());
    assert!(
        rep.said
            .iter()
            .any(|l| l == "config.json's exclude /srv/skip is no longer kept"),
        "{:?}",
        rep.said
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("adopted the repository")),
        "{:?}",
        rep.said
    );

    // A wrong password: stopped, nothing changed.
    write_secret(&tp.join("pw"), b"not the password\n");
    let (d, _) = set_up(&mut t, &again, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "wrong_password"), "{e:?}");
    assert_eq!(
        std::fs::read_to_string(paths.state.join("password")).unwrap(),
        PW
    );
    write_secret(&tp.join("pw"), format!("{PW}\n").as_bytes());

    // A new machine (no state) on a store whose root-<uuid> folder holds
    // another machine's repository: refused.
    let rid = format!("root-{ROOT_UUID}");
    let st = std::process::Command::new("cp")
        .arg("-a")
        .arg(machines.join(id.as_str()))
        .arg(machines.join(&rid))
        .status()
        .unwrap();
    assert!(st.success());
    std::fs::rename(&paths.state, tp.join("state-a")).unwrap();
    let (d, _) = set_up(&mut t, &again, false);
    let e = d.unwrap_err();
    assert_eq!(
        (e.exit, e.code),
        (Exit::Refused, "another_machine"),
        "{e:?}"
    );
    assert!(!paths.state.join("config.json").exists());

    // Its root-<uuid> folder an empty repository: not taken unless the
    // answers say it is this machine's; then its install ID is taken.
    std::fs::remove_dir_all(machines.join(&rid)).unwrap();
    std::fs::create_dir_all(machines.join(&rid)).unwrap();
    std::fs::set_permissions(machines.join(&rid), std::fs::Permissions::from_mode(0o700)).unwrap();
    let empty_repo = machines.join(&rid).join("repo");
    let r = Rustic::new(
        paths.rustic(),
        &paths.work.join("t"),
        tp.join("pw"),
        Repo::local(&empty_repo).unwrap(),
        Cache::None,
    )
    .unwrap();
    let empty_id = r.init().unwrap().id;
    let (d, _) = set_up(&mut t, &again, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Refused, "not_adopted"), "{e:?}");
    let adopt = answers(
        tp,
        "adopt",
        r#", "recovery_key": false, "adopt_empty": true"#,
    );
    let (d, rep) = set_up(&mut t, &adopt, false);
    let done = d.unwrap();
    assert_eq!(done.install_id.as_str(), rid);
    assert_eq!(done.repository_id, empty_id);
    assert_eq!(install_id(&t).as_str(), rid);
    let c3 = config(&t);
    assert!(
        !c3.recovery_key,
        "another repository: no recovery key known"
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("root-<uuid>") || l.contains("stick backup")),
        "{:?}",
        rep.said
    );
    // --new-id: a new install ID, its own new repository.
    let (d, _) = set_up(&mut t, &adopt, true);
    let done = d.unwrap();
    assert_ne!(done.install_id.as_str(), rid);
    assert_ne!(done.repository_id, empty_id);

    // A new machine whose setup stops after making its repository (a file
    // that isn't a link at the bundle's link): said, marked; setup again
    // takes that repository, unasked, under the same install ID.
    std::fs::remove_dir_all(machines.join(&rid)).unwrap();
    std::fs::rename(&paths.state, tp.join("state-c")).unwrap();
    t.block_link = Some(t.sbin.join("bko-backup"));
    let (d, _) = set_up(&mut t, &again, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"), "{e:?}");
    assert!(e.text.contains("a new repository was made at"), "{e:?}");
    assert!(!paths.state.join("config.json").exists());
    let mark = std::fs::read_to_string(paths.state.join("setup-made")).unwrap();
    let mark = bko_holt::json::parse(&mark).unwrap();
    let (made_id, made_repo) = (
        mark.get_str("install_id").unwrap().to_string(),
        mark.get_str("repository_id").unwrap().to_string(),
    );
    std::fs::remove_file(t.sbin.join("bko-backup")).unwrap();
    let (d, rep) = set_up(&mut t, &again, false);
    let done = d.unwrap();
    assert_eq!(done.install_id.as_str(), made_id);
    assert_eq!(done.repository_id, made_repo);
    assert!(
        rep.said.iter().any(|l| l.contains("didn't finish")),
        "{:?}",
        rep.said
    );
    assert!(!paths.state.join("setup-made").exists());
    assert_eq!(config(&t).repository_id, made_repo);
}

/// T's layout with PARTS (partitions as the dump writes them) added to
/// its first disk.
fn with_partitions(layout: &str, parts: &str) -> String {
    let mut v = bko_holt::json::parse(layout).unwrap();
    let list = v
        .at_mut(&["storage", "disks", "0", "partitions"])
        .and_then(Value::as_array_mut)
        .unwrap();
    list.extend(
        bko_holt::json::parse(parts)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .cloned(),
    );
    v.compact()
}

/// rustic-bko and bko-holt as one script in TP, for setup and a run's start.
/// It says that a repository is there once `init` ran, and makes no file in
/// it: a run stops at it (`no_repository`).
fn stand_ins(tp: &Path) -> PathBuf {
    let made = tp.join("made");
    let script = format!(
        r#"#!/bin/sh
for a; do
	case $a in
	--version) echo 'rustic 0.11.4+backotter.8'; exit ;;
	--help) echo '--add-file'; exit ;;
	key) exit ;;
	init) : >'{0}'; exit ;;
	config)
		[ -e '{0}' ] && echo '{{"version": 2, "id": "{1}"}}' && exit
		echo 'No repository config file found' >&2
		;;
	snapshots) echo '[]'; exit ;;
	esac
done
exit 1
"#,
        made.display(),
        "5".repeat(64)
    );
    let tools = tp.join("tools");
    write(&tools, script.as_bytes());
    tools
}

/// QA 2, 8, 10, 43: an earlier bko-backup's setup didn't ask about all that a
/// run refuses now (`Config::asked_all`).  With its config.json a run stops
/// before it backs up or changes anything, and status, which still works,
/// says why.  Setup again, and the runs go.  Without the tools: a script
/// answers what setup asks of them.
#[test]
fn an_earlier_setup_has_to_be_run_again() {
    let tmp = TempDir::new("bkob-asked");
    let tp = tmp.path();
    let tools = stand_ins(tp);
    let mut t = machine(tp, &tools, &tools);
    // (The repository has no backup yet: setup asks to take it again.)
    let plain = answers(
        tp,
        "plain",
        r#", "recovery_key": false, "adopt_empty": true"#,
    );
    set_up(&mut t, &plain, false).0.unwrap();
    let file = t.paths.state.join("config.json");
    let old = std::fs::read_to_string(&file).unwrap();
    let old = old.replacen(r#""asked_all": true,"#, "", 1);
    std::fs::write(&file, old).unwrap();
    assert!(!config(&t).asked_all);

    let _turn = turn();
    let go = |t: &mut Test, dry_run: bool| {
        let o = Options {
            dry_run,
            no_stick: true,
        };
        run::run(t, &o, &mut Report::default()).unwrap_err()
    };
    let files = |t: &Test| {
        let mut next = vec![t.paths.state.clone(), t.drive.clone()];
        let mut out = std::collections::BTreeMap::new();
        while let Some(p) = next.pop() {
            if p.is_dir() {
                let list = std::fs::read_dir(&p).unwrap();
                next.extend(list.map(|e| e.unwrap().path()));
                out.insert(p, Vec::new());
            } else {
                let bytes = std::fs::read(&p).unwrap();
                out.insert(p, bytes);
            }
        }
        out
    };
    let before = files(&t);
    for dry in [true, false] {
        let e = go(&mut t, dry);
        assert_eq!((e.exit, e.code), (Exit::Refused, "old_setup"), "{e:?}");
        assert!(e.text.contains("run `bko-backup setup` again"), "{e:?}");
    }
    assert_eq!(files(&t), before);
    let s = bko_backup::status::gather(&mut t).unwrap();
    let newest = &s.runs.as_ref().unwrap()[0];
    assert_eq!((newest.exit, newest.code.as_str()), (Some(3), "old_setup"));
    let h = bko_backup::status::human(&s);
    assert!(h.contains("run `bko-backup setup` again"), "{h}");

    set_up(&mut t, &plain, false).0.unwrap();
    assert!(config(&t).asked_all);
    // (The next one goes on to the repository, which the script didn't make.)
    assert_eq!(go(&mut t, false).code, "no_repository");
}

/// A run goes on with the settings that each package's setup wrote, from
/// 0.2.0 on: a sample of them, with this machine's drive, repository and disk
/// put in, gets a run as far as a setup made just now does.  What is checked
/// once the repository is open isn't reached here.
///
/// A release that writes other settings adds its own
/// `tests/data/config-VERSION.json`, with every key it can write, and never
/// changes an old one.
#[test]
fn the_settings_of_every_package_still_run() {
    let tmp = TempDir::new("bkob-samples");
    let tp = tmp.path();
    let tools = stand_ins(tp);
    let mut t = machine(tp, &tools, &tools);
    let plain = answers(tp, "plain", r#", "recovery_key": false"#);
    set_up(&mut t, &plain, false).0.unwrap();
    let file = t.paths.state.join("config.json");
    let read = |p: &Path| bko_holt::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
    let now = read(&file);

    let _turn = turn();
    let o = Options {
        dry_run: false,
        no_stick: true,
    };
    let go = |t: &mut Test| run::run(t, &o, &mut Report::default()).unwrap_err();
    let e = go(&mut t);
    assert_eq!((e.exit, e.code), (Exit::Failed, "no_repository"), "{e:?}");

    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let mut samples: Vec<PathBuf> = std::fs::read_dir(&data)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    samples.sort();
    assert!(samples.contains(&data.join("config-0.2.0.json")));
    for sample in samples {
        let mut v = read(&sample);
        *v.get_mut("target").unwrap().get_mut("uuid").unwrap() = UUID.into();
        for k in ["repository_id", "disks"] {
            *v.get_mut(k).unwrap() = now.get(k).unwrap().clone();
        }
        std::fs::write(&file, v.pretty()).unwrap();
        let e = go(&mut t);
        // DECISION(old-settings-still-run): from 0.2.0 on, a new version's backups go on with the
        // settings of every earlier package, as a package upgrade runs no setup. Alternative:
        // stop them until setup runs again. Default, not asked.
        assert_eq!(
            (e.exit, e.code),
            (Exit::Failed, "no_repository"),
            "{}: {e:?}",
            sample.display()
        );
    }
}

/// A recovery key added to a repository that was there already, by a setup
/// that stops after it: setup again knows of it, and doesn't say that only
/// the password opens the repository.  Where setup can't write that down, it
/// says so.  The tools are a script, as above.
#[test]
fn a_recovery_key_of_a_setup_that_stopped() {
    let tmp = TempDir::new("bkob-key");
    let tp = tmp.path();
    let tools = stand_ins(tp);
    let mut t = machine(tp, &tools, &tools);
    let mark = t.paths.state.join("setup-made");
    let plain = answers(
        tp,
        "plain",
        r#", "recovery_key": false, "adopt_empty": true"#,
    );
    let keyed = |n: u32| {
        let rest = format!(
            r#", "recovery_words_file": "{}", "adopt_empty": true"#,
            tp.join(format!("words{n}")).display()
        );
        answers(tp, &format!("keyed{n}"), &rest)
    };
    let says = |rep: &Report, what: &str| rep.said.iter().any(|l| l.contains(what));
    let only = "no recovery key: only the password opens the repository";
    // A new repository without one: only the password opens it.
    let (d, rep) = set_up(&mut t, &plain, false);
    d.unwrap();
    assert!(says(&rep, only), "{:?}", rep.said);
    // Setup adds one, and stops at the bundle's link.
    let link = t.sbin.join("bko-backup");
    t.block_link = Some(link.clone());
    let e = set_up(&mut t, &keyed(1), false).0.unwrap_err();
    assert_eq!(e.code, "bundle", "{e:?}");
    assert!(!config(&t).recovery_key);
    let noted = bko_holt::json::parse(&std::fs::read_to_string(&mark).unwrap()).unwrap();
    assert_eq!(noted.get_bool("recovery_key"), Some(true));
    assert_eq!(noted.get_bool("made"), Some(false), "it was there before");
    std::fs::remove_file(&link).unwrap();
    let (d, rep) = set_up(&mut t, &plain, false);
    d.unwrap();
    assert!(!says(&rep, "only the password opens"), "{:?}", rep.said);
    assert!(config(&t).recovery_key && !mark.exists());
    // It can't be noted (a folder where the new file is written first).
    let stuck = t.paths.state.join("setup-made.new");
    std::fs::create_dir_all(stuck.join("x")).unwrap();
    let (d, rep) = set_up(&mut t, &keyed(2), false);
    d.unwrap();
    assert!(
        says(&rep, "setup couldn't note that it added a recovery key ("),
        "{:?}",
        rep.said
    );
    // A repository setup knows of no key for: not said to have none.
    std::fs::remove_dir_all(&stuck).unwrap();
    std::fs::remove_file(t.paths.state.join("config.json")).unwrap();
    let (d, rep) = set_up(&mut t, &plain, false);
    d.unwrap();
    assert!(!says(&rep, only), "{:?}", rep.said);
    assert!(says(&rep, "unless an earlier setup showed you 12 words"));
}

/// QA 22: Windows on the system disk, which nothing mounts.  Setup refuses
/// it, by name, until the answers leave it out; a run then says it each
/// time and saves the rest.
#[test]
fn a_partition_on_the_system_disk_left_out() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-qa22");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    let without = t.layout.clone();
    t.layout = with_partitions(
        &t.layout,
        r#"[{"name": "vda4", "path": "/dev/vda4", "number": 4, "size_bytes": 53687091200,
             "type": "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", "type_name": "Microsoft basic data",
             "uuid": "bc000000-0000-4000-8000-0000000000f4", "links": [], "holders": [], "mounted_at": [],
             "content": {"type": "ntfs", "usage": "filesystem", "uuid": "01D8A2B3C4D5E6F7", "label": "Windows"}}]"#,
    );
    let plain = answers(tp, "plain", r#", "recovery_key": false"#);
    let (d, _) = set_up(&mut t, &plain, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Refused, "uncovered"), "{e:?}");
    assert!(
        e.text.starts_with("vda4 (ntfs, UUID 01D8A2B3C4D5E6F7"),
        "{e:?}"
    );
    assert!(!t.paths.state.exists() && !t.paths.bundle.exists());

    let leave = answers(
        tp,
        "leave",
        r#", "recovery_key": false, "disks": {"leave_out": ["01d8a2b3c4d5e6f7"]}"#,
    );
    let (d, rep) = set_up(&mut t, &leave, false);
    d.unwrap();
    let said = "vda4 (ntfs, UUID 01D8A2B3C4D5E6F7, label \"Windows\"): left out by setup";
    assert!(
        rep.said.iter().any(|l| l.starts_with(said)),
        "{:?}",
        rep.said
    );
    let c = config(&t);
    assert_eq!(c.disks, ["QM00001"]);
    assert_eq!(
        c.left_out,
        [LeftOut {
            id: LeftOutId::Uuid("01D8A2B3C4D5E6F7".into()),
            path: None
        }]
    );
    let mut rep = Report::default();
    let r = run::run(
        &mut t,
        &Options {
            dry_run: true,
            no_stick: true,
        },
        &mut rep,
    );
    assert!(r.is_ok(), "{r:?} {:?}", rep.said);
    assert!(
        rep.said.iter().any(|l| l.starts_with(said)),
        "{:?}",
        rep.said
    );

    // Setup again, the partition gone: the earlier entry is named.
    t.layout = without;
    let again = answers(
        tp,
        "again",
        r#", "recovery_key": false, "adopt_empty": true"#,
    );
    let (d, rep) = set_up(&mut t, &again, false);
    d.unwrap();
    assert!(config(&t).left_out.is_empty());
    let gone =
        "config.json left out the file system with UUID 01D8A2B3C4D5E6F7: it is no longer left out";
    assert!(rep.said.iter().any(|l| l == gone), "{:?}", rep.said);
}

/// PROGRAM as a script that writes its arguments to LOG, then runs it.
fn recorded(at: &Path, program: &Path, log: &Path) {
    write(
        at,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            program.display()
        )
        .as_bytes(),
    );
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Every file under DIR that holds one of WHAT, but SKIP.
fn holding(dir: &Path, what: &[&str], skip: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = p.symlink_metadata().unwrap();
            if m.is_dir() {
                todo.push(p);
            } else if m.is_file() && !skip.contains(&p) {
                let b = std::fs::read(&p).unwrap();
                if what
                    .iter()
                    .any(|w| b.windows(w.len()).any(|x| x == w.as_bytes()))
                {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// A person at a terminal, whose answers are FILE's but the login's
/// password, typed from LOGINS in turn.
struct Typed {
    file: FromFile,
    logins: Vec<&'static str>,
    /// What was asked, in order, as far as this test looks.
    asked: Vec<&'static str>,
}

impl Ask for Typed {
    fn interactive(&self) -> bool {
        true
    }
    fn show(&mut self, line: &str) {
        panic!("refused: {line}");
    }
    fn bundle(&mut self) -> Option<PathBuf> {
        self.file.bundle()
    }
    fn disk(
        &mut self,
        d: &setup::disks::Disk,
        earlier: bool,
    ) -> Result<setup::disks::Choice, Stop> {
        self.file.disk(d, earlier)
    }
    fn leave_out(&mut self, item: &bko_backup::tree::Item, earlier: bool) -> Result<bool, Stop> {
        self.file.leave_out(item, earlier)
    }
    fn disks_done(&mut self, disks: &[setup::disks::Disk]) -> Result<(), Stop> {
        self.file.disks_done(disks)
    }
    fn target(&mut self, offers: &[TargetOffer], suggest: &str) -> Result<TargetAnswer, Stop> {
        self.file.target(offers, suggest)
    }
    fn login_password(&mut self, _shown: &str) -> Result<Pw, Stop> {
        self.asked.push("login_password");
        Ok(Pw::new(self.logins.remove(0).to_string()).unwrap())
    }
    fn login_again(&mut self, _shown: &str) -> Result<bool, Stop> {
        self.asked.push("login_again");
        Ok(!self.logins.is_empty())
    }
    fn new_password(&mut self) -> Result<Pw, Stop> {
        self.asked.push("new_password");
        self.file.new_password()
    }
    fn password(&mut self, attempt: u32) -> Result<Pw, Stop> {
        self.asked.push("password");
        self.file.password(attempt)
    }
    fn adopt_empty(&mut self, shown: &str) -> Result<bool, Stop> {
        self.file.adopt_empty(shown)
    }
    fn keyboard(&mut self, offers: &[setup::offers::KeyboardOffer]) -> Result<Keyboard, Stop> {
        self.asked.push("keyboard");
        self.file.keyboard(offers)
    }
    fn hint(&mut self) -> Result<Option<String>, Stop> {
        self.file.hint()
    }
    fn recovery(&mut self, has_one: bool) -> Result<bool, Stop> {
        self.file.recovery(has_one)
    }
    fn confirm(&mut self, question: &str) -> Result<bool, Stop> {
        self.file.confirm(question)
    }
    fn words(&mut self, w: &bko_holt::recovery::Words) -> Result<(), Stop> {
        self.file.words(w)
    }
    fn excludes(&mut self, kept: &[String]) -> Result<Vec<String>, Stop> {
        self.file.excludes(kept)
    }
    fn hooks(
        &mut self,
        kept: &[bko_backup::config::Hook],
        offers: &[bko_backup::hook::Offer],
    ) -> Result<Vec<bko_backup::config::Hook>, Stop> {
        self.file.hooks(kept, offers)
    }
    fn first_run(&mut self) -> Result<bool, Stop> {
        self.file.first_run()
    }
}

/// The stick T has, just written with the answer REP says (`whole`): its
/// warnings.  Nothing on it, its config partition's raw bytes included,
/// holds one of SECRETS, and its copy of system.json names URL.
fn stick_without(t: &Test, rep: &Report, url: &str, secrets: &[&str]) -> Vec<String> {
    let out = rep
        .stick
        .clone()
        .unwrap_or_else(|| panic!("no stick: {:?}", rep.said));
    assert_eq!(out.get_str("answer"), Some("whole"), "{}", out.compact());
    let fx = t.stick.as_ref().unwrap();
    let has = |b: &[u8], w: &str| b.windows(w.len()).any(|x| x == w.as_bytes());
    let files = fx.files("sdc");
    let copy = files
        .iter()
        .find(|(p, _)| p.ends_with("/system.json"))
        .unwrap_or_else(|| panic!("{:?}", files.keys()))
        .1;
    assert!(has(copy, url));
    let raw = std::fs::read(fx.tree.p("/dev/sdc3")).unwrap();
    assert!(has(&raw, url), "the partition searched is the one written");
    for w in secrets {
        assert!(!has(&raw, w), "the config partition holds {w}");
        for (p, b) in &files {
            assert!(!has(b, w), "{p} holds {w}");
        }
    }
    out.arr_at(&["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

#[test]
fn whole_setup_with_a_rest_login() {
    const LOGIN: &str = "n/a s@fe:100%";
    const ENCODED: &str = "n%2Fa%20s%40fe%3A100%25";
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb12");
    let tp = tmp.path();
    // What both programs were given, as `ps` would show it.
    let argv = tp.join("argv.log");
    recorded(&tp.join("rec/rustic-bko"), &rustic_bko, &argv);
    recorded(&tp.join("rec/bko-holt"), &holt, &argv);
    let mut t = machine(tp, &tp.join("rec/rustic-bko"), &tp.join("rec/bko-holt"));
    let paths = t.paths.clone();
    let repo = tp.join("server");
    let port = restserver::rest_server(repo.clone(), Some(format!("bko:{LOGIN}")));
    let url = format!("rest:http://bko@127.0.0.1:{port}/m");
    let answers = |name: &str, url: &str, login: &str| {
        let login_file = tp.join(format!("{name}-login"));
        write_secret(&login_file, format!("{login}\n").as_bytes());
        let p = tp.join(format!("{name}.json"));
        write(
            &p,
            format!(
                r#"{{"format": "bko-backup-answers", "schema": 1,
                    "target": {{"kind": "rest", "url": "{url}", "login_password_file": "{}"}},
                    "password_file": "{}", "keyboard": "ssh", "recovery_key": false}}"#,
                login_file.display(),
                tp.join("pw").display()
            )
            .as_bytes(),
        );
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        p
    };
    let quiet = |said: &str| {
        for p in [LOGIN, ENCODED, "wrong%21"] {
            assert!(!said.contains(p), "{said}");
        }
    };

    // The wrong password: said that it may be the login, nothing kept.
    let (d, rep) = set_up(&mut t, &answers("wrong", &url, "wrong!"), false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "init_failed"), "{e:?}");
    assert!(
        e.text.contains("may have refused the login; check"),
        "{e:?}"
    );
    assert!(
        rep.said.iter().any(|l| l.contains("refused the login")),
        "{:?}",
        rep.said
    );
    quiet(&format!("{e:?} {:?}", rep.said));
    assert!(!repo.join("config").exists() && !paths.state.join("rest-url").exists());

    // A login file others may read: refused before the server is asked.
    let open = answers("open", &url, LOGIN);
    std::fs::set_permissions(
        tp.join("open-login"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let (d, rep) = set_up(&mut t, &open, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"), "{e:?}");
    assert!(e.text.contains("open-login: it has mode 644"), "{e:?}");
    quiet(&format!("{e:?} {:?}", rep.said));
    std::fs::remove_file(tp.join("open-login")).unwrap();
    assert!(!repo.join("config").exists());

    // The right one: the repository made there, the login kept 0600.
    let (d, rep) = set_up(&mut t, &answers("right", &url, LOGIN), false);
    let done = d.unwrap();
    quiet(&format!("{:?}", rep.said));
    let kept = paths.state.join("rest-url");
    assert_eq!(
        std::fs::read_to_string(&kept).unwrap(),
        format!("rest:http://bko:{ENCODED}@127.0.0.1:{port}/m\n")
    );
    let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let c = config(&t);
    assert_eq!(c.target, Target::Rest { url: url.clone() });
    assert_eq!(c.repository_id, done.repository_id);

    // A run, its read-back through bko-holt and its stick included; a
    // check; status.
    t.stick = Some(Fixture::with_stick("sdc", StickKind::Usb));
    let _turn = turn();
    let mut rep = Report::default();
    let o = Options {
        dry_run: false,
        no_stick: false,
    };
    let r = run::run(&mut t, &o, &mut rep);
    assert_eq!(
        run::decide::exit_of(&r),
        Exit::Checked,
        "{r:?} {:?}",
        rep.said
    );
    quiet(&format!("{:?}", rep.said));
    let warned = stick_without(&t, &rep, &url, &[LOGIN, ENCODED]);
    assert!(
        !warned.iter().any(|w| w == "rest_login_unsupported"),
        "{warned:?}"
    );
    // `bko-backup stick`, to a stick whose image is from before BB12:
    // written, and said that it can't log in.
    let mut old = Fixture::with_stick("sdc", StickKind::Usb);
    let marker = bko_backup::stick::fixture::marker();
    let before = marker.replace(", \"repo_file\"", "");
    assert_ne!(before, marker);
    old.marker_text("/dev/sdc1", &before);
    t.stick = Some(old);
    let mut rep = Report::default();
    bko_backup::stick::cmd::stick(&mut t, &bko_backup::stick::find::Ask::default(), &mut rep)
        .unwrap();
    quiet(&format!("{:?}", rep.said));
    let warned = stick_without(&t, &rep, &url, &[LOGIN, ENCODED]);
    assert!(
        warned.iter().any(|w| w == "rest_login_unsupported"),
        "{warned:?}"
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("can't log in to the server")),
        "{:?}",
        rep.said
    );
    t.stick = None;
    let mut rep = Report::default();
    run::check::check(&mut t, true, false, &mut rep).unwrap();
    quiet(&format!("{:?}", rep.said));
    let s = bko_backup::status::gather(&mut t).unwrap();
    assert_eq!(s.backups.as_ref().unwrap().snapshots, 1);
    let doc = bko_backup::status::doc(&s).compact();
    quiet(&format!("{}{doc}", bko_backup::status::human(&s)));
    assert!(doc.contains(&url), "{doc}");

    // The backup's own system.json, the document a stick's copy is made
    // of, has the address and no password.
    let sys = std::process::Command::new(&rustic_bko)
        .arg("-r")
        .arg(&repo)
        .arg("--password-file")
        .arg(tp.join("pw"))
        .args(["--no-progress", "--no-cache", "dump"])
        .arg("latest:/.bko-holt/system.json")
        .output()
        .unwrap();
    let sys = String::from_utf8(sys.stdout).unwrap();
    assert!(sys.contains(&url), "{sys}");
    quiet(&sys);

    // Setup again takes the repository, the login typed again.
    let (d, _) = set_up(&mut t, &answers("again", &url, LOGIN), false);
    assert_eq!(d.unwrap().repository_id, done.repository_id);

    // Both programs ran; neither was given the login, nor is it in any
    // file but rest-url and the answers' (the tree, the logs, the
    // server's repository, the folder in RAM).
    let ran = std::fs::read_to_string(&argv).unwrap();
    assert!(
        ran.contains("snapshot-layout")
            && ran.contains("--repo-file")
            && ran.contains("luks-headers"),
        "{ran}"
    );
    assert!(!ran.contains("--repository rest:http://bko"), "{ran}");
    let skip = [kept, tp.join("right-login"), tp.join("again-login")];
    assert_eq!(holding(tp, &[LOGIN, ENCODED], &skip), Vec::<PathBuf>::new());
}

/// At a terminal a login's password typed wrong is asked for again as soon
/// as the server gives no repository, before the repository's password and
/// all that follows it; the server then found empty, a new repository is
/// made with the right one.
#[test]
fn a_mistyped_login_is_asked_again_at_once() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb12-typed");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    let paths = t.paths.clone();
    let repo = tp.join("server");
    let port = restserver::rest_server(repo.clone(), Some("bko:r/ght one".into()));
    let url = format!("rest:http://bko@127.0.0.1:{port}/m");
    let p = tp.join("typed.json");
    write(
        &p,
        format!(
            r#"{{"format": "bko-backup-answers", "schema": 1,
                "target": {{"kind": "rest", "url": "{url}", "login_password_file": "/not/read"}},
                "password_file": "{}", "keyboard": "ssh", "recovery_key": false,
                "adopt_empty": true}}"#,
            tp.join("pw").display()
        )
        .as_bytes(),
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut typed = |logins: &[&'static str]| {
        let mut rep = Report::default();
        let mut ask = Typed {
            file: FromFile::new(Answers::read(&p).unwrap()),
            logins: logins.to_vec(),
            asked: Vec::new(),
        };
        let done = setup::setup(
            &mut t,
            &setup::Options { new_id: false },
            &mut ask,
            &mut rep,
        );
        for l in ["wr/ng", "wr%2Fng", "r/ght", "r%2Fght"] {
            assert!(!format!("{:?}", rep.said).contains(l), "{:?}", rep.said);
        }
        (done, ask.asked)
    };
    let (done, asked) = typed(&["wr/ng", "wr/ng 2", "r/ght one"]);
    let id = done.unwrap().repository_id;
    assert_eq!(
        asked,
        [
            "login_password",
            "login_again",
            "login_password",
            "login_again",
            "login_password",
            // (No repository there with the right one either: go on.)
            "login_again",
            "new_password",
            "keyboard"
        ]
    );
    assert!(repo.join("config").exists());
    assert_eq!(
        std::fs::read_to_string(paths.state.join("rest-url")).unwrap(),
        format!("rest:http://bko:r%2Fght%20one@127.0.0.1:{port}/m\n")
    );
    // The repository there: mistyped once, then opened.
    let (done, asked) = typed(&["wr/ng", "r/ght one"]);
    assert_eq!(done.unwrap().repository_id, id);
    assert_eq!(
        asked,
        [
            "login_password",
            "login_again",
            "login_password",
            "password",
            "keyboard"
        ]
    );
}

/// QA 9: a layout `bko-holt load` would refuse (an XFS with a realtime
/// section).  Setup stops on it; a run on a machine set up before says it,
/// and what the dump warns of, and saves the files all the same.
#[test]
fn a_layout_load_would_refuse() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-qa9");
    let tp = tmp.path();
    let mut t = machine(tp, &rustic_bko, &holt);
    let good = t.layout.clone();
    let warning = "vda4 holds an XFS with a realtime section (4096 blocks): a test's";
    let mut v = bko_holt::json::parse(&with_partitions(
        &good,
        r#"[{"name": "vda4", "path": "/dev/vda4", "number": 4, "start_lba": 32, "sectors": 8,
             "size_bytes": 32768, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "type_name": "Linux filesystem",
             "uuid": "bc000000-0000-4000-8000-0000000000f4", "links": [], "holders": [], "mounted_at": ["/data"],
             "content": {"type": "xfs", "usage": "filesystem", "uuid": "bc000000-0000-4000-8000-0000000000f5",
                         "label": null, "realtime_blocks": 4096}}]"#,
    ))
    .unwrap();
    v.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(
            bko_holt::json::parse(
                r#"{"path": "/data", "from": "/data", "source": "/dev/vda4", "device": "vda4", "fstype": "xfs", "subvol": null}"#,
            )
            .unwrap(),
        );
    v.put("warnings", Value::Arr(vec![Value::from(warning)]));
    let bad = v.compact();
    let file = answers(tp, "plain", r#", "recovery_key": false"#);
    t.layout.clone_from(&bad);
    let (d, _) = set_up(&mut t, &file, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Refused, "load_refuses"), "{e:?}");
    let refused = "a restore would be refused: vda4: its XFS has a realtime section";
    assert!(e.text.starts_with(refused), "{e:?}");
    assert!(!t.paths.state.exists() && !t.paths.bundle.exists());

    t.layout = good;
    set_up(&mut t, &file, false).0.unwrap();
    t.layout = bad;
    write(&t.tree.join("data/a"), b"a file on it\n");
    let _turn = turn();
    let mut rep = Report::default();
    let r = run::run(
        &mut t,
        &Options {
            dry_run: false,
            no_stick: true,
        },
        &mut rep,
    );
    assert_eq!(
        run::decide::exit_of(&r),
        Exit::Checked,
        "{r:?} {:?}",
        rep.said
    );
    for l in [warning, refused] {
        assert!(rep.said.iter().any(|x| x.starts_with(l)), "{:?}", rep.said);
    }
}
