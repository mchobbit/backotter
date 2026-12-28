//! BB4's proof (docs/design/bko-backup.md, build steps): a store store.rs
//! writes on a real file system, around a real repository, is found by
//! `bko-store scan --json` (the stick's helper, run as it is) and by
//! bko-rescue's scan (the real bko-rescue, driven on a pty: `rescue_found.py`).
//!
//! Needs, else it says so and passes:
//! - `BKO_BACKUP_TEST_SCAN_TOP`: the top of a file system on a partition
//!   (bko-store scans partitions, disks, md, LVM and dm, not a bare loop
//!   device), mounted and writable by this user: store-scan.sh makes one on
//!   a partitioned loop device, in a mount namespace of its own;
//! - `BKO_BACKUP_TEST_RUSTIC`: rustic-bko;
//! - `BKO_BACKUP_TEST_RESCUE` (optional): bko-rescue, for its scan.
//!
//! The scan is run with `--no-mount`: it lists the file systems already
//! mounted, so a shared test host's other disks are never mounted by it
//! (bko-rescue's scan goes through a `bko-store` that adds the flag).

#![cfg(target_os = "linux")]
#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one proof, step after step"
)]

use bko_backup::installid::InstallId;
use bko_backup::rustic::{AddFile, Backup, Cache, Repo, Rustic, TagChange, UNCHECKED};
use bko_backup::store::{self, Logs, Readme, Store};
use bko_backup::system::{self, Capture, How, Inputs, Repository};
use bko_holt::json::{Value, parse};
use bko_holt::testutil::TempDir;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
const PW: &str = "correct horse battery";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn env_path(k: &str) -> Option<PathBuf> {
    let p = std::env::var_os(k).map(PathBuf::from);
    if p.is_none() {
        eprintln!("{k} is not set: the scan isn't tested here");
    }
    p
}

fn write(p: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn bko_store_and_bko_rescue_find_the_store() {
    let Some(top) = env_path("BKO_BACKUP_TEST_SCAN_TOP") else {
        return;
    };
    let Some(exe) = env_path("BKO_BACKUP_TEST_RUSTIC") else {
        return;
    };
    let top = std::fs::canonicalize(top).unwrap();
    let t = TempDir::new("bkob-bb4-scan");
    let tp = t.path();
    let pw = tp.join("password");
    write(&pw, PW.as_bytes());
    std::fs::set_permissions(&pw, std::fs::Permissions::from_mode(0o600)).unwrap();

    // The store and the machine's folder, as a run's step 15 makes them.
    let s = Store::open(&top, &bko_holt::report::rfc3339(now())).unwrap();
    let id = InstallId::parse(ID).unwrap();
    let m = s.machine(&id).unwrap();
    let repo_path = m.repo().unwrap();
    let mut r = Rustic::new(
        &exe,
        &tp.join("run"),
        &pw,
        Repo::local(&repo_path).unwrap(),
        Cache::Dir(tp.join("cache")),
    )
    .unwrap();
    r.log_to(std::fs::File::create(tp.join("rustic.log")).unwrap());
    let config = r.init().unwrap();

    // Two backups of a small tree as /, each with its own system.json (a
    // corpus dump's): the first checked, the second left unchecked.
    let dump =
        std::fs::read_to_string(repo_root().join("holt/tests/corpus/debian13/src.json")).unwrap();
    let layout = parse(&dump).unwrap();
    let host = layout.str_at(&["host", "hostname"]).unwrap().to_string();
    let os = layout.str_at(&["os", "pretty_name"]).unwrap().to_string();
    let tree = tp.join("tree");
    write(&tree.join("etc/hostname"), format!("{host}\n").as_bytes());
    write(&tree.join("srv/cache/x"), b"left out\n");
    let mut ids = Vec::new();
    for n in 1..=2u64 {
        write(&tree.join("home/u/notes"), format!("run {n}\n").as_bytes());
        let doc = system::build(&Inputs {
            layout: &layout,
            install_id: &id,
            sequence: n,
            written: now(),
            written_by: system::written_by(),
            repository: Repository::Local {
                url: repo_path.to_str().unwrap().into(),
            },
            repository_id: config.id.clone(),
            snapshot_root: None,
            capture: vec![Capture {
                path: "/".into(),
                fstype: "ext4".into(),
                how: How::Live,
            }],
            at_setup: None,
            layouts_since: None,
            since_unread: false,
            password_hint: None,
        })
        .unwrap();
        let sys_file = tp.join(format!("system-{n}.json"));
        write(&sys_file, system::render(&doc).unwrap().as_bytes());
        let saved = r
            .backup(&Backup {
                tree: tree.clone(),
                host: host.clone(),
                tags: vec!["excluded:/srv/cache".into()],
                globs: vec![],
                add_files: vec![AddFile {
                    at: "/.bko-holt/system.json".into(),
                    file: sys_file,
                }],
            })
            .unwrap();
        ids.push(saved.snapshot.id.clone());
        // Distinct minutes are not needed: bko-store sorts by time, then ID.
    }
    let checked = r
        .tag(&ids[0], &TagChange::Remove(vec![UNCHECKED.into()]))
        .unwrap();
    let snaps = r.snapshots().unwrap();
    assert_eq!(snaps.len(), 2);
    let newest = snaps.iter().find(|x| x.id == ids[1]).unwrap();
    assert!(newest.has_tag(UNCHECKED));

    // backups.txt, README.txt and the run's logs.
    m.write_backups_txt(&snaps).unwrap();
    let disks = store::readme_disks(&layout);
    m.write_readme(&store::readme(&Readme {
        hostname: &host,
        os: &os,
        install_id: &id,
        fs_uuid: "5a1e77c0-0000-4000-8000-000000000001",
        checked: &checked,
        newest: Some(newest),
        disks: &disks,
        encrypted: false,
        luks_headers: false,
        recovery_key: true,
        left_out: &[],
    }))
    .unwrap();
    let var = Logs::open(&tp.join("var-log-backotter")).unwrap();
    let run = var
        .new_run(&store::log_stamp(i64::try_from(now()).unwrap()))
        .unwrap();
    std::fs::copy(tp.join("rustic.log"), var.run_path(&run).join("run.log")).unwrap();
    let (copied, files) = m.logs().unwrap().copy_run(&var.run_path(&run)).unwrap();
    assert_eq!((copied.as_str(), files), (run.as_str(), 1));
    let backups_txt = std::fs::read_to_string(m.path().join("backups.txt")).unwrap();
    eprintln!("backups.txt:\n{backups_txt}");
    eprintln!(
        "README.txt:\n{}",
        std::fs::read_to_string(m.path().join("README.txt")).unwrap()
    );

    // bko-store's scan, as bko-rescue runs it (with --no-mount here).
    let bko_store = repo_root().join("stick/layer/usr/local/bin/bko-store");
    let out = Command::new("python3")
        .arg("-I")
        .arg(&bko_store)
        .args(["scan", "--no-mount", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let scan = parse(String::from_utf8(out.stdout).unwrap().trim()).unwrap();
    assert_eq!(scan.get_str("format"), Some("bko-store-scan"));
    let ours: Vec<&Value> = scan
        .arr_at(&["stores"])
        .iter()
        .filter(|st| st.get_str("top") == top.to_str())
        .collect();
    assert_eq!(
        ours.len(),
        1,
        "the store at {}: {}",
        top.display(),
        scan.compact()
    );
    let st = ours[0];
    eprintln!("bko-store scan --json found: {}", st.compact());
    let machines = st.arr_at(&["machines"]);
    assert_eq!(machines.len(), 1);
    let f = &machines[0];
    assert_eq!(f.get_str("id"), Some(ID));
    assert_eq!(f.get_str("layout"), Some("store"));
    assert_eq!(f.get_str("repo"), repo_path.to_str());
    assert_eq!(f.get_str("hostname"), Some(host.as_str()));
    assert_eq!(f.get_str("os"), Some(os.as_str()));
    assert_eq!(f.get_bool("finished"), Some(true));
    assert_eq!(f.get_u64("backups"), Some(2));
    assert_eq!(f.get_u64("checked"), Some(1));
    let minute = |x: &bko_backup::rustic::parse::Snapshot| {
        let n = store::backup_name(x.utc.0);
        format!(
            "20{}-{}-{}T{}:{}:00Z",
            &n[3..5],
            &n[5..7],
            &n[7..9],
            &n[9..11],
            &n[11..13]
        )
    };
    let newest_listed = snaps
        .iter()
        .max_by(|a, b| a.utc.0.cmp(&b.utc.0).then_with(|| a.id.cmp(&b.id)))
        .unwrap();
    assert_eq!(f.get_str("newest"), Some(minute(newest_listed).as_str()));
    assert_eq!(f.get_str("newest_checked"), Some(minute(&checked).as_str()));

    // bko-rescue's scan: the real program on a pty, its found list, the
    // password, and the machine's backups listed from the repository.
    let Some(rescue) = env_path("BKO_BACKUP_TEST_RESCUE") else {
        return;
    };
    let disk = st
        .at(&["disk", "size_bytes"])
        .and_then(Value::as_u64)
        .unwrap();
    let out = Command::new("python3")
        .arg("-I")
        .arg(repo_root().join("backup/tests/rescue_found.py"))
        .arg(&rescue)
        .arg(&exe)
        .arg(&bko_store)
        .arg(&pw)
        .arg(&top)
        .arg(&host)
        .arg(disk.to_string())
        .arg(tp.join("rescue"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    eprintln!(
        "rescue_found.py:\n{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "bko-rescue didn't find the store");
}

/// `Machine::pin` (root only: store-scan.sh runs it as root, with
/// `--ignored`, in its mount namespace, after the proof above): the
/// repository's path for rustic-bko stays in the machine's folder when
/// another user renames `backotter/` and puts a link in its place, and the
/// mount is nosuid, nodev, noexec.  A machine folder another user owns
/// (the proof's, the test user's) is refused.
#[test]
#[ignore = "root only: store-scan.sh runs it"]
fn pinned_repository_as_root() {
    let Some(top) = env_path("BKO_BACKUP_TEST_SCAN_TOP") else {
        return;
    };
    assert_eq!(bko_holt::sys::euid(), 0, "run as root");
    let top = std::fs::canonicalize(top).unwrap();
    let s = Store::open(&top, &bko_holt::report::rfc3339(now())).unwrap();
    let e = s.machine(&InstallId::parse(ID).unwrap()).unwrap_err();
    assert!(e.contains("is owned by user"), "{e}");
    eprintln!("the test user's machine folder, as root: {e}");

    let id = InstallId::parse("pin-test").unwrap();
    let m = s.machine(&id).unwrap();
    std::fs::create_dir(m.path().join("repo")).unwrap();
    let t = std::env::temp_dir().join(format!("bkob-bb4-pin-{}", std::process::id()));
    std::fs::create_dir(&t).unwrap();
    let at = t.join("machine");
    let repo = m.pin(&at).unwrap();
    assert_eq!(repo, at.join("repo"));
    let info = std::fs::read_to_string("/proc/thread-self/mountinfo").unwrap();
    let mounts = bko_holt::mounts::parse_mountinfo(&info);
    let mnt = bko_backup::ns::mount_at(&mounts, &at).unwrap();
    assert_eq!(Path::new(&mnt.target), at);
    for o in ["nosuid", "nodev", "noexec"] {
        assert!(mnt.options.split(',').any(|x| x == o), "{}", mnt.options);
    }

    // backotter/ moved aside and a link put in its place, as another user
    // who can write the drive's top could do while the run goes on.
    let elsewhere = t.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let store = top.join("backotter");
    let moved = top.join("backotter.moved");
    std::fs::rename(&store, &moved).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &store).unwrap();
    std::fs::write(repo.join("config"), "x").unwrap();
    let landed = moved.join("machines/pin-test/repo/config");
    let ok = landed.is_file() && std::fs::read_dir(&elsewhere).unwrap().count() == 0;
    std::fs::remove_file(&store).unwrap();
    std::fs::rename(&moved, &store).unwrap();
    let st = Command::new("umount").arg(&at).status().unwrap();
    assert!(st.success());
    std::fs::remove_dir_all(m.path()).unwrap();
    std::fs::remove_dir_all(&t).unwrap();
    assert!(ok, "the write didn't land in the machine's own folder");
    eprintln!("pinned: the write went to {}", landed.display());
}
