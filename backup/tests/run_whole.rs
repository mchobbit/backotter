//! BB6's whole run (docs/design/bko-backup.md, "Run sequence"): the run
//! sequence and `check` over a test `Host` (a corpus dump, a tree in a
//! temporary folder, a local store) with the real rustic-bko and bko-holt,
//! named by `BKO_BACKUP_TEST_RUSTIC` and `BKO_BACKUP_TEST_HOLT`; without
//! them the test says so and passes.  No root needed (as root, the
//! partial case is skipped: root reads every file).
//!
//! In order: a dry run (nothing written); a run that passes (checked,
//! system.json and a LUKS2 header in the snapshot and read back by
//! bko-holt, the store's files, the logs, the state's sequence, the
//! capture table); the snapshot step's checks (BB8: busy right before and
//! right after the snapshots, exit 4; the layout changed before them,
//! exit 1 with nothing saved; the ESP and a package database moved during
//! the read, exit 1 and tagged `inconsistent:WHAT`; LVM's watch: a thin
//! pool at its ceiling, rustic-bko stopped, nothing saved, the LV held
//! live in state's lvm-live, and a classic snapshot overflowed, before
//! and after the backup was saved); the busy system and
//! the absent drive (exit 4); a second run (its read the new
//! packs); a partial run (exit 5, `partial:N`); damage found by `check
//! --full` (exit 6, the mark), the next run stopped by it (6), `check
//! --repair` (the pack moved out, the snapshots that lost blobs tagged
//! bko-damaged), then a run that passes (the parent's missing blobs read
//! again: not partial); a pack deleted from the drive, a repair stopped
//! between its take-out and `repair index`, and a damaged tree pack (the
//! newest snapshot's root tree), each repaired and a run after it
//! checked; another machine's repository (exit 3).  The hooks (BB9):
//! `tests/hooks_whole.rs`.

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one run after another, as a machine makes them"
)]

#[path = "data/release/offer.rs"]
mod offer;

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start, check};
use bko_backup::rustic::{AddFile, Backup, Cache, Repo, Rustic, TagChange};
use bko_backup::snap;
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID_A: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const ID_B: &str = "1f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";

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

struct Test {
    paths: Paths,
    drive: PathBuf,
    /// The repository every run is given (as `Machine::pin` would).
    repo: PathBuf,
    plugged: bool,
    busy: Vec<String>,
    layout: String,
    header: Vec<u8>,
    /// The LUKS2 volumes whose headers the dump keeps (all HEADER): each
    /// device, and its header's file.
    headers: Vec<(&'static str, &'static str)>,
    tree: PathBuf,
    /// Bytes put in the kept header's place in D after the dump (between
    /// Run steps 3 and 9): what rustic-bko then reads isn't the header
    /// the dump kept.
    swap_header: Option<Vec<u8>>,
    /// The layout the dumps after a run's first give (step 6's second
    /// dump): one made between the dump and the snapshots.
    layout_again: Option<String>,
    /// The busy check (of a run's, counted from 1) that finds the system
    /// busy: 2 right before the snapshots, 3 right after.
    busy_at: Option<usize>,
    busy_calls: usize,
    /// Written in the tree once the backup read it (the tree released):
    /// a boot file system or a package database that moved during the
    /// read.
    after_read: Vec<(PathBuf, Vec<u8>)>,
    /// Written in the tree by every dump after a run's first (steps 6 and
    /// 10), as bko-holt's `rpm -qa` rewrites `rpmdb.sqlite-shm`
    /// and `-wal`: the run's own reads, which mustn't count as a package
    /// manager.
    dump_writes: Vec<(PathBuf, Vec<u8>)>,
    /// What the watch of the run's LVM snapshots finds (BB8: a thin pool
    /// at its ceiling, a classic snapshot overflowed), and whether it has
    /// stopped rustic-bko (`HALT` set before the backup).
    faults: Option<snap::lvm::Faults>,
    halt: bool,
    /// A rescue stick plugged in (BB10): a fixture's.
    stick: Option<bko_backup::stick::fixture::Fixture>,
    /// The bundle's rustic-bko replaced once the command has checked it, by
    /// one that isn't a program at all.
    replace: bool,
}

static HALT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn stick_media(&mut self) -> Option<&mut dyn bko_backup::stick::Media> {
        self.stick
            .as_mut()
            .map(|f| f as &mut dyn bko_backup::stick::Media)
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        self.busy_calls = 0;
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static std::sync::atomic::AtomicBool> {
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
        if std::mem::take(&mut self.replace) {
            let at = self.paths.rustic();
            std::fs::copy(&at, at.with_extension("was")).unwrap();
            std::fs::remove_file(&at).unwrap();
            write(&at, b"");
        }
        Ok(self.plugged.then(|| self.drive.clone()))
    }

    fn drive_facts(&mut self, uuid: &str) -> bko_backup::system::DriveFacts {
        assert_eq!(uuid, UUID);
        bko_backup::system::DriveFacts {
            label: Some("BKO BACKUP".into()),
            serial: Some("WX12".into()),
            fstype: Some("ext4".into()),
            luks_uuid: None,
        }
    }

    fn pin(&mut self, _m: &Machine) -> Result<PathBuf, String> {
        Ok(self.repo.clone())
    }

    fn busy(&mut self) -> Vec<String> {
        self.busy_calls += 1;
        if self.busy_at == Some(self.busy_calls) {
            return vec!["apt-get holds /var/lib/dpkg/lock-frontend".into()];
        }
        self.busy.clone()
    }

    fn hold_awake(&mut self, _say: &mut dyn FnMut(&str)) {}

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        // As dump --keep-luks-header=all: the headers kept in the run's
        // folder, named in storage.luks_headers.  The dumps after it (Run
        // steps 6 and 10) keep none.
        let text = if let Some(dir) = &req.luks.dir {
            for (_, file) in &self.headers {
                std::fs::write(Path::new(dir).join(file), &self.header).unwrap();
            }
            &self.layout
        } else {
            for (p, b) in &self.dump_writes {
                write(p, b);
            }
            self.layout_again.as_ref().unwrap_or(&self.layout)
        };
        let mut v = bko_holt::json::parse(text).unwrap();
        let entry = |(device, file): &(&str, &str)| {
            bko_holt::json::parse(&format!(
                r#"{{"device": "{device}", "file": "{file}", "bytes": {}, "sha256": "{}"}}"#,
                self.header.len(),
                bko_holt::bytes::sha256_hex(&self.header)
            ))
            .unwrap()
        };
        let entries = self.headers.iter().map(entry).collect();
        if let Value::Obj(top) = &mut v {
            if let Some((_, Value::Obj(storage))) = top.iter_mut().find(|(k, _)| k == "storage") {
                storage.retain(|(k, _)| k != "luks_headers");
                storage.push(("luks_headers".into(), Value::Arr(entries)));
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
        if let Some(b) = &self.swap_header {
            let p = self.paths.work.join("luks-headers/luks-vdb1.img");
            std::fs::remove_file(&p).unwrap();
            std::fs::write(&p, b).unwrap();
        }
        Ok(self.tree.clone())
    }

    fn release_tree(&mut self) -> Vec<String> {
        for (p, b) in self.after_read.drain(..) {
            write(&p, &b);
        }
        Vec::new()
    }

    fn watch_flag(&self) -> Option<&'static std::sync::atomic::AtomicBool> {
        HALT.store(self.halt, std::sync::atomic::Ordering::SeqCst);
        Some(&HALT)
    }

    fn snapshot_faults(&mut self) -> snap::lvm::Faults {
        self.faults.take().unwrap_or_default()
    }

    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            snap::listing::LISTING_MAX,
        )
    }

    fn package_marks(&mut self, paths: &[String]) -> std::collections::BTreeMap<String, String> {
        snap::listing::package_marks(&self.tree, paths)
    }
}

fn stick_fixture() -> bko_backup::stick::fixture::Fixture {
    bko_backup::stick::fixture::Fixture::with_stick(
        "sdc",
        bko_backup::stick::fixture::StickKind::Usb,
    )
}

/// The run REP wrote the stick with the newest snapshot's own system.json
/// (sequence SEQ), sticks.json says so, bko-holt's reader (bko-rescue's)
/// takes it, and `bko-backup stick` then finds it up to date.
fn stick_written(t: &mut Test, r: &Rustic, rep: &Report, seq: u64) {
    use bko_backup::stick::{MACHINES, find};
    let out = rep
        .stick
        .clone()
        .unwrap_or_else(|| panic!("no stick: {:?}", rep.said));
    assert_eq!(out.get_str("answer"), Some("whole"), "{}", out.compact());
    assert_eq!(out.get_u64("sequence"), Some(seq));
    let snap = r.snapshots().unwrap().into_iter().last().unwrap();
    let bko_backup::rustic::Dumped::Bytes(own) =
        r.dump(&snap.id, run::SYSTEM_JSON_AT, 64 << 20).unwrap()
    else {
        panic!("no system.json in {}", snap.id);
    };
    let files = t.stick.as_ref().unwrap().files("sdc");
    let at = format!("{MACHINES}/{ID_A}/system.json");
    assert_eq!(
        files.get(&at),
        Some(&own),
        "the stick's copy is the snapshot's"
    );
    let sticks = std::fs::read_to_string(t.paths.state.join("sticks.json")).unwrap();
    assert!(
        sticks.contains(bko_backup::stick::fixture::NEW_ID),
        "{sticks}"
    );
    // bko-rescue reads it as bko-holt's `stick` document.
    let img = std::fs::read(t.stick.as_ref().unwrap().tree.p("/dev/sdc3")).unwrap();
    let tree = bko_holt::stick::sample::linux_tree(&img, None);
    let sys = bko_holt::sys::Sys::sysroot(tree.root(), true);
    let (doc, code) = bko_holt::stick::document(&sys, None);
    assert_eq!(code, 0, "{}", doc.compact());
    let row = doc
        .arr_at(&["machines"])
        .iter()
        .find(|m| m.get_str("install_id") == Some(ID_A))
        .unwrap_or_else(|| panic!("{}", doc.compact()))
        .clone();
    assert_eq!(row.get_str("state"), Some("ok"), "{}", row.compact());
    // The drive passed on to bko-rescue, which finds it by them.
    assert_eq!(
        row.at(&["repository", "drive", "uuid"])
            .and_then(Value::as_str),
        Some(UUID),
        "{}",
        row.compact()
    );
    assert_eq!(
        row.str_at(&["repository", "drive", "path"]),
        Some(format!("backotter/machines/{ID_A}/repo").as_str())
    );
    assert!(row.at(&["repository", "url"]).is_some_and(Value::is_null));
    // `bko-backup stick`: the newest checked snapshot's, already there; by
    // the rustic-bko it checked, whatever replaces it.
    let mut rep2 = Report::default();
    t.replace = true;
    bko_backup::stick::cmd::stick(t, &find::Ask::default(), &mut rep2)
        .unwrap_or_else(|e| panic!("{e:?} {:?}", rep2.said));
    let at = t.paths.rustic();
    std::fs::rename(at.with_extension("was"), &at).unwrap();
    assert_eq!(
        rep2.stick.as_ref().and_then(|v| v.get_str("answer")),
        Some("up_to_date")
    );
}

/// `stick write` on T's stick, which ends well: what it says at its end.
fn image_written(t: &mut Test) -> Vec<String> {
    let fx = t.stick.as_mut().unwrap();
    fx.set_removable("sdc", true);
    fx.yes = true;
    let offer = offer::Offer::new();
    let (done, mut said) = offer.write_file(t, &offer.image);
    assert!(matches!(done, Ok(Exit::Checked)), "{done:?} {said:?}");
    let disk = std::fs::read(t.stick.as_ref().unwrap().tree.p("/dev/sdc")).unwrap();
    assert!(disk.starts_with(&offer::image()));
    said.split_off(said.len() - 2)
}

/// The stick, holding backup SEQ, given a later copy of this repository's
/// (as another copy of the machine, or a backup no longer checked, leaves):
/// refused by `bko-backup stick` (exit 3) and left as it is; a run whose
/// step 8 skips it (its `.sha256` doesn't match) is refused too, its
/// result unchanged; with a matching one the run numbers its backup after
/// it, and writes it.
fn later_on_the_stick(t: &mut Test, r: &Rustic, seq: u64) {
    use bko_backup::stick::{MACHINES, find};
    let at = format!("{MACHINES}/{ID_A}/system.json");
    let own = t.stick.as_ref().unwrap().files("sdc")[&at].clone();
    let mut v = bko_holt::json::parse(std::str::from_utf8(&own).unwrap()).unwrap();
    v.put("sequence", seq + 5);
    let later = v.pretty();
    let fx = t.stick.as_mut().unwrap();
    fx.put("sdc", &at, later.as_bytes());
    let was = fx.files("sdc");
    let sticks = std::fs::read(t.paths.state.join("sticks.json")).unwrap();
    let refused = |t: &mut Test, was: &std::collections::BTreeMap<String, Vec<u8>>| {
        let mut rep = Report::default();
        let e = bko_backup::stick::cmd::stick(t, &find::Ask::default(), &mut rep).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_newer"), "{e:?}");
        assert!(e.text.contains(&format!("backup {}", seq + 5)), "{e:?}");
        assert!(rep.stick.is_none());
        assert_eq!(&t.stick.as_ref().unwrap().files("sdc"), was);
        assert_eq!(
            std::fs::read(t.paths.state.join("sticks.json")).unwrap(),
            sticks
        );
    };
    refused(t, &was);
    // Its .sha256 is still backup SEQ's: the run doesn't take its number.
    let (d, rep) = run(t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    assert!(rep.stick.is_none());
    let line = rep
        .said
        .iter()
        .find(|l| l.contains("(stick_newer)"))
        .unwrap_or_else(|| panic!("{:?}", rep.said));
    assert!(!line.contains("writes it later"), "{line}");
    assert_eq!(t.stick.as_ref().unwrap().files("sdc"), was);
    // A whole copy: still refused by `bko-backup stick`, and the way out
    // its words name, a run, writes a later backup over it.
    let fx = t.stick.as_mut().unwrap();
    fx.put(
        "sdc",
        &format!("{at}.sha256"),
        bko_holt::stick::sample::sum(&later).as_bytes(),
    );
    let was = fx.files("sdc");
    refused(t, &was);
    let (d, rep) = run(t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    // It says which backup it took the place of.
    let line = rep
        .said
        .iter()
        .find(|l| l.contains(&format!("backup {} of the same repository", seq + 5)))
        .unwrap_or_else(|| panic!("{:?}", rep.said));
    assert!(line.contains("took its place"), "{line}");
    stick_written(t, r, &rep, seq + 6);
    // The next one replaces this machine's own: nothing to say.
    let (d, rep) = run(t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    assert!(
        !rep.said.iter().any(|l| l.contains("took its place")),
        "{:?}",
        rep.said
    );
    stick_written(t, r, &rep, seq + 7);
    last_by_sequence(t, r, seq + 7);
}

/// A checked snapshot stamped AHEAD seconds from now, its system.json TEXT,
/// tagged TAGS: its ID.
fn planted(t: &Test, r: &Rustic, ahead: u64, tags: &[&str], text: &str) -> String {
    let dir = t.tree.parent().unwrap().join(format!("planted-{ahead}"));
    write(&dir.join("tree/srv/x"), format!("{ahead}\n").as_bytes());
    write(&dir.join("system.json"), text.as_bytes());
    let b = Backup {
        tree: dir.join("tree"),
        host: "host-1".into(),
        tags: tags.iter().map(ToString::to_string).collect(),
        globs: Vec::new(),
        add_files: vec![AddFile {
            at: run::SYSTEM_JSON_AT.into(),
            file: dir.join("system.json"),
        }],
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let time = bko_holt::report::rfc3339(now + ahead);
    let mut args = b.args().unwrap();
    args.insert(1, format!("--time={} {}+0000", &time[..10], &time[11..19]));
    let out = std::process::Command::new(r.exe())
        .args(r.argv(&args).unwrap())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUSTIC_REPOSITORY", &t.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v = bko_holt::json::parse(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    let s = bko_backup::rustic::parse::snapshot(&v).unwrap();
    r.tag(&s.id, &TagChange::Remove(vec!["bko-unchecked".into()]))
        .unwrap()
        .id
}

/// `bko-backup stick` writes this tool's last backup (SEQ, on the stick) by
/// its number, whatever the times say: an older one stamped later (the
/// clock ran ahead at its run) and bko-stick-backup's later one with a low
/// number (it counts the snapshots) leave the stick up to date, not
/// refused; an empty stick gets SEQ's.  Another tool's with a higher
/// number, on the stick itself, is up to date too.
fn last_by_sequence(t: &mut Test, r: &Rustic, seq: u64) {
    use bko_backup::stick::{MACHINES, find};
    let at = format!("{MACHINES}/{ID_A}/system.json");
    let own = t.stick.as_ref().unwrap().files("sdc")[&at].clone();
    let numbered = |n: u64, by: &str| {
        let mut v = bko_holt::json::parse(std::str::from_utf8(&own).unwrap()).unwrap();
        v.put("sequence", n);
        v.put("written_by", by);
        v.pretty()
    };
    let stick = |t: &mut Test, answer: &str, n: u64| {
        let mut rep = Report::default();
        bko_backup::stick::cmd::stick(t, &find::Ask::default(), &mut rep)
            .unwrap_or_else(|e| panic!("{e:?} {:?}", rep.said));
        let out = rep.stick.unwrap();
        assert_eq!(out.get_str("answer"), Some(answer), "{:?}", rep.said);
        assert_eq!(out.get_u64("sequence"), Some(n), "{:?}", rep.said);
    };
    let ahead = planted(
        t,
        r,
        3600,
        &["bko-unchecked", "bko-backup"],
        &numbered(seq - 1, "bko-backup 0.1.0"),
    );
    stick(t, "up_to_date", seq);
    let offline = "bko-stick-backup (image)";
    let low = planted(t, r, 7200, &["bko-unchecked"], &numbered(2, offline));
    stick(t, "up_to_date", seq);
    t.stick = Some(stick_fixture());
    stick(t, "whole", seq);
    assert_eq!(t.stick.as_ref().unwrap().files("sdc")[&at], own);
    let text = numbered(seq + 9, offline);
    let high = planted(t, r, 10800, &["bko-unchecked"], &text);
    stick(t, "up_to_date", seq);
    let fx = t.stick.as_mut().unwrap();
    fx.put("sdc", &at, text.as_bytes());
    fx.put(
        "sdc",
        &format!("{at}.sha256"),
        bko_holt::stick::sample::sum(&text).as_bytes(),
    );
    stick(t, "up_to_date", seq + 9);
    r.forget(&[ahead, low, high]).unwrap();
}

fn run(t: &mut Test, dry: bool) -> (Result<usize, Stop>, Report) {
    let mut rep = Report::default();
    let done = run::run(
        t,
        &Options {
            dry_run: dry,
            no_stick: false,
        },
        &mut rep,
    );
    eprintln!(
        "== run: {:?}",
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    (done, rep)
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

fn code(d: &Result<usize, Stop>) -> Exit {
    run::decide::exit_of(d)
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

/// LAYOUT with an LVM group on a partition of its first disk, its one LV
/// (`dm-13`) active and a LUKS2 volume.
fn with_a_group(layout: &str) -> String {
    let mut l = bko_holt::json::parse(layout).unwrap();
    for (at, item) in [
        (
            &["storage", "disks", "0", "partitions"][..],
            r#"{"name": "vda23", "path": "/dev/vda23", "number": 23,
                "type": "e6d6d379-f507-44c2-a23c-238f2a3df928",
                "uuid": "bc000000-0000-4000-8000-000000000023", "links": [],
                "size_bytes": 32768, "start_lba": 184, "sectors": 8,
                "holders": ["dm-13"], "mounted_at": [],
                "content": {"type": "LVM2_member", "usage": "raid", "uuid": "data-pv"}}"#,
        ),
        (
            &["storage", "dm_devices"],
            r#"{"name": "dm-13", "path": "/dev/dm-13", "kind": "dm", "links": ["/dev/mapper/data-home"],
                "slaves": ["vda23"], "holders": [], "partition_table": null, "partitions": [], "mounted_at": [],
                "content": {"type": "crypto_LUKS", "usage": "crypto", "uuid": "l-3", "version": "2",
                            "keyslots": [{"id": "0"}], "tokens": []}}"#,
        ),
        (
            &["storage", "lvm", "volume_groups"],
            r#"{"name": "data", "id": "data", "extent_size_bytes": 4096,
                "physical_volumes": [{"name": "pv0", "id": "data-pv", "device": "vda23",
                                      "dev_size_bytes": 32768, "pe_start_bytes": 4096, "pe_count": 7}],
                "logical_volumes": [{"name": "home", "id": "home", "size_bytes": 4096, "active_device": "dm-13",
                                     "segments": [{"start_extent": 0, "extent_count": 1, "type": "striped",
                                                   "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
        ),
    ] {
        let Some(Value::Arr(list)) = l.at_mut(at) else {
            panic!("no {at:?}")
        };
        list.push(bko_holt::json::parse(item).unwrap());
    }
    l.compact()
}

fn config(repo_id: &str, extra: &str) -> String {
    format!(
        r#"{{"format": "bko-backup-config", "schema": 1,
            "target": {{"kind": "local", "uuid": "{UUID}"}},
            "repository_id": "{repo_id}", "disks": ["QM00001"], "asked_all": true,
            "excludes": ["/srv/skip"]{extra}}}"#
    )
}

/// Flips bytes in the middle of P.
fn damage(p: &Path) {
    let mut b = std::fs::read(p).unwrap();
    let mid = b.len() / 2;
    for x in &mut b[mid..mid + 16] {
        *x ^= 0x55;
    }
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(p, b).unwrap();
}

fn biggest(dir: &Path) -> PathBuf {
    let mut best: Option<(u64, PathBuf)> = None;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else if best.as_ref().is_none_or(|(n, _)| m.len() > *n) {
                best = Some((m.len(), e.path()));
            }
        }
    }
    best.unwrap().1
}

/// The packs in AFTER that BEFORE hasn't.
fn added(before: &[String], after: &[String]) -> Vec<String> {
    after
        .iter()
        .filter(|p| !before.contains(p))
        .cloned()
        .collect()
}

/// The biggest file of the packs IDS in REPO.
fn biggest_of(repo: &Path, ids: &[String]) -> PathBuf {
    ids.iter()
        .map(|id| repo.join("data").join(&id[..2]).join(id))
        .max_by_key(|p| std::fs::metadata(p).unwrap().len())
        .unwrap()
}

/// The tree packs the index names (`list indexpacks`, its type first).
fn tree_packs(t: &Test) -> Vec<String> {
    let r = rustic(t);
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

#[test]
fn whole_runs() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb6");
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
    // The bundle, with its sums.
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

    // The drive, its store and the machine's repository (setup: BB7).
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
        drive: drive.clone(),
        repo: repo.clone(),
        plugged: true,
        busy: Vec::new(),
        layout,
        header: {
            let mut h = b"LUKS\xba\xbe\x00\x02".to_vec();
            h.extend(noise(7, 16384 - 8));
            h
        },
        headers: vec![("/dev/vdb1", "luks-vdb1.img")],
        tree: tp.join("tree"),
        swap_header: None,
        layout_again: None,
        busy_at: None,
        faults: None,
        halt: false,
        busy_calls: 0,
        after_read: Vec::new(),
        dump_writes: Vec::new(),
        stick: None,
        replace: false,
    };
    private_dir(&paths.work);
    let r = rustic(&t);
    let cfg = r.init().unwrap();
    private(
        &paths.state.join("config.json"),
        config(&cfg.id, "").as_bytes(),
    );

    // The tree.
    let tree = t.tree.clone();
    write(&tree.join("etc/hostname"), b"debian13\n");
    write(&tree.join("srv/data/a"), &noise(1, 300_000));
    write(&tree.join("srv/skip/big"), &noise(2, 100_000));
    write(&tree.join(".bko-backup-snap/1/x"), b"a snapshot's\n");
    // The kept rescue images (D4 of distribution.md): one, and what a
    // backotter-get at work has.
    let images = tree.join("var/cache/backotter/images");
    write(&images.join("0.3.0/backotter-live.img"), &noise(8, 50_000));
    write(&images.join(".work/latest.json"), b"{}");
    write(&tree.join("var/cache/backotter/other"), b"kept\n");
    write(&tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"), &noise(6, 4096));
    write(&tree.join("var/lib/dpkg/status"), b"Package: base-files\n");

    // The rescue image on a stick, before any backup.
    t.stick = Some(stick_fixture());
    assert_eq!(
        image_written(&mut t),
        [
            "There is no checked backup yet. The next one writes this computer's record to the stick, if it is plugged in.",
            "You can take the stick out. Try it once: start this computer from it."
        ]
    );
    t.stick = None;

    // A dry run: nothing written.
    let (d, rep) = run(&mut t, true);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    assert!(rep.dry_run && rep.id.is_none());
    assert!(r.snapshots().unwrap().is_empty());
    assert!(!paths.logs.exists() || std::fs::read_dir(&paths.logs).unwrap().next().is_none());

    // The first run.
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let snaps = r.snapshots().unwrap();
    assert_eq!(snaps.len(), 1);
    let s = &snaps[0];
    assert_eq!(Some(&s.id), rep.id.as_ref());
    assert!(!s.tags.iter().any(|t| t == "bko-unchecked"), "{:?}", s.tags);
    assert!(
        s.tags.iter().any(|t| t == "excluded:/srv/skip"),
        "{:?}",
        s.tags
    );
    assert_eq!(s.hostname, "host-1");
    match r
        .dump(&s.id, "/.bko-holt/luks-headers/luks-vdb1.img", 1 << 20)
        .unwrap()
    {
        bko_backup::rustic::Dumped::Bytes(b) => assert_eq!(b, t.header),
        bko_backup::rustic::Dumped::NotInTree => panic!("no header in the snapshot"),
    }
    match r.dump(&s.id, "/srv/skip/big", 1 << 20).unwrap() {
        bko_backup::rustic::Dumped::NotInTree => {}
        bko_backup::rustic::Dumped::Bytes(_) => panic!("an excluded folder's contents backed up"),
    }
    let ls = std::process::Command::new(&rustic_bko)
        .args(["-P", "/dev/null", "--no-cache", "-r"])
        .arg(&repo)
        .args(["ls", &s.id])
        .env("RUSTIC_PASSWORD_FILE", paths.state.join("password"))
        .output()
        .unwrap();
    let ls = String::from_utf8(ls.stdout).unwrap();
    let mut cache: Vec<&str> = ls
        .lines()
        .map(|l| l.trim_start_matches('/'))
        .filter(|l| l.starts_with("var/cache/backotter/"))
        .collect();
    cache.sort_unstable();
    let want = ["var/cache/backotter/images", "var/cache/backotter/other"];
    assert_eq!(cache, want, "the images' folder, and nothing in it");
    assert!(
        !s.tags.iter().any(|t| t.contains("/var/cache")),
        "{:?}",
        s.tags
    );
    assert_eq!(
        std::fs::read_to_string(paths.state.join("sequence"))
            .unwrap()
            .trim(),
        "1"
    );
    assert!(paths.state.join("layouts-since").exists());
    assert!(m.path().join("backups.txt").exists());
    assert!(m.path().join("README.txt").exists());
    let log = rep.log.clone().unwrap();
    let result = std::fs::read_to_string(log.join("result.json")).unwrap();
    assert!(result.contains("\"exit\": 0"), "{result}");
    assert!(
        std::fs::read_to_string(log.join("run.log"))
            .unwrap()
            .contains("read back")
    );
    assert!(!paths.work.join("system.json").exists());
    assert!(!paths.work.join("luks-headers").exists());
    // Step 14 (BB11): nothing to forget, and no prune recorded yet, so
    // the first is due in keep.prune_days (forget_whole.rs runs them).
    let runlog = std::fs::read_to_string(log.join("run.log")).unwrap();
    assert!(runlog.contains("forget: nothing falls out"), "{runlog}");
    assert!(
        runlog.contains("no prune recorded for this repository"),
        "{runlog}"
    );
    assert!(paths.state.join("pruned").exists());
    // A host with no sticks to look for: none written, nothing said.
    assert!(rep.stick.is_none());
    // The capture table: ext4 / read live, the ESP listed and unchanged.
    assert_eq!(
        run::report::capture_line(&rep.capture),
        "0 of 2 file systems captured at one moment; /boot/efi was read live and did not change; / was read live (files read at different moments)"
    );
    assert!(result.contains("\"capture_line\""), "{result}");
    let sj = match r.dump(&s.id, "/.bko-holt/system.json", 1 << 20).unwrap() {
        bko_backup::rustic::Dumped::Bytes(b) => String::from_utf8(b).unwrap(),
        bko_backup::rustic::Dumped::NotInTree => panic!("no system.json"),
    };
    assert!(sj.contains("live-unchanged"), "{sj}");
    // The drive by its file system, the repository's path from its top:
    // nothing of where this run reached it (BB10's proof, finding 1).
    let doc = bko_holt::json::parse(&sj).unwrap();
    assert_eq!(
        doc.at(&["backup", "repository"]).unwrap().compact(),
        format!(
            r#"{{"kind":"local","url":null,"drive":{{"uuid":"{UUID}","label":"BKO BACKUP","serial":"WX12","fstype":"ext4","path":"backotter/machines/{ID_A}/repo"}}}}"#
        )
    );
    assert!(
        !sj.contains(&t.repo.display().to_string()) && !sj.contains(&t.drive.display().to_string()),
        "{sj}"
    );
    assert!(
        runlog.contains(&format!("system.json names the backup drive by its file system UUID {UUID} (label BKO BACKUP, ext4, on the disk with serial WX12)")),
        "{runlog}"
    );

    // Snapshots (Run steps 6 and 10).  The system busy right before them,
    // then right after: deferred, nothing saved.
    let n = r.snapshots().unwrap().len();
    for (at, when) in [(2, "right before"), (3, "right after")] {
        t.busy_at = Some(at);
        let (d, _) = run(&mut t, false);
        let e = d.unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "busy"), "{e:?}");
        assert!(e.text.contains(when), "{e:?}");
    }
    t.busy_at = None;
    // The layout changed between the dump and the snapshots (a partition
    // made, say): nothing saved.
    t.layout_again = Some(
        bko_holt::json::parse(&t.layout)
            .unwrap()
            .compact()
            .replacen(
                "bc000000-0000-4000-8000-000000000005",
                "bc000000-0000-4000-8000-0000000000ff",
                1,
            ),
    );
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "layout_changed"), "{e:?}");
    assert!(e.text.contains("partition vda3 changed"), "{e:?}");
    t.layout_again = None;
    assert_eq!(r.snapshots().unwrap().len(), n);
    // The ESP changed while it was read (a kernel update's hook): saved,
    // tagged inconsistent:boot, unchecked, exit 1.
    t.after_read = vec![(tree.join("boot/efi/EFI/BOOT/new.efi"), b"x".to_vec())];
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "inconsistent"), "{e:?}");
    assert!(
        e.text.contains("the boot file system /boot/efi changed"),
        "{e:?}"
    );
    let last = r.snapshots().unwrap().pop().unwrap();
    assert!(
        last.has_tag("inconsistent:boot") && last.has_tag("bko-unchecked"),
        "{:?}",
        last.tags
    );
    // The live root's package database moved during the read.
    t.after_read = vec![(
        tree.join("var/lib/dpkg/status"),
        b"Package: base-files\nVersion: 14\n".to_vec(),
    )];
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "inconsistent"), "{e:?}");
    assert!(e.text.contains("/var/lib/dpkg/status changed"), "{e:?}");
    let last = r.snapshots().unwrap().pop().unwrap();
    assert!(last.has_tag("inconsistent:packages"), "{:?}", last.tags);
    // Unchanged again: checked.
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    // The run's own second dump rewrites rpm's SQLite files (bko-holt reads
    // the packages through rpm): no package manager ran, checked.
    let shm = tree.join("usr/lib/sysimage/rpm/rpmdb.sqlite-shm");
    write(&tree.join("usr/lib/sysimage/rpm/rpmdb.sqlite"), b"db");
    write(&shm, b"0");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    t.dump_writes = vec![(shm.clone(), b"1".to_vec())];
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    t.dump_writes.clear();
    // Its database moved during the read, as an install moves it: failed.
    t.after_read = vec![(shm, b"22".to_vec())];
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "inconsistent"), "{e:?}");
    assert!(e.text.contains("rpmdb.sqlite-shm changed"), "{e:?}");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);

    // LVM (BB8): a thin pool reached the ceiling during the backup and
    // the watch stopped rustic-bko (F13): nothing saved, exit 1, the LV
    // held live in state's lvm-live until setup.
    let n = r.snapshots().unwrap().len();
    let ceiling = snap::lvm::Faults {
        ceiling: vec![snap::lvm::Ceiling {
            lv: "vg/srv".into(),
            path: "/srv".into(),
            pool: "vg/pool".into(),
            why: "its data is 90.40% full".into(),
        }],
        ..Default::default()
    };
    t.faults = Some(ceiling.clone());
    t.halt = true;
    let (d, rep) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "thin_ceiling"), "{e:?}");
    assert!(
        e.text
            .contains("the thin pool vg/pool of vg/srv (/srv: its data is 90.40% full)")
            && e.text.contains("nothing saved")
            && e.text.contains("until `bko-backup setup` is run again"),
        "{e:?}"
    );
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("reached the ceiling (90%)")),
        "{:?}",
        rep.said
    );
    assert_eq!(r.snapshots().unwrap().len(), n, "nothing saved");
    let held = bko_backup::state::load(&t.paths.state).unwrap().lvm_live;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(
        (held[0].lv.as_str(), held[0].pool.as_str()),
        ("vg/srv", "vg/pool")
    );
    assert!(bko_backup::store::is_log_name(&held[0].run), "{held:?}");
    // The next run, the pool's room no matter: still held, and passes.
    t.halt = false;
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    assert_eq!(
        bko_backup::state::load(&t.paths.state).unwrap().lvm_live,
        held
    );
    // The ceiling reached once rustic-bko was done: saved and checked,
    // the LV held all the same.
    t.faults = Some(ceiling);
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    bko_backup::state::write_lvm_live(&t.paths.state, &[]).unwrap();
    // A classic snapshot overflowed, the watch stopped rustic-bko (F6):
    // nothing saved, exit 1, named.
    let n = r.snapshots().unwrap().len();
    let overflow = snap::lvm::Faults {
        overflowed: vec!["LVM snapshot vg/bko-backup-20261221-101500.0 of vg/root (/)".into()],
        ..Default::default()
    };
    t.faults = Some(overflow.clone());
    t.halt = true;
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!(
        (e.exit, e.code),
        (Exit::Failed, "snapshot_overflow"),
        "{e:?}"
    );
    assert!(
        e.text
            .contains("vg/bko-backup-20261221-101500.0 of vg/root (/) overflowed")
            && e.text.contains("nothing saved"),
        "{e:?}"
    );
    assert_eq!(r.snapshots().unwrap().len(), n);
    t.halt = false;
    // Overflowed after the backup was saved (found before the removal):
    // tagged inconsistent:overflow, unchecked, exit 1.
    t.faults = Some(overflow);
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "inconsistent"), "{e:?}");
    assert!(e.text.contains("overflowed during the backup"), "{e:?}");
    let last = r.snapshots().unwrap().pop().unwrap();
    assert!(
        last.has_tag("inconsistent:overflow") && last.has_tag("bko-unchecked"),
        "{:?}",
        last.tags
    );
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);

    // Busy, and the drive away: deferred.
    t.busy = vec!["dpkg holds /var/lib/dpkg/lock".into()];
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Deferred);
    assert_eq!(d.unwrap_err().code, "busy");
    t.busy.clear();
    t.plugged = false;
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!(e.code, "target_absent");
    assert!(e.text.contains("or is locked"), "{e:?}");
    t.plugged = true;

    // A second run: new data, checked against the first.
    let seq = |p: &Path| -> u64 {
        std::fs::read_to_string(p.join("sequence"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    let before = seq(&paths.state);
    write(&tree.join("srv/data/b"), &noise(3, 200_000));
    // A rescue stick plugged in (BB10, Run step 16): written after the
    // pass with the snapshot's own system.json.
    t.stick = Some(stick_fixture());
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    assert_eq!(seq(&paths.state), before + 1);
    stick_written(&mut t, &r, &rep, before + 1);
    later_on_the_stick(&mut t, &r, before + 1);
    // The rescue image on another stick: with the newest backup's record.
    t.stick = Some(stick_fixture());
    image_written(&mut t);
    let files = t.stick.as_ref().unwrap().files("sdc");
    let record = &files[&format!("backotter/machines/{ID_A}/system.json")];
    let record = bko_holt::json::parse(std::str::from_utf8(record).unwrap()).unwrap();
    assert!(record.get_u64("sequence") > Some(before), "{before}");
    t.stick = None;

    // Partial: a file it can't read (not as root).
    if bko_holt::sys::euid() != 0 {
        let p = tree.join("srv/data/secret");
        write(&p, b"no one reads this\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (d, rep) = run(&mut t, false);
        assert_eq!(code(&d), Exit::Partial, "{d:?} {:?}", rep.said);
        assert_eq!(d.unwrap(), 1);
        let s = r.snapshots().unwrap().pop().unwrap();
        assert!(s.tags.iter().any(|t| t == "partial:1"), "{:?}", s.tags);
        assert!(!s.tags.iter().any(|t| t == "bko-unchecked"), "{:?}", s.tags);
        std::fs::remove_file(&p).unwrap();
    }

    // Damage: a pack broken, found by check --full.
    assert!(check(&mut t, false, false).is_ok());
    let pack = biggest(&repo.join("data"));
    damage(&pack);
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Damaged, "damaged"), "{e:?}");
    assert!(paths.state.join("damaged").exists());
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Damaged);
    // The way out.
    check(&mut t, false, true).unwrap();
    assert!(!paths.state.join("damaged").exists());
    assert!(!pack.exists());
    let pack_id = pack.file_name().unwrap().to_str().unwrap().to_string();
    assert!(m.path().join("damaged-packs").join(&pack_id).exists());
    let snaps = r.snapshots().unwrap();
    assert!(
        snaps
            .iter()
            .any(|s| s.tags.iter().any(|t| t == "bko-damaged")),
        "{:?}",
        snaps.iter().map(|s| &s.tags).collect::<Vec<_>>()
    );
    // The next run uploads the lost blobs again: checked, not partial.
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    // rustic-bko warned of the parent's blobs missing from the index (its
    // strict exit 3): read again whole, so not partial.
    assert!(
        rep.said.iter().any(|l| l.contains("read again whole")),
        "{:?}",
        rep.said
    );
    check(&mut t, false, false).unwrap();

    // A pack lost from the drive (deleted, not damaged): check --repair
    // finds it by the index, which only drops it.  The pack is one a run
    // wrote; a later run writes the newest snapshot's own pack.
    let before = r.list_packs().unwrap();
    write(&tree.join("srv/data/c"), &noise(4, 400_000));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let lost = biggest_of(&repo, &added(&before, &r.list_packs().unwrap()));
    write(&tree.join("etc/hostname"), b"debian13b\n");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    std::fs::remove_file(&lost).unwrap();
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Damaged, "damaged"), "{e:?}");
    let lost_id = lost.file_name().unwrap().to_str().unwrap().to_string();
    assert!(
        std::fs::read_to_string(paths.state.join("damaged"))
            .unwrap()
            .contains(&lost_id),
        "the mark names the lost pack by its whole ID"
    );
    check(&mut t, false, true).unwrap();
    assert!(!paths.state.join("damaged").exists());
    assert!(!m.path().join("damaged-packs").join(&lost_id).exists());
    assert!(!r.list_index_packs().unwrap().contains(&lost_id));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    check(&mut t, false, false).unwrap();

    // A repair stopped between the take-out and `repair index` (killed):
    // read-all written, C tagged bko-read-owed, the pack moved out.  The
    // next check --repair finishes it.
    let before = r.list_packs().unwrap();
    // Not noise(5): seed 5 is seed 4 (`seed | 1`), c's content, already
    // in the repository; d's own blob must be new, in the pack damaged
    // below, and the newest snapshot (the one after it) must use it, run
    // d's own snapshot being forgotten by then (BB11: one checked a day).
    write(&tree.join("srv/data/d"), &noise(8, 400_000));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let broken = biggest_of(&repo, &added(&before, &r.list_packs().unwrap()));
    write(&tree.join("etc/hostname"), b"debian13c\n");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    damage(&broken);
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Damaged, "damaged"), "{e:?}");
    let broken_id = broken.file_name().unwrap().to_str().unwrap().to_string();
    bko_backup::state::write_file(&paths.state, bko_backup::state::READ_ALL, b"").unwrap();
    let c = r
        .snapshots()
        .unwrap()
        .into_iter()
        .rev()
        .find(|s| !s.has_tag("bko-unchecked"))
        .unwrap();
    r.tag(&c.id, &TagChange::Add(vec!["bko-read-owed".into()]))
        .unwrap();
    assert!(matches!(
        m.take_out_pack(&broken_id).unwrap(),
        bko_backup::store::TakenOut::Moved(_)
    ));
    check(&mut t, false, true).unwrap();
    assert!(!paths.state.join("damaged").exists());
    assert!(!paths.state.join(bko_backup::state::READ_ALL).exists());
    assert!(
        !r.snapshots()
            .unwrap()
            .iter()
            .any(|s| s.has_tag("bko-read-owed"))
    );
    assert!(m.path().join("damaged-packs").join(&broken_id).exists());
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    check(&mut t, false, false).unwrap();

    // A tree pack damaged: the newest snapshot's root tree with it.  Its
    // check after the take-out says the tree isn't in the index (no blob
    // line): tagged bko-damaged all the same, and the next run passes.
    let trees_before = tree_packs(&t);
    write(&tree.join("srv/data/e"), b"a small new file\n");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let new_trees: Vec<String> = tree_packs(&t)
        .into_iter()
        .filter(|p| !trees_before.contains(p))
        .collect();
    assert!(!new_trees.is_empty());
    for id in &new_trees {
        damage(&repo.join("data").join(&id[..2]).join(id));
    }
    let newest = r.snapshots().unwrap().pop().unwrap();
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Damaged, "damaged"), "{e:?}");
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Damaged);
    check(&mut t, false, true).unwrap();
    assert!(!paths.state.join("damaged").exists());
    let now = r
        .snapshots()
        .unwrap()
        .into_iter()
        .find(|s| s.first_id() == newest.first_id())
        .unwrap();
    assert!(
        now.has_tag("bko-damaged") && now.has_tag("bko-unchecked"),
        "{:?}",
        now.tags
    );
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    check(&mut t, false, false).unwrap();

    // The same, the repair stopped after its `repair index` (before any
    // tag): the next whole read stops at the lost root tree, so the
    // snapshot is tagged first and the repository read again.
    let trees_before = tree_packs(&t);
    write(&tree.join("srv/data/f"), b"another small file\n");
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let newest = r.snapshots().unwrap().pop().unwrap();
    let new_trees: Vec<String> = tree_packs(&t)
        .into_iter()
        .filter(|p| !trees_before.contains(p))
        .collect();
    for id in &new_trees {
        damage(&repo.join("data").join(&id[..2]).join(id));
    }
    let e = check(&mut t, true, false).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Damaged, "damaged"), "{e:?}");
    for id in &new_trees {
        m.take_out_pack(id).unwrap();
    }
    r.repair_index().unwrap();
    check(&mut t, false, true).unwrap();
    assert!(!paths.state.join("damaged").exists());
    let now = r
        .snapshots()
        .unwrap()
        .into_iter()
        .find(|s| s.first_id() == newest.first_id())
        .unwrap();
    assert!(now.has_tag("bko-damaged"), "{:?}", now.tags);
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    check(&mut t, false, false).unwrap();

    // An unchecked snapshot whose system.json doesn't parse (F3: the copy
    // saved isn't the one built, and the read-back failed on it): the
    // install-ID check passes over it to an older one, said, and the run
    // goes on; checked, the same snapshot would refuse.
    let half = tp.join("half-system.json");
    write(&half, br#"{"format": "bko-holt-system", "machine": {"#);
    r.backup(&Backup {
        tree: t.tree.clone(),
        host: "host-1".into(),
        tags: Vec::new(),
        globs: Vec::new(),
        add_files: vec![AddFile {
            at: "/.bko-holt/system.json".into(),
            file: half.clone(),
        }],
    })
    .unwrap();
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let saved = r
        .backup(&Backup {
            tree: t.tree.clone(),
            host: "host-1".into(),
            tags: Vec::new(),
            globs: Vec::new(),
            add_files: vec![AddFile {
                at: "/.bko-holt/system.json".into(),
                file: half,
            }],
        })
        .unwrap();
    let marked = r
        .tag(
            &saved.snapshot.id,
            &TagChange::Remove(vec!["bko-unchecked".into()]),
        )
        .unwrap();
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!(
        (e.exit, e.code),
        (Exit::Refused, "another_machine"),
        "{e:?}"
    );
    assert!(e.text.contains("can't be read"), "{e:?}");
    r.forget(&[marked.id]).unwrap();

    // A header swapped in D between the dump and the backup: the snapshot
    // holds the swapped file, which the read-back compares with the copy
    // read right after the dump (and its sum checked), never with the
    // file read again.  Fails, unchecked.
    let mut other = t.header.clone();
    let n = other.len();
    other[n - 1] ^= 0xff;
    t.swap_header = Some(other);
    let before = r.snapshots().unwrap().len();
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "header_mismatch"), "{e:?}");
    assert!(e.text.contains("stays bko-unchecked"), "{e:?}");
    let snaps = r.snapshots().unwrap();
    assert_eq!(snaps.len(), before + 1);
    assert!(
        snaps
            .last()
            .unwrap()
            .tags
            .iter()
            .any(|t| t == "bko-unchecked")
    );
    t.swap_header = None;
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");

    // An LVM group setup left out, which the system has active all the
    // same, a LUKS2 volume in it: the layout saved hasn't the volume, so the
    // snapshot hasn't its header, and is read back without it.
    let plain = t.layout.clone();
    t.layout = with_a_group(&plain);
    t.headers.push(("dm-13", "luks-dm-13.img"));
    let conf = |extra: &str| {
        let c = config(&cfg.id, extra);
        private(&paths.state.join("config.json"), c.as_bytes());
    };
    conf(r#", "left_out": [{"uuid": "data-pv"}]"#);
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let refused = |l: &String| l.contains("a restore would be refused");
    assert!(!rep.said.iter().any(refused), "{:?}", rep.said);
    let id = rep.id.unwrap();
    for (_, file) in &t.headers {
        let at = format!("{}/{file}", run::HEADERS_AT);
        match r.dump(&id, &at, 1 << 20).unwrap() {
            bko_backup::rustic::Dumped::Bytes(b) => {
                assert_eq!((b, *file), (t.header.clone(), "luks-vdb1.img"));
            }
            bko_backup::rustic::Dumped::NotInTree => assert_eq!(*file, "luks-dm-13.img"),
        }
    }
    t.headers.pop();
    t.layout = plain;
    conf("");

    // Another machine's repository: refused.
    private(
        &paths.state.join("install-id"),
        format!("{ID_B}\n").as_bytes(),
    );
    let mb = store.machine(&InstallId::parse(ID_B).unwrap()).unwrap();
    private_dir(&mb.path().join("repo"));
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!(
        (e.exit, e.code),
        (Exit::Refused, "another_machine"),
        "{e:?}"
    );
    private(
        &paths.state.join("install-id"),
        format!("{ID_A}\n").as_bytes(),
    );
}
