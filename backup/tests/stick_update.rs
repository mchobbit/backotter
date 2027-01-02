//! `bko-backup stick update` whole and without root (src/stick/renew.rs): a
//! stick that is a file with real tables, a real partition 3 and the start of a
//! btrfs; a folder for what is on that btrfs; and a shell script for
//! rustic-bko.  The writes alone, cut off at each: src/stick/carry.rs.  With
//! real devices and mounts: `tests/stick_update_root.rs`.

#[allow(dead_code, reason = "its `write_file` is for stick write's tests")]
#[path = "data/release/offer.rs"]
mod offer;
#[macro_use]
#[path = "data/update.rs"]
mod update;

use bko_backup::exit::{Exit, Stop};
use bko_backup::run::bundle::Programs;
use bko_backup::run::report::Report;
use bko_backup::run::{Host, Paths, Start};
use bko_backup::stick::Media;
use bko_backup::stick::fixture::{
    AtCall, Cut, Fixture, Left, NEW_ID, STICK_B, StickKind, small_fat,
};
use bko_backup::stick::gpt::sample::{part, put, table};
use bko_backup::stick::gpt::{self, BACKUPS_NAME, Entry, Table};
use bko_backup::stick::renew::{Ask, renew};
use bko_holt::bytes::{ByteSource as _, MemSource, sha256_hex};
use bko_holt::fatfs::Volume;
use bko_holt::fatfs::testimg::{dir, file};
use bko_holt::json::parse;
use bko_holt::testutil::TempDir;
use offer::{Offer, arch};
use std::collections::BTreeMap;
use std::os::unix::fs::{FileExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use update::{
    ADA, NEW, PASSWORD, RUSTIC, at, computer, config, image_for, lay, noise, old_config, system,
    whose_backups,
};

const SDB: &str = "/dev/sdb (Cruzer Blade, 0.0 GB, serial AA0001)";
const STICK_JSON: &str = "backotter/stick.json";
const SECTORS: u64 = 12288;
/// Partition 4, up to the last table.
const P4: (u64, u64) = (8192, SECTORS - 64);
const NEXT: &str = "backotter/machines/bbbb";

type Files = BTreeMap<String, Vec<u8>>;

fn image() -> Vec<u8> {
    image_for("2027-01-02", "linux", arch())
}

/// What is kept of the stick's settings.
fn own_files() -> Files {
    [
        ("backotter/settings.json", "{\"name\": \"drawer\"}"),
        ("backotter/ssh_host_ed25519_key", "a key"),
        ("backotter/empty", ""),
        ("backotter/reports/2027/Long name (1).txt", "r"),
        (
            "backotter/machines/0b54c3de-1111-4222-8333-444455556666/system.json",
            "{}",
        ),
    ]
    .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
    .into()
}

fn old_table() -> Table {
    table(
        0x55,
        SECTORS,
        &[
            part(1, "old", 64, 1499),
            part(2, "old", 1500, 1999),
            part(3, "old", 2000, 2499),
            part(4, BACKUPS_NAME, P4.0, P4.1),
        ],
    )
}

/// The first superblock of a btrfs labelled LABEL, put at SECTOR.
fn btrfs(disk: &mut [u8], sector: u64, label: &str) {
    let mut b = vec![0; 4096];
    b[0x20..0x30].copy_from_slice(&[0xb0; 16]);
    b[0x30..0x38].copy_from_slice(&65536u64.to_le_bytes());
    b[0x40..0x48].copy_from_slice(b"_BHRfS_M");
    b[0x90..0x94].copy_from_slice(&4096u32.to_le_bytes());
    b[0x94..0x98].copy_from_slice(&16384u32.to_le_bytes());
    b[0x12b..0x12b + label.len()].copy_from_slice(label.as_bytes());
    lay(disk, sector + 128, &b);
}

/// The old stick, whole.
fn stick() -> Vec<u8> {
    let mut b = noise(1, SECTORS);
    lay(&mut b, 64, &system("2026-12-17", "linux", arch(), 500));
    lay(&mut b, 2000, &old_config(Some(STICK_B)));
    btrfs(&mut b, P4.0, BACKUPS_NAME);
    put(&mut b, &old_table());
    b
}

/// A computer, a stick and an image.
struct Pc {
    dir: TempDir,
    /// The stick's, or its reader's.
    serial: &'static str,
    paths: Paths,
    fx: Fixture,
    image: PathBuf,
    offer: Option<Offer>,
    stop: Option<&'static AtomicBool>,
    /// How many writes there were when sleep was held off, each time.
    held: Vec<usize>,
}

/// How a command ended: its exit, a stop's code, and all it said.
#[derive(Debug)]
struct End(i32, &'static str, Vec<String>);

impl End {
    fn all(&self) -> String {
        self.2.join("\n")
    }
}

impl Pc {
    fn new(disk: &[u8]) -> Self {
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        fx.set_removable("sdb", true);
        fx.drop_partitions("sdb");
        fx.yes = true;
        fx.keeps_partitions = true;
        fx.passwords = [PASSWORD.to_string()].into();
        let dir = TempDir::new("bko-backup-stick-update");
        let at = |name: &str| dir.path().join(name);
        let paths = Paths {
            state: at("state"),
            logs: at("logs"),
            bundle: at("bundle"),
            cache: at("cache"),
            work: at("work"),
            pin: at("pin"),
            hooks_pending: at("hooks-pending"),
        };
        std::fs::create_dir(&paths.work).unwrap();
        std::fs::set_permissions(&paths.work, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(at("rustic-bko"), RUSTIC).unwrap();
        std::fs::set_permissions(at("rustic-bko"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let image_at = at("new.img");
        std::fs::write(&image_at, image()).unwrap();
        fx.backups = Some(at("p4"));
        let mut pc = Pc {
            dir,
            serial: "AA0001",
            paths,
            fx,
            image: image_at,
            offer: None,
            stop: None,
            held: Vec::new(),
        };
        pc.set_disk(disk);
        pc.on_p4("backotter-backup.json", &whose_backups());
        pc.computer(ADA, "ada", PASSWORD, 2);
        pc
    }

    /// Its stick is DISK.
    fn set_disk(&mut self, disk: &[u8]) {
        let tree = &self.fx.tree;
        tree.file("/sys/block/sdb/size", format!("{}\n", disk.len() / 512));
        std::fs::write(tree.p("/dev/sdb"), disk).unwrap();
        self.fx.set_partition("sdb", 4, b"");
    }

    fn disk(&self) -> Vec<u8> {
        std::fs::read(self.fx.tree.p("/dev/sdb")).unwrap()
    }

    fn on_p4(&self, path: &str, text: &str) {
        let p = self.dir.path().join("p4").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// A computer NAME in the folder AT of the backups, with so many BACKUPS.
    fn computer(&self, at: &str, name: &str, password: &str, backups: usize) {
        for (file, text) in computer(name, password, backups) {
            self.on_p4(&format!("{at}/{file}"), &text);
        }
    }

    fn ask(&self) -> Ask {
        let image = std::fs::read(&self.image).unwrap_or_default();
        Ask {
            serial: Some(self.serial.into()),
            image: Some(self.image.clone()),
            manifest: None,
            sha256: Some(sha256_hex(&image)),
        }
    }

    fn update(&mut self) -> End {
        self.update_as(&self.ask())
    }

    fn update_as(&mut self, ask: &Ask) -> End {
        let log = self.dir.path().join("run.log");
        let mut rep = Report::default();
        rep.log_to(std::fs::File::create(&log).unwrap(), PathBuf::new());
        let offer = self.offer.take();
        let here = || Ok(offer.as_ref().expect("no release was offered").here());
        let done = renew(self, &here, ask, &mut rep);
        let said = std::fs::read_to_string(log).unwrap();
        let said = said.lines().map(|l| match l.split_once(' ') {
            Some((_, text)) => text.to_string(),
            None => l.to_string(),
        });
        let mut said: Vec<String> = said.collect();
        // The password is nowhere: not said, on no command line, in no file.
        assert!(!said.iter().any(|l| l.contains(PASSWORD)), "{said:?}");
        let calls = std::fs::read_to_string(self.dir.path().join("rustic.log"));
        assert!(!calls.unwrap_or_default().contains(PASSWORD));
        assert!(!self.paths.work.join("update-password").exists());
        match done {
            Ok(exit) => End(exit as i32, "", said),
            Err(e) => {
                said.push(e.text);
                End(e.exit as i32, e.code, said)
            }
        }
    }

    /// `update`, which is refused with CODE and WHY, and wrote nothing.
    fn refused(&mut self, code: &str, why: &str) {
        let ask = self.ask();
        self.refused_as(&ask, code, why);
    }

    fn refused_as(&mut self, ask: &Ask, code: &str, why: &str) {
        let before = self.disk();
        let end = self.update_as(ask);
        let text = end.2.last().unwrap();
        assert_eq!((end.0, end.1), (Exit::Refused as i32, code), "{text}");
        assert!(text.contains(why), "{text}");
        assert!(text.contains("Nothing was written"), "{text}");
        self.untouched(&before);
    }

    fn untouched(&self, before: &[u8]) {
        assert!(self.disk() == before, "the stick was written");
        assert_eq!(self.fx.calls.get(), 0);
    }

    fn question(&self) -> &str {
        self.fx.asked.last().unwrap()
    }

    /// The saved copies, and those set aside.
    fn copies(&self) -> Vec<PathBuf> {
        let all = std::fs::read_dir(self.paths.state.join("stick-update"));
        let mut all: Vec<_> = all
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().path())
            .collect();
        all.sort();
        all
    }

    /// The folder of the saved copy of its stick, there or not.
    fn pending(&self) -> PathBuf {
        let bytes = std::fs::metadata(self.fx.tree.p("/dev/sdb")).unwrap().len();
        let key = sha256_hex(format!("{bytes}\n{}", self.serial).as_bytes());
        let name = format!("{STICK_B}-{}", &key[..8]);
        self.paths.state.join("stick-update").join(name)
    }

    /// Another stick, or another card reader.
    fn reader(&mut self, serial: &'static str) {
        self.fx.set_serial("sdb", serial);
        self.serial = serial;
    }

    /// `update` once more, with the password.
    fn again(&mut self) -> End {
        self.fx.passwords = [PASSWORD.to_string()].into();
        self.update()
    }

    /// `update`, cut off at its write or sync number AT.
    fn cut(&mut self, at: usize) {
        self.fx.calls.set(0);
        self.fx.cut = Some(Cut {
            at,
            left: Left::All,
        });
        let end = self.again();
        assert_eq!((end.0, end.1), (1, "write_failed"), "{}", end.all());
        self.fx.cut = None;
        self.fx.calls.set(0);
    }

    /// The stick, which was OLD, is updated with IMAGE, and has the files OWN.
    fn is_updated(&self, old: &[u8], image: &[u8], own: &Files, what: &str) {
        let now = self.disk();
        // All but what the rescue system and the tables take is as it was.
        assert!(now[at(NEW[2].1 + 1)..at(P4.1 + 1)] == old[at(NEW[2].1 + 1)..at(P4.1 + 1)]);
        assert!(now[..512] == image[..512], "{what}: the boot sector");
        assert!(
            now[at(64)..at(NEW[2].0)] == image[at(64)..at(NEW[2].0)],
            "{what}"
        );

        let both = gpt::both(&MemSource(now.clone()));
        let (start, end) = (both.start.unwrap(), both.end.unwrap());
        assert!(start == end, "{what}");
        let (before, its) = (
            old_table(),
            gpt::of_image(&MemSource(image.to_vec())).unwrap(),
        );
        assert_eq!(start.guid, before.guid);
        assert_eq!(start.part(4), before.part(4), "{what}");
        for n in 1..=3 {
            let want = its.part(n).with_guid(before.part(n).guid());
            assert_eq!(start.part(n), want, "{what}: {n}");
        }

        let (files, id) = settings(&now);
        assert_eq!(id.as_deref(), Some(STICK_B), "{what}");
        assert_eq!(&files, own, "{what}");
        assert!(!self.pending().exists(), "{what}");
    }
}

/// The files of partition 3 of the updated stick DISK, but for the image's own,
/// and its `stick_id`.
fn settings(disk: &[u8]) -> (Files, Option<String>) {
    let p3 = MemSource(disk[at(NEW[2].0)..at(NEW[2].1 + 1)].to_vec());
    let vol = Volume::open(&p3).unwrap();
    let mut files = Files::new();
    let mut folders = vec![(String::new(), None)];
    while let Some((path, folder)) = folders.pop() {
        for e in vol.read_dir(folder.as_ref()).unwrap() {
            let at = format!("{path}{}", e.name);
            if e.dir {
                folders.push((at + "/", Some(e)));
            } else {
                files.insert(at, vol.read_file(&e, u64::MAX).unwrap());
            }
        }
    }
    assert_eq!(files.remove("README.txt").unwrap(), b"new");
    assert_eq!(files.remove("backotter/bin/bko-holt").unwrap(), b"new holt");
    let doc = files.remove(STICK_JSON).unwrap();
    let doc = parse(std::str::from_utf8(&doc).unwrap()).unwrap();
    (files, doc.get_str("stick_id").map(Into::into))
}

impl Host for Pc {
    fn paths(&self) -> &Paths {
        &self.paths
    }
    fn start(&mut self, how: Start, _: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        assert!(matches!(how, Start::Check));
        Ok(())
    }
    fn open_bundle(&mut self, _: &mut dyn FnMut(&str)) -> Result<Programs, Stop> {
        let exe = self.dir.path().join("rustic-bko");
        Ok(Programs {
            holt: exe.as_path().into(),
            rustic: exe.as_path().into(),
            backup: None,
            dir: self.dir.path().into(),
        })
    }
    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        self.stop
    }
    fn now(&self) -> i64 {
        1_800_000_000
    }
    fn stick_media(&mut self) -> Option<&mut dyn Media> {
        Some(&mut self.fx)
    }
    fn hold_awake(&mut self, _: &mut dyn FnMut(&str)) {
        assert_eq!(self.fx.word, "UPDATE");
        self.held.push(self.fx.calls.get());
    }
    not_asked!();
}

#[test]
fn updated_and_proven() {
    let old = stick();
    let mut pc = Pc::new(&old);
    // A copy of `stick write`'s, of another stick: not looked at, and kept.
    let other = pc.paths.state.join("stick-saved");
    std::fs::create_dir_all(&other).unwrap();
    let private = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&pc.paths.state, private).unwrap();
    std::fs::write(other.join("note.json"), "{").unwrap();
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    pc.is_updated(&old, &image(), &own_files(), "updated");
    assert_eq!(std::fs::read(other.join("note.json")).unwrap(), b"{");

    assert_eq!(
        pc.question().lines().collect::<Vec<_>>(),
        [
            &format!("This stick's rescue system will be replaced: {SDB}"),
            "Its backups are kept, and not written to:",
            "  ada: newest backup 2027-01-02 10:00, checked; opened with the password",
            "The rescue system on it now: built 2026-12-17",
            "The new one: new.img, built 2027-01-02, NOT signed",
            "Kept from its settings partition: the folder backotter, with the settings, the keys and the records of 1 computer.",
            "LOST from its settings partition: photo.jpg, backotter/stick-backup",
            "Until this is finished, the stick may not start a computer. If it is stopped, run the same command again.",
            "Type UPDATE to go on. Anything else stops: ",
        ]
    );
    assert_eq!((pc.fx.word.as_str(), pc.fx.asked.len()), ("UPDATE", 1));
    // Sleep was held off before the first write.
    assert_eq!(pc.held, [0]);
    // And no write went through the cache, which has whole pages.
    assert_eq!(*pc.fx.past_cache.borrow(), [true]);
    assert_eq!(
        pc.fx.password_prompts,
        ["Backup password of ada (Enter: don't prove its backups): "]
    );
    let said = end.all();
    for want in [
        "This image isn't signed. Only its SHA-256 sum was checked",
        "writing: 100%",
        "comparing: 100%",
        &format!("The stick is updated: {SDB}"),
        "  ada: proven. Its 2 backups opened with the password.",
        "The backups' entry in the table, and their first and last MiB, are as before.",
        "Its settings and its ID are on it, as before.",
    ] {
        assert!(said.contains(want), "{want}\n{said}");
    }
    // Both looks at the backups were at partition 4's own bytes, and nothing of
    // the stick was mounted to be written.
    let p4 = (P4.0 * 512, (P4.1 + 1 - P4.0) * 512);
    assert_eq!(pc.fx.backup_mounts, [p4, p4]);
    assert!(pc.fx.mounts().is_empty());
    let calls = std::fs::read_to_string(pc.dir.path().join("rustic.log")).unwrap();
    assert_eq!(calls.lines().count(), 4);
    assert!(calls.lines().all(|l| l.contains("--no-cache")), "{calls}");

    // Once more, over itself.
    pc.fx.passwords = [PASSWORD.to_string()].into();
    assert_eq!(pc.update().0, 0);
    pc.is_updated(&old, &image(), &own_files(), "again");
}

#[test]
fn cut_at_every_write_and_run_again() {
    let old = stick();
    let mut pc = Pc::new(&old);
    assert_eq!(pc.update().0, 0);
    let calls = pc.fx.calls.get();
    assert!(calls >= 16, "{calls}");
    std::thread::scope(|threads| {
        for left in [Left::All, Left::Nothing, Left::Half, Left::Odd] {
            let old = &old;
            threads.spawn(move || (1..=calls).for_each(|cut| cut_and_run_again(old, cut, left)));
        }
    });
}

fn cut_and_run_again(old: &[u8], cut: usize, left: Left) {
    let what = format!("cut at {cut}, {left:?}");
    let mut pc = Pc::new(old);
    pc.fx.cut = Some(Cut { at: cut, left });
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "write_failed"), "{what}: {}", end.all());
    let text = end.2.last().unwrap();
    assert!(text.contains("Run the same command again"), "{text}");
    let key = "files/backotter/ssh_host_ed25519_key";
    assert!(pc.pending().join(key).exists());

    let now = pc.disk();
    let tables = gpt::both(&MemSource(now.clone()));
    assert_eq!(tables.table().expect(&what).part(4), old_table().part(4));
    assert!(
        now[at(P4.0)..at(P4.1 + 1)] == old[at(P4.0)..at(P4.1 + 1)],
        "{what}"
    );

    pc.fx.cut = None;
    pc.fx.passwords = [PASSWORD.to_string()].into();
    let end = pc.update();
    assert_eq!(end.0, 0, "{what}: {}", end.all());
    pc.is_updated(old, &image(), &own_files(), &what);
}

/// Stopped when the rescue system was complete: what is left is the proof.
#[test]
fn only_the_proof_is_missing() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.fx.reread_fails = Some("its new partitions didn't show".into());
    let end = pc.update();
    assert_eq!(end.0, Exit::Partial as i32, "{}", end.all());
    assert!(end.all().contains("run the same command"), "{}", end.all());
    assert!(pc.pending().join("whole").exists());

    pc.fx.reread_fails = None;
    pc.fx.passwords = [PASSWORD.to_string()].into();
    let (asked, calls) = (pc.fx.asked.len(), pc.fx.calls.get());
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(end.all().contains("complete already"), "{}", end.all());
    assert!(end.all().contains("ada: proven"), "{}", end.all());
    // No question, and no write.
    assert_eq!((pc.fx.asked.len(), pc.fx.calls.get()), (asked, calls));
    pc.is_updated(&old, &image(), &own_files(), "proven");

    // With another image it is an update like any other.
    let mut pc = Pc::new(&old);
    pc.fx.reread_fails = Some("no".into());
    assert_eq!(pc.update().0, 5);
    pc.fx.reread_fails = None;
    pc.fx.passwords = [PASSWORD.to_string()].into();
    let newer = image_for("2027-01-03", "linux", arch());
    std::fs::write(&pc.image, &newer).unwrap();
    assert_eq!(pc.update().0, 0);
    assert!(pc.question().contains("built 2027-01-03"));
    pc.is_updated(&old, &newer, &own_files(), "another image");
}

/// On another computer, or with the saved copy gone.
#[test]
fn a_stopped_stick_without_its_saved_copy() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.fx.cut = Some(Cut {
        at: 9,
        left: Left::All,
    });
    assert_eq!(pc.update().0, 1);
    let stopped = pc.disk();
    assert!(
        !gpt::both(&MemSource(stopped.clone()))
            .table()
            .unwrap()
            .part(3)
            .is_used()
    );

    // The question of its own, answered with no.
    let mut other = Pc::new(&stopped);
    other.fx.yes = false;
    other.refused("not_confirmed", "NOSETTINGS wasn't typed");
    assert_eq!(
        (other.fx.asked.len(), other.fx.word.as_str()),
        (1, "NOSETTINGS")
    );
    let asked = other.question();
    assert!(
        asked.contains("finish it there: that one has them"),
        "{asked}"
    );

    let mut other = Pc::new(&stopped);
    let end = other.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert_eq!(
        (other.fx.asked.len(), other.fx.word.as_str()),
        (2, "UPDATE")
    );
    assert!(other.question().contains("Its settings are LOST"));
    assert!(
        end.all().contains("Its settings were lost"),
        "{}",
        end.all()
    );
    let now = other.disk();
    let (files, id) = settings(&now);
    // The ID is the one that the backups name.
    assert_eq!(id.as_deref(), Some(STICK_B));
    assert_eq!(
        files,
        Files::from([("backotter/settings.json".into(), b"{}".to_vec())])
    );
    let t = gpt::both(&MemSource(now)).start.unwrap();
    assert_eq!(t.part(4), old_table().part(4));
    for n in 1..=3 {
        assert_eq!(Some(t.part(n).guid()), gpt::guid_of(NEW_ID));
    }

    // The first computer doesn't put its older copy over what is there now: it
    // moves it aside, and says so.
    other.fx.passwords = [PASSWORD.to_string()].into();
    std::fs::create_dir_all(other.pending().parent().unwrap()).unwrap();
    std::fs::rename(pc.pending(), other.pending()).unwrap();
    let end = other.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(
        end.all().contains("aren't those on the stick now"),
        "{}",
        end.all()
    );
    let [aside] = &other.copies()[..] else {
        panic!("{:?}", other.copies());
    };
    assert!(aside.to_string_lossy().ends_with(".old-1"));
    assert!(aside.join("files/backotter/ssh_host_ed25519_key").exists());
}

#[test]
fn a_damaged_table_or_settings_partition() {
    // Each copy of the table alone; then a partition 3 that can't be read.
    for bad in [600, at(SECTORS - 1)] {
        let mut disk = stick();
        disk[bad] ^= 1;
        let mut pc = Pc::new(&disk);
        let end = pc.update();
        assert_eq!(end.0, 0, "{}", end.all());
        pc.is_updated(&stick(), &image(), &own_files(), "mended");
    }
    let mut disk = stick();
    disk[at(2000)..at(2004)].fill(0);
    let mut pc = Pc::new(&disk);
    pc.fx.yes = false;
    pc.refused("not_confirmed", "NOSETTINGS");
    assert!(pc.question().contains("can't be read"));

    let mut disk = stick();
    disk[600] ^= 1;
    disk[at(SECTORS - 1)] ^= 1;
    Pc::new(&disk).refused("hidden_backups", "doesn't list");
    btrfs(&mut disk, P4.0, "other");
    Pc::new(&disk).refused("no_table", "no partition table");
}

#[test]
fn sticks_that_are_refused() {
    let with = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut disk = stick();
        change(&mut disk);
        Pc::new(&disk)
    };
    let parts = |parts: Vec<Entry>| move |disk: &mut Vec<u8>| put(disk, &old_table().with(&parts));
    let t = old_table();
    let [p1, p2, p3, p4] = [1, 2, 3, 4].map(|n| t.part(n));

    // No partition 4; and one that the table no longer has.
    let gone = |disk: &mut Vec<u8>| {
        parts(vec![p1, p2, p3])(disk);
        btrfs(disk, P4.0, "other");
    };
    with(&gone).refused("no_backups", "stick write");
    with(&parts(vec![p1, p2, p3])).refused("hidden_backups", "doesn't list");
    // An image put over it: a table of its own at the start, the old one at the end.
    let over = |disk: &mut Vec<u8>| lay(disk, 0, &image());
    with(&over).refused("hidden_backups", "doesn't list");
    // Older backups below partition 4.
    with(&|disk| btrfs(disk, 6144, BACKUPS_NAME)).refused("hidden_backups", "doesn't list");

    with(&parts(vec![p1, p2, p3, part(4, "data", P4.0, P4.1)]))
        .refused("not_our_backups", "wasn't made by bko-stick-backup");
    with(&|disk| btrfs(disk, P4.0, "mine")).refused("not_our_backups", "bko-stick-backup");
    with(&parts(vec![p1, p2, p3, p4, part(5, "x", 4000, 4001)]))
        .refused("other_partitions", "after number 4");
    // Two good tables that are another in a way that no update leaves.
    let less = |disk: &mut Vec<u8>| {
        let (sector, b) = t.with(&[p1, p2, Entry::NONE, p4]).at_end(SECTORS);
        lay(disk, sector / 512, &b);
    };
    with(&less).refused("tables_differ", "no stopped update leaves");
    // Copied to a stick of another size, which has nothing at its end, or its
    // own old table.
    let bigger = |disk: &mut Vec<u8>| disk.resize(disk.len() + (1 << 20), 0);
    with(&bigger).refused("copied_stick", "copied from a stick of another size");
    let over_another = |disk: &mut Vec<u8>| {
        let (_, b) = t.at_start(SECTORS - 100);
        lay(disk, 1, &b);
        let other = part(0x44, BACKUPS_NAME, P4.0, P4.1);
        let (sector, b) = t.with(&[p1, p2, p3, other]).at_end(SECTORS);
        lay(disk, sector / 512, &b);
    };
    with(&over_another).refused("copied_stick", "copied from a stick of another size");
    let odds = |disk: &mut Vec<u8>| {
        let (sector, b) = t
            .with(&[p1, p2, p3, part(4, BACKUPS_NAME, 8200, P4.1)])
            .at_end(SECTORS);
        lay(disk, sector / 512, &b);
    };
    with(&odds).refused("tables_differ", "name different backups");
    with(&|disk| lay(disk, 64, &system("2026-12-17", "freebsd", arch(), 500)))
        .refused("other_platform", "another system than Linux");

    // Settings and backups that don't belong together.
    let other = "9d8c7b6a-0000-4000-8000-000000000003";
    with(&|disk| lay(disk, 2000, &old_config(Some(other)))).refused("other_stick_id", other);
    let mut pc = Pc::new(&stick());
    std::fs::remove_file(pc.dir.path().join("p4/backotter-backup.json")).unwrap();
    pc.refused("not_our_backups", "backotter-backup.json");
}

/// Settings that can be read, but for one thing: nothing is lost for that.
#[test]
fn a_name_that_cant_be_kept() {
    for (name, why) in [
        (
            "note: a.txt",
            "the name \"note: a.txt\" in backotter can't be kept",
        ),
        (
            "Schl\u{fc}ssel.txt",
            "the name \"Schl\u{fc}ssel.txt\" in backotter",
        ),
        ("bin", "backotter/bin is a file for a folder"),
    ] {
        let mut disk = stick();
        let own = vec![file("ssh_host_ed25519_key", "a key"), file(name, "x")];
        lay(&mut disk, 2000, &config(500, own, vec![], Some(STICK_B)));
        let mut pc = Pc::new(&disk);
        pc.refused("not_kept", why);
        pc.refused("not_kept", "Rename it, or move it off the stick");
        pc.refused("not_kept", "You can first try bko-backup stick repair");
        // Not even the question whether to lose them all.
        assert!(pc.fx.asked.is_empty());
    }
}

/// Settings that can't be read on a stick that isn't a stopped one: an older
/// copy here isn't put over them.
#[test]
fn unreadable_settings_and_an_older_copy() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.fx.reread_fails = Some("no".into());
    assert_eq!(pc.update().0, 5);
    pc.fx.reread_fails = None;
    let mut disk = pc.disk();
    disk[at(NEW[2].0)..at(NEW[2].0 + 4)].fill(0);
    pc.set_disk(&disk);
    pc.fx.calls.set(0);
    pc.fx.asked.clear();
    pc.refused("settings_unreadable", "so they aren't used");
    let key = "files/backotter/ssh_host_ed25519_key";
    assert!(pc.pending().join(key).exists() && pc.fx.asked.is_empty());
    // The way on that it names: without either, after a question of its own.
    std::fs::rename(pc.pending(), pc.dir.path().join("mine")).unwrap();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(pc.fx.asked[0].contains("They can't be read"));
    assert!(pc.fx.asked[0].contains("stop there: that removes every file"));
    assert!(end.all().contains("settings were lost"), "{}", end.all());
}

/// Settings that name no stick, as `stick repair` can leave them, or whose
/// `stick.json` is damaged: the backups name it.
#[test]
fn settings_without_an_id() {
    let damaged = {
        let mut own = vec![file("stick.json", "{")];
        own.extend(own_files().into_iter().filter_map(|(p, b)| {
            let name = p.strip_prefix("backotter/")?.to_string();
            (!name.contains('/')).then(|| file(&name, b))
        }));
        small_fat(
            500,
            bko_backup::stick::fixture::SERIAL,
            bko_backup::stick::fixture::LABEL,
            &[dir("backotter", own)],
        )
    };
    for p3 in [old_config(None), damaged] {
        let mut disk = stick();
        lay(&mut disk, 2000, &p3);
        let mut pc = Pc::new(&disk);
        let end = pc.update();
        assert_eq!(end.0, 0, "{}", end.all());
        assert!(pc.question().contains("don't name the stick's ID"));
        let text = end.all();
        assert!(
            text.contains("Its ID is the one that its backups name"),
            "{text}"
        );
        let (files, id) = settings(&pc.disk());
        assert_eq!(id.as_deref(), Some(STICK_B));
        assert_eq!(files["backotter/ssh_host_ed25519_key"], b"a key");
    }
}

/// Two sticks with one ID, as one was copied from the other with `dd`: neither
/// takes the other's saved settings, or removes them.
#[test]
fn copies_of_a_stick() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.cut(9);
    let (stopped, own) = (pc.disk(), pc.pending());

    // The other one, with a serial number of its own.
    pc.set_disk(&old);
    pc.reader("BB0001");
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    let told = format!("They are left as they are, in {}", own.display());
    assert!(end.all().contains(&told), "{}", end.all());
    assert_eq!(pc.copies(), std::slice::from_ref(&own));

    // It is stopped as well, and has no copy here: the first one's settings are offered, and not
    // taken by themselves.
    pc.set_disk(&stopped);
    pc.fx.calls.set(0);
    pc.fx.asked.clear();
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.fx.yes = false;
    pc.refused("not_confirmed", "NOSETTINGS wasn't typed");
    let [with, without] = &pc.fx.asked[..] else {
        panic!("{:?}", pc.fx.asked);
    };
    let named = format!("{}, saved on 2027-01-15", own.display());
    assert!(with.contains(&named) && with.contains("serial AA0001"));
    assert!(with.contains("type SETTINGS"), "{with}");
    assert!(without.contains(&named), "{without}");
    assert!(!without.contains("no copy"), "{without}");
    assert_eq!(pc.copies(), [own]);

    // And the first one gets its own.
    pc.fx.yes = true;
    pc.reader("AA0001");
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    pc.is_updated(&old, &image(), &own_files(), "the first stick");
    assert!(pc.copies().is_empty());
}

/// A card that is stopped in one reader, and finished in another.
#[test]
fn another_card_reader() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.cut(9);
    let (stopped, first) = (pc.disk(), pc.pending());
    pc.reader("READER2");
    // Cut here too: the settings are chosen once.
    pc.cut(9);
    assert_eq!(pc.copies().len(), 2);
    pc.fx.asked.clear();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert_eq!(pc.fx.asked.len(), 1);
    pc.is_updated(&old, &image(), &own_files(), "in another reader");
    assert_eq!(pc.copies(), std::slice::from_ref(&first));

    // All in one run: it says where the copy still is, and doesn't say "as before".
    pc.set_disk(&stopped);
    pc.fx.asked.clear();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(pc.fx.asked[0].contains("type SETTINGS"));
    let text = end.all();
    let still = format!("came from is still in {}", first.display());
    assert!(text.contains(&still), "{text}");
    assert!(text.contains("Check that they are this stick's"), "{text}");
    pc.is_updated(&old, &image(), &own_files(), "in another reader");

    // Anything else doesn't use them.
    pc.set_disk(&stopped);
    pc.fx.yes = false;
    pc.fx.at_confirm = Some(Box::new(|fx: &mut Fixture| {
        fx.at_confirm = Some(Box::new(|fx: &mut Fixture| fx.yes = true));
    }));
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(end.all().contains("settings were lost"), "{}", end.all());
    assert!(first.join("files/backotter/ssh_host_ed25519_key").exists());

    // Two copies: none is offered, and both are named.
    let second = first.with_extension("old-1");
    let sh = std::process::Command::new("cp")
        .arg("-a")
        .args([&first, &second])
        .status();
    assert!(sh.unwrap().success());
    pc.set_disk(&stopped);
    pc.fx.calls.set(0);
    pc.fx.yes = false;
    pc.fx.asked.clear();
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.refused("not_confirmed", "NOSETTINGS wasn't typed");
    assert_eq!(pc.fx.asked.len(), 1);
    for dir in [&first, &second] {
        assert!(pc.question().contains(&format!("{}, saved", dir.display())));
    }
}

/// The stick, but for its key.
fn with_key(key: &str) -> Vec<u8> {
    let mut disk = stick();
    let own = vec![file("ssh_host_ed25519_key", key)];
    lay(&mut disk, 2000, &config(500, own, vec![], Some(STICK_B)));
    disk
}

/// Two copies of a stick with one serial number and size, whose settings differ
/// since: each copy here is named, and can be used.
#[test]
fn copies_with_one_serial_number() {
    let key = |pc: &Pc| {
        let (files, _) = settings(&pc.disk());
        String::from_utf8(files["backotter/ssh_host_ed25519_key"].clone()).unwrap()
    };
    // Both are stopped: the second one's settings are in the folder of both.
    let mut pc = Pc::new(&with_key("key of A"));
    pc.cut(9);
    let a = pc.disk();
    pc.set_disk(&with_key("key of B"));
    pc.cut(9);
    pc.set_disk(&a);
    let (own, aside) = (pc.pending(), pc.pending().with_extension("old-1"));
    assert_eq!(pc.copies(), [own.clone(), aside.clone()]);
    pc.fx.yes = false;
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.refused("not_confirmed", "UPDATE wasn't typed");
    let named = format!("{}, saved on 2027-01-15", aside.display());
    assert!(pc.question().contains(&named), "{}", pc.question());
    // As the question says.
    let b = pc.dir.path().join("b");
    std::fs::rename(&own, &b).unwrap();
    std::fs::rename(&aside, &own).unwrap();
    pc.fx.yes = true;
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert_eq!(key(&pc), "key of A");
    assert!(end.all().contains("as before"));

    // The second is finished: the first one's are offered.
    let mut pc = Pc::new(&with_key("key of A"));
    pc.cut(9);
    pc.set_disk(&with_key("key of B"));
    assert_eq!(pc.again().0, 0);
    assert_eq!(
        (key(&pc), pc.copies()),
        ("key of B".into(), vec![aside_of(&pc)])
    );
    pc.set_disk(&a);
    pc.fx.asked.clear();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(pc.fx.asked[0].contains(&aside_of(&pc).display().to_string()));
    assert_eq!(key(&pc), "key of A");
}

fn aside_of(pc: &Pc) -> PathBuf {
    pc.pending().with_extension("old-1")
}

/// Backups that changed are told in another reader too, until all is moved away.
#[test]
fn backups_that_changed_and_another_card_reader() {
    let gone = "1 of the 2 backups of ada aren't there any more";
    // Noted in the first reader, or only to be seen in the second.
    for noted in [true, false] {
        let mut pc = Pc::new(&stick());
        pc.fx.reread_fails = Some("no".into());
        assert_eq!(pc.update().0, 5);
        pc.fx.reread_fails = None;
        pc.computer(ADA, "ada", PASSWORD, 1);
        if noted {
            assert_eq!(pc.again().1, "backups_changed");
        }
        let first = pc.pending();
        pc.reader("READER2");
        let calls = pc.fx.calls.get();
        for _ in 0..2 {
            let end = pc.again();
            assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
            let text = end.2.last().unwrap();
            assert!(text.contains(gone), "{text}");
            assert!(text.contains("Nothing was written"), "{text}");
            let from = format!("The folder {} was saved from", first.display());
            assert!(text.contains(&from), "{text}");
            assert!(first.join("changed").exists());
        }
        assert_eq!(pc.fx.calls.get(), calls);
        std::fs::remove_dir_all(&first).unwrap();
        assert_eq!(pc.again().0, 0);
    }
    // On a stopped stick, whose rescue system is finished first.
    let mut pc = Pc::new(&stick());
    pc.cut(9);
    pc.computer(ADA, "ada", PASSWORD, 1);
    pc.reader("READER2");
    for _ in 0..2 {
        let end = pc.again();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        let text = end.2.last().unwrap();
        assert!(
            text.contains(gone) && text.contains("is complete"),
            "{text}"
        );
    }
    let end = pc.again();
    for dir in pc.copies() {
        let dir = dir.display().to_string();
        assert!(end.all().contains(&dir), "{}", end.all());
    }
    assert_eq!(pc.copies().len(), 2);
}

/// The stick is used between two runs: bko-stick-backup moves an older stick's
/// folder, and gives backups new tags, and so new IDs.
#[test]
fn a_stick_that_was_used_between_two_runs() {
    for newer in [false, true] {
        let mut pc = Pc::new(&stick());
        let p4 = pc.dir.path().join("p4");
        let (before, now) = (p4.join("backups/machines/aaaa"), p4.join(ADA));
        assert!(now.ends_with("aaaa"));
        std::fs::create_dir_all(before.parent().unwrap()).unwrap();
        std::fs::rename(&now, &before).unwrap();
        pc.fx.reread_fails = Some("no".into());
        assert_eq!(pc.update().0, 5);
        pc.fx.reread_fails = None;
        std::fs::rename(&before, &now).unwrap();
        let list = now.join("repo/snapshots.out");
        let text = std::fs::read_to_string(&list).unwrap();
        let (id, other) = (format!("{:064x}", 1), format!("{:064x}", 91));
        let tagged = text.replace(
            &format!(r#""id":"{id}""#),
            &format!(r#""id":"{other}","original":"{id}""#),
        );
        assert_ne!(tagged, text);
        std::fs::write(&list, tagged).unwrap();
        if newer {
            std::fs::write(&pc.image, image_for("2027-01-03", "linux", arch())).unwrap();
        }
        let end = pc.again();
        assert_eq!(end.0, 0, "{}", end.all());
        assert!(end.all().contains("ada: proven. Its 2 backups"));
        // That isn't taken for harm, and harm is still seen.
        pc.fx.reread_fails = Some("no".into());
        std::fs::write(&pc.image, image_for("2027-01-04", "linux", arch())).unwrap();
        assert_eq!(pc.again().0, 5);
        pc.fx.reread_fails = None;
        std::fs::write(&list, "[]").unwrap();
        assert_eq!(pc.again().1, "backups_changed");
    }
}

/// Folders that only damage makes: as settings that can't be read.
#[test]
fn damaged_folders() {
    let mut deep = vec![file("x", "x")];
    for _ in 0..6 {
        deep = vec![dir(&"d".repeat(200), deep)];
    }
    let mut disk = stick();
    lay(&mut disk, 2000, &config(500, deep, vec![], Some(STICK_B)));
    let mut pc = Pc::new(&disk);
    pc.fx.yes = false;
    pc.refused("not_confirmed", "NOSETTINGS wasn't typed");
    assert!(pc.question().contains("its folders are damaged"));
}

/// A stick that an earlier run left incomplete, and that isn't written now: it
/// is told that it may not start a computer.  Else it isn't.
#[test]
fn incomplete_and_left_so() {
    const SAID: &str = "the stick may not start a computer";
    let old = stick();
    let mut pc = Pc::new(&old);
    assert_eq!(pc.update().0, 0);
    let (calls, mut left) = (pc.fx.calls.get(), 0);
    for at in 1..=calls {
        let mut pc = Pc::new(&old);
        pc.cut(at);
        let disk = pc.disk();
        let both = gpt::both(&MemSource(disk.clone()));
        let starts =
            disk[..446].iter().any(|b| *b != 0) && both.start.is_ok_and(|t| t.part(3).is_used());
        for backups in [2, 1] {
            pc.computer(ADA, "ada", PASSWORD, backups);
            pc.fx.passwords = [PASSWORD.to_string()].into();
            pc.fx.yes = backups == 1;
            pc.fx.calls.set(0);
            let end = pc.update();
            let text = end.2.last().unwrap();
            if text.contains("Nothing was written") {
                assert_eq!(text.contains(SAID), !starts, "{at}: {text}");
                left += 1;
            }
        }
    }
    assert!(left > calls, "{left}");
}

/// A run without the settings that is cut when the new ones are on the stick.
#[test]
fn settings_that_an_earlier_run_lost() {
    let mut first = Pc::new(&stick());
    first.cut(9);
    let mut pc = Pc::new(&first.disk());
    assert_eq!(pc.update().0, 0);
    let calls = pc.fx.calls.get();
    for at in calls - 2..=calls {
        let mut pc = Pc::new(&first.disk());
        pc.cut(at);
        let end = pc.again();
        assert_eq!(end.0, 0, "{}", end.all());
        assert!(
            !end.all().contains("ID are on it, as before"),
            "{}",
            end.all()
        );
        assert!(end.all().contains("settings on it again"), "{}", end.all());
    }
}

#[test]
fn too_little_room() {
    // The backups begin one sector before the new partition 3's end.
    let end = NEW[2].1;
    for (first, fits) in [(end, false), (end + 1, true)] {
        let mut disk = stick();
        let t = old_table();
        let p4 = part(4, BACKUPS_NAME, first, P4.1);
        btrfs(&mut disk, P4.0, "other");
        btrfs(&mut disk, first, BACKUPS_NAME);
        put(&mut disk, &t.with(&[t.part(1), t.part(2), t.part(3), p4]));
        let mut pc = Pc::new(&disk);
        if fits {
            let end = pc.update();
            assert_eq!(end.0, 0, "{}", end.all());
            continue;
        }
        pc.refused("no_room", "1 MiB are missing. Make a new stick");
        // Before the password.
        assert!(pc.fx.password_prompts.is_empty());
    }
    let mut pc = Pc::new(&stick());
    pc.fx.free = 1 << 20;
    pc.refused("pc_full", "MiB free");
}

#[test]
fn computers_and_sticks_it_does_not_run_with() {
    let new = || Pc::new(&stick());
    let mut pc = new();
    pc.fx.tree.file("/no-btrfs", "");
    pc.refused("no_btrfs", "no btrfs");
    let mut pc = new();
    pc.fx.tree.file("/cdrom/.disk/backotter.json", "{}");
    let end = pc.update();
    assert_eq!((end.0, end.1), (3, "rescue_system"));
    let mut pc = new();
    pc.fx.mounted_at("1", "sdb", 4, "/media/anna/BKOBACKUP");
    pc.refused("in_use", "/media/anna/BKOBACKUP");
    assert!(pc.fx.closed.is_empty());
    let mut pc = new();
    pc.fx.claimed = vec!["/dev/sdb".into()];
    pc.refused("in_use", "in use");
    let mut pc = new();
    pc.fx.add_stick("sdc", StickKind::Usb, None);
    pc.fx.set_serial("sdc", "AA0001");
    pc.refused("same_serial", "2 disks have the serial number AA0001");
    let mut pc = Pc::new(&stick());
    pc.fx.add_stick("sdc", StickKind::Fixed, None);
    let mut ask = pc.ask();
    ask.serial = Some("BB0001".into());
    pc.refused_as(&ask, "fixed_disk", "isn't on USB");
    ask.serial = Some("CC".into());
    let end = pc.update_as(&ask);
    assert_eq!((end.0, end.1), (4, "no_disk"));
    let mut pc = new();
    pc.fx.terminal = false;
    let end = pc.update();
    assert_eq!((end.0, end.1), (2, "no_terminal"));
    pc.untouched(&stick());
}

type Change<'a> = &'a dyn Fn(&mut Vec<u8>);

#[test]
fn images_that_are_refused() {
    let other = if arch() == "amd64" { "arm64" } else { "amd64" };
    for (built, platform, processor, why) in [
        (
            "2027-01-02",
            "freebsd",
            arch(),
            "it is for freebsd, not Linux",
        ),
        ("2027-01-02", "linux", other, "and this computer is"),
    ] {
        let mut pc = Pc::new(&stick());
        std::fs::write(&pc.image, image_for(built, platform, processor)).unwrap();
        pc.refused("wrong_image", why);
        assert!(pc.fx.password_prompts.is_empty());
    }
    let cut: Change<'_> = &|b| b.truncate(1000);
    let table: Change<'_> = &|b| b[600] ^= 1;
    let fat: Change<'_> = &|b| b[at(NEW[2].0)..at(NEW[2].0 + 1)].fill(0);
    let four: Change<'_> = &|b| {
        let t = gpt::of_image(&MemSource(b.clone())).unwrap();
        let more = part(4, "x", 3700, 3701);
        put(b, &t.with(&[t.part(1), t.part(2), t.part(3), more]));
    };
    for (change, why) in [
        (cut, "no image file"),
        (table, ""),
        (fat, "settings partition"),
        (four, ""),
    ] {
        let mut pc = Pc::new(&stick());
        let mut b = image();
        change(&mut b);
        std::fs::write(&pc.image, b).unwrap();
        pc.refused("wrong_image", why);
    }
    // Another sum than the one given; a packed one.
    let mut pc = Pc::new(&stick());
    let mut ask = pc.ask();
    ask.sha256 = Some("0a".repeat(32));
    let end = pc.update_as(&ask);
    assert_eq!((end.0, end.1), (1, "wrong_sum"));
    pc.untouched(&stick());
    ask.image = Some("/x/a.img.xz".into());
    let end = pc.update_as(&ask);
    assert_eq!((end.0, end.1), (3, "packed_image"));
    pc.untouched(&stick());
}

/// A signed release.  (Its image is noise, so it ends right after the check of
/// the signature and the sum.)
#[test]
fn a_signed_release() {
    for (change, want) in [(false, (3, "wrong_image")), (true, (1, ""))] {
        let offer = Offer::new();
        let mut pc = Pc::new(&stick());
        let ask = Ask {
            serial: Some("AA0001".into()),
            image: Some(offer.image.clone()),
            manifest: None,
            sha256: None,
        };
        if change {
            let f = std::fs::File::options().write(true).open(&offer.image);
            f.unwrap().write_all_at(b"x", 1 << 20).unwrap();
        }
        pc.offer = Some(offer);
        let end = pc.update_as(&ask);
        assert_eq!(end.0, want.0, "{}", end.all());
        assert!(want.1.is_empty() || end.1 == want.1, "{}", end.1);
        assert!(!end.all().contains("isn't signed"), "{}", end.all());
        pc.untouched(&stick());
    }
}

#[test]
fn passwords() {
    // Two computers: the second has another password, typed wrong once.
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.computer(NEXT, "babbage", "battery staple", 1);
    pc.fx.passwords = [PASSWORD, "wrong", "battery staple"]
        .map(String::from)
        .into();
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert_eq!(pc.fx.password_prompts.len(), 3);
    assert!(end.all().contains("That isn't the password."));
    assert!(
        end.all().contains("babbage: proven. Its 1 backup opened"),
        "{}",
        end.all()
    );

    // The same password: asked once.  And Enter: not proven, and said so.
    let mut pc = Pc::new(&old);
    pc.computer(NEXT, "babbage", PASSWORD, 1);
    assert_eq!(pc.update().0, 0);
    assert_eq!(pc.fx.password_prompts.len(), 1);
    let mut pc = Pc::new(&old);
    pc.computer(NEXT, "babbage", PASSWORD, 1);
    pc.fx.passwords = ["", PASSWORD].map(String::from).into();
    let end = pc.update();
    assert_eq!(end.0, 0);
    assert!(end.all().contains("ada: not proven"), "{}", end.all());
    assert!(end.all().contains("babbage: proven"), "{}", end.all());
    assert!(
        pc.question()
            .contains("ada: newest backup 2027-01-02 10:00, checked; NOT opened")
    );

    let mut pc = Pc::new(&old);
    pc.fx.passwords = ["a", "b", "c", PASSWORD].map(String::from).into();
    pc.refused("wrong_password", "3 passwords were tried");
    assert!(pc.fx.asked.is_empty());
    // No answer; backups that are damaged; that can't be mounted; none yet.
    let mut pc = Pc::new(&old);
    pc.fx.passwords.clear();
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "no_answer"));
    pc.untouched(&old);
    let mut pc = Pc::new(&old);
    pc.on_p4(&format!("{ADA}/repo/broken"), "");
    pc.refused(
        "backups_dont_open",
        "The cause may be this computer or the stick",
    );
    let mut pc = Pc::new(&old);
    pc.on_p4(&format!("{ADA}/repo/snapshots/1"), "");
    std::fs::remove_file(pc.dir.path().join("p4").join(ADA).join("repo/config")).unwrap();
    pc.refused("backups_dont_open", "in danger");
    let mut pc = Pc::new(&old);
    pc.fx.backups = None;
    pc.refused("backups_dont_open", "bad superblock");
    let mut pc = Pc::new(&old);
    std::fs::remove_dir_all(pc.dir.path().join("p4").join(ADA)).unwrap();
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(pc.question().contains("there are none on it yet"));
    assert!(end.all().contains("nothing to prove"), "{}", end.all());
}

#[test]
fn anything_but_update_stops() {
    let mut pc = Pc::new(&stick());
    pc.fx.yes = false;
    pc.refused("not_confirmed", "UPDATE wasn't typed");
    assert!(!pc.pending().exists());

    // An older image is said to be one.
    let mut pc = Pc::new(&stick());
    std::fs::write(&pc.image, image_for("2026-11-01", "linux", arch())).unwrap();
    pc.fx.yes = false;
    pc.refused("not_confirmed", "");
    assert!(pc.question().contains("WARNING: the new one is OLDER"));
}

/// The stick, or the image, becomes another while the question stands.
#[test]
fn changed_meanwhile() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.fx.at_confirm = Some(Box::new(|fx: &mut Fixture| {
        let f = std::fs::File::options()
            .write(true)
            .open(fx.tree.p("/dev/sdb"));
        // In its settings partition.
        f.unwrap().write_all_at(&[0; 512], 2000 * 512).unwrap();
    }));
    let end = pc.update();
    assert_eq!(end.1, "disk_changed", "{}", end.all());
    assert!(end.all().contains("Nothing was written"), "{}", end.all());
    assert_eq!(pc.fx.calls.get(), 0);

    let mut pc = Pc::new(&old);
    let image_at = pc.image.clone();
    pc.fx.at_confirm = Some(Box::new(move |_: &mut Fixture| {
        let f = std::fs::File::options().write(true).open(&image_at);
        f.unwrap().write_all_at(b"x", 100 * 512).unwrap();
    }));
    // (It is so small that it was kept in memory: what is written is what was checked.  A bigger
    // one that changes stops it: carry.rs.)
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    pc.is_updated(&old, &image(), &own_files(), "the checked image");
}

/// The backups are another after the writes than before.
#[test]
fn backups_that_changed_are_told() {
    let mut pc = Pc::new(&stick());
    let list = pc
        .dir
        .path()
        .join("p4")
        .join(ADA)
        .join("repo/snapshots.out");
    pc.fx.at_take = Some(Box::new(move |_: &mut Fixture| {
        std::fs::write(&list, "[]").unwrap();
    }));
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
    let gone = "2 of the 2 backups of ada aren't there any more (00000000, 00000000)";
    assert!(end.all().contains(gone), "{}", end.all());
    assert!(pc.pending().exists());

    // Running it again doesn't make that go away, and writes nothing.
    let calls = pc.fx.calls.get();
    let now = pc.disk();
    for passwords in [PASSWORD, ""] {
        pc.fx.passwords = [passwords.to_string()].into();
        let end = pc.update();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        assert!(end.all().contains(gone), "{}", end.all());
        assert!(!end.all().contains("proven"), "{}", end.all());
    }
    // Nor does another image: what is on the stick is complete.
    std::fs::write(&pc.image, image_for("2027-01-03", "linux", arch())).unwrap();
    let end = pc.again();
    assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
    assert!(end.all().contains("Nothing was written"), "{}", end.all());
    assert_eq!(pc.fx.calls.get(), calls);
    assert!(pc.disk() == now && pc.pending().join("files").exists());

    // The way on that it names.  No backup is there, so none is proven.
    std::fs::remove_dir_all(pc.pending()).unwrap();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(end.all().contains("ada: nothing to prove"), "{}", end.all());
    assert!(!end.all().contains("proven"), "{}", end.all());
}

/// What one run found goes on to the next, which can't see it without the password.
#[test]
fn a_change_outlives_a_second_cut() {
    let mut other = Pc::new(&stick());
    other.cut(9);
    // (The second: a stopped one whose settings are on another computer.)
    for disk in [stick(), other.disk()] {
        let mut pc = Pc::new(&disk);
        pc.cut(9);
        pc.computer(ADA, "ada", PASSWORD, 1);
        pc.cut(9);
        pc.fx.passwords = [String::new()].into();
        let end = pc.update();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        let gone = "1 of the 2 backups of ada aren't there any more";
        assert!(end.all().contains(gone), "{}", end.all());
    }
}

/// A stick that is pulled out while its backups are looked at shows none of
/// them.  That isn't told, or noted, as harm.
#[test]
fn pulled_out_while_the_backups_are_looked_at() {
    let old = stick();
    let seq = "/sys/block/sdb/diskseq";
    let machines = |fx: &Fixture| fx.backups.clone().unwrap().join("backotter");
    let pull = move |fx: &mut Fixture| {
        fx.tree.file(seq, "8\n");
        let at = machines(fx);
        std::fs::rename(&at, at.with_extension("out")).unwrap();
    };
    let plug = move |fx: &mut Fixture| {
        let at = machines(fx);
        std::fs::rename(at.with_extension("out"), &at).unwrap();
        fx.tree.file(seq, "9\n");
    };
    let mut pc = Pc::new(&old);
    pc.fx.tree.file(seq, "7\n");
    // At the last opening.
    pc.fx.at_confirm = Some(Box::new(move |fx: &mut Fixture| {
        fx.at_backups = Some(Box::new(pull));
    }));
    let end = pc.update();
    assert_eq!(end.0, 5, "{}", end.all());
    assert!(!pc.pending().join("changed").exists());
    // And when a later run looks at them.
    plug(&mut pc.fx);
    pc.fx.at_backups = Some(Box::new(pull));
    let end = pc.again();
    assert_eq!((end.0, end.1), (3, "unreadable"), "{}", end.all());
    assert!(!pc.pending().join("changed").exists());
    plug(&mut pc.fx);
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    pc.is_updated(&old, &image(), &own_files(), "plugged in again");

    // Right after the last write, when partition 4's edges are compared.
    let mut pc = Pc::new(&old);
    assert_eq!(pc.update().0, 0);
    let last = pc.fx.calls.get();
    let mut pc = Pc::new(&old);
    let (disk, kept) = (pc.fx.tree.p("/dev/sdb"), pc.dir.path().join("kept"));
    let (dev, copy) = (disk.clone(), kept.clone());
    let out: AtCall = Box::new(move |_| {
        std::fs::copy(&dev, &copy).unwrap();
        let f = std::fs::File::options().write(true).open(&dev).unwrap();
        f.set_len(P4.0 * 512 + 512).unwrap();
    });
    *pc.fx.at_call.borrow_mut() = Some((last, out));
    let end = pc.update();
    assert_eq!(end.0, 5, "{}", end.all());
    assert!(!pc.pending().join("changed").exists());
    std::fs::copy(kept, disk).unwrap();
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    pc.is_updated(&old, &image(), &own_files(), "plugged in again");
}

/// A rerun is measured by what the first run found, not by what it finds.
#[test]
fn backups_that_changed_between_two_runs() {
    let old = stick();
    for at in [9, 15] {
        // One is gone: the rescue system is finished first, if it is torn.
        let mut pc = Pc::new(&old);
        pc.cut(at);
        pc.computer(ADA, "ada", PASSWORD, 1);
        let end = pc.again();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        let gone = "1 of the 2 backups of ada aren't there any more";
        assert!(end.all().contains(gone), "{}", end.all());
        if at == 9 {
            assert!(
                pc.question()
                    .contains("WARNING: some of its backups changed")
            );
            assert!(pc.question().contains(gone));
            assert!(end.all().contains("rescue system on the stick is complete"));
        }
        assert!(pc.pending().join("files").exists());
        let calls = pc.fx.calls.get();
        let end = pc.again();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        assert_eq!(pc.fx.calls.get(), calls);

        // More of them are fine.
        let mut pc = Pc::new(&old);
        pc.cut(at);
        pc.computer(ADA, "ada", PASSWORD, 3);
        pc.computer(NEXT, "babbage", PASSWORD, 1);
        let end = pc.again();
        assert_eq!(end.0, 0, "{}", end.all());
        assert!(
            end.all().contains("ada: proven. Its 3 backups"),
            "{}",
            end.all()
        );
        pc.is_updated(&old, &image(), &own_files(), "more backups");

        // A computer that wasn't opened by the first run, but by the second.
        let mut pc = Pc::new(&old);
        pc.fx.cut = Some(Cut {
            at,
            left: Left::All,
        });
        pc.fx.passwords = [String::new()].into();
        assert_eq!(pc.update().0, 1);
        pc.cut(at);
        pc.computer(ADA, "ada", PASSWORD, 1);
        let end = pc.again();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());

        // A computer that is there no more.
        let mut pc = Pc::new(&old);
        pc.cut(at);
        std::fs::remove_dir_all(pc.dir.path().join("p4").join(ADA)).unwrap();
        let end = pc.again();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        assert!(
            end.all()
                .contains("the backups of ada aren't there any more")
        );
    }
}

/// The edges of partition 4 are another than when the update began: no failure,
/// as a mount does that, but never "as before".
#[test]
fn edges_that_changed_between_two_runs() {
    let mut old = stick();
    for (at_first, at_second) in [(9, None), (15, None), (9, Some(9)), (15, Some(15))] {
        for place in [at(P4.0) + 100, at(P4.1)] {
            let mut pc = Pc::new(&old);
            pc.cut(at_first);
            let mut disk = pc.disk();
            disk[place] ^= 0xff;
            pc.set_disk(&disk);
            if let Some(at) = at_second {
                pc.cut(at);
            }
            let end = pc.again();
            assert_eq!(end.0, 0, "{}", end.all());
            let text = end.all();
            assert!(
                text.contains("first or last MiB is another than then"),
                "{text}"
            );
            assert!(!text.contains("MiB, are as"), "{text}");
            old[place] ^= 0xff;
            pc.is_updated(&old, &image(), &own_files(), "another edge");
            old[place] ^= 0xff;
        }
    }
    // The same: said so, with when it began.
    let mut pc = Pc::new(&old);
    pc.cut(9);
    let end = pc.again();
    let want = "first and last MiB, are as they were when this update began, on 2027-01-15";
    assert!(end.all().contains(want), "{}", end.all());
    // And when only the proof is missing.
    let mut pc = Pc::new(&old);
    pc.fx.reread_fails = Some("no".into());
    assert_eq!(pc.update().0, 5);
    pc.fx.reread_fails = None;
    let mut disk = pc.disk();
    disk[at(P4.1)] ^= 1;
    pc.set_disk(&disk);
    let end = pc.again();
    assert_eq!(end.0, 0, "{}", end.all());
    let text = end.all();
    assert!(
        text.contains("first or last MiB is another than then"),
        "{text}"
    );
    assert!(!text.contains("every byte of the rescue system"), "{text}");
}

/// Harm done to partition 4, or to its entry, while the stick is written.
#[test]
fn harm_during_the_writes_is_seen() {
    let old = stick();
    let mut pc = Pc::new(&old);
    assert_eq!(pc.update().0, 0);
    let last = pc.fx.calls.get();
    let flip = |place: usize| -> AtCall {
        Box::new(move |disk| {
            let sector = place as u64 / 512 * 512;
            let mut b = disk.read(sector, 512).unwrap();
            b[place % 512] ^= 1;
            disk.write(sector, &b).unwrap();
        })
    };
    let entry: AtCall = Box::new(|disk| {
        let now = gpt::both(&MemSource(disk.read(0, at(SECTORS)).unwrap()));
        let mut now = now.start.unwrap();
        let mut p4 = now.part(4);
        p4.0[20] ^= 1;
        now = now.with(&[now.part(1), now.part(2), now.part(3), p4]);
        for (place, b) in [now.at_start(SECTORS), now.at_end(SECTORS)] {
            disk.write(place, &b).unwrap();
        }
    });
    let harms = [
        (5, flip(at(P4.0) + 100)),
        (last, flip(at(P4.1) + 511)),
        (last, entry),
    ];
    for (n, harm) in harms {
        let mut pc = Pc::new(&old);
        *pc.fx.at_call.borrow_mut() = Some((n, harm));
        let end = pc.update();
        assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
        assert!(
            end.all().contains("partition isn't as it was"),
            "{}",
            end.all()
        );
        assert!(pc.pending().join("changed").exists());
        // The same again, or refused: never as if all were well.
        assert_ne!(pc.again().0, 0);
        assert!(pc.pending().join("files").exists());
    }
}

/// Another stick, or another card, in its place at each later moment.
#[test]
fn swapped_meanwhile() {
    let old = stick();
    // While it is taken: the kernel gave its name to another.
    let mut pc = Pc::new(&old);
    pc.fx.at_take = Some(Box::new(|fx: &mut Fixture| fx.set_serial("sdb", "XX")));
    pc.refused("disk_changed", "another disk, or changed");

    // When it is written, before its backups are opened once more.
    let mut pc = Pc::new(&old);
    pc.fx.tree.file("/sys/block/sdb/diskseq", "7\n");
    pc.fx.at_reread = Some(Box::new(|fx: &mut Fixture| {
        fx.tree.file("/sys/block/sdb/diskseq", "8\n");
    }));
    let end = pc.update();
    assert_eq!(end.0, 5, "{}", end.all());
    assert!(
        end.all().contains("another is in its place"),
        "{}",
        end.all()
    );
    assert!(!end.all().contains("proven"), "{}", end.all());
    assert!(pc.pending().join("whole").exists());

    // The backups that are opened then name another stick.
    let mut pc = Pc::new(&old);
    let marker = pc.dir.path().join("p4/backotter-backup.json");
    pc.fx.at_take = Some(Box::new(move |_: &mut Fixture| {
        let text = std::fs::read_to_string(&marker).unwrap();
        std::fs::write(&marker, text.replace(STICK_B, NEW_ID)).unwrap();
    }));
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "backups_changed"), "{}", end.all());
    assert!(
        end.all().contains("another stick than before"),
        "{}",
        end.all()
    );
}

/// Only some failures of the last opening are signs of damage.
#[test]
fn why_the_backups_dont_open_again() {
    let old = stick();
    for (file, text, exit, why) in [
        ("broken", "", 5, "pack is damaged"),
        ("pw", "another", 1, "password isn't taken any more"),
        ("config", "", 1, "has no config file"),
    ] {
        let mut pc = Pc::new(&old);
        // (Without it, a repository that has no config was never finished.)
        pc.on_p4(&format!("{ADA}/repo/snapshots/1"), "");
        let p = pc.dir.path().join("p4").join(ADA).join("repo").join(file);
        let now = p.clone();
        pc.fx.at_take = Some(Box::new(move |_: &mut Fixture| match file {
            "config" => std::fs::remove_file(now).unwrap(),
            _ => std::fs::write(now, text).unwrap(),
        }));
        let end = pc.update();
        assert_eq!(end.0, exit, "{}", end.all());
        assert!(end.all().contains(why), "{}", end.all());
        assert_eq!(end.all().contains("may be failing"), exit == 1);
        if exit == 5 {
            assert!(end.all().contains("run the same command"), "{}", end.all());
            std::fs::remove_file(p).unwrap();
            let end = pc.again();
            assert_eq!(end.0, 0, "{}", end.all());
            pc.is_updated(&old, &image(), &own_files(), "opened later");
        }
    }
}

#[test]
fn ctrl_c() {
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.stop = Some(stop);
    pc.fx.at_confirm = Some(Box::new(|_: &mut Fixture| {
        stop.store(true, Ordering::SeqCst);
    }));
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "interrupted"), "{}", end.all());
    assert!(end.all().contains("Nothing was written"));
    pc.untouched(&old);
}

/// Ctrl-C while the backups are opened, before and after: no damage is told.
#[test]
fn ctrl_c_while_the_backups_are_opened() {
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.stop = Some(stop);
    let now = || Box::new(|_: &mut Fixture| stop.store(true, Ordering::SeqCst));
    pc.fx.at_backups = Some(now());
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "interrupted"), "{}", end.all());
    pc.untouched(&old);

    stop.store(false, Ordering::SeqCst);
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.fx.at_confirm = Some(Box::new(move |fx: &mut Fixture| {
        fx.at_backups = Some(now());
    }));
    let end = pc.update();
    assert_eq!((end.0, end.1), (1, "interrupted"), "{}", end.all());
    assert!(end.all().contains("only proves them"), "{}", end.all());

    stop.store(false, Ordering::SeqCst);
    pc.fx.passwords = [PASSWORD.to_string()].into();
    let calls = pc.fx.calls.get();
    let end = pc.update();
    assert_eq!(end.0, 0, "{}", end.all());
    assert_eq!(pc.fx.calls.get(), calls);
    pc.is_updated(&old, &image(), &own_files(), "after Ctrl-C");
}

/// With the real rustic-bko that `BKO_BACKUP_TEST_RUSTIC` names, when it does:
/// a repository that can't be written is opened, and not changed.
#[test]
fn the_real_rustic() {
    let Some(exe) = std::env::var_os("BKO_BACKUP_TEST_RUSTIC") else {
        return;
    };
    let old = stick();
    let mut pc = Pc::new(&old);
    let (own, top) = (pc.dir.path().join("rustic-bko"), pc.dir.path().join("p4"));
    std::fs::remove_file(&own).unwrap();
    std::fs::copy(exe, &own).unwrap();
    let repo = top.join(ADA).join("repo");
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::create_dir(&repo).unwrap();
    let password = pc.dir.path().join("pw");
    std::fs::write(&password, PASSWORD).unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        let out = std::process::Command::new(&own)
            .env("RUSTIC_REPOSITORY", format!("local:{}", repo.display()))
            .args(["--no-cache", "--no-progress", "--password-file"])
            .arg(&password)
            .args(args)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{args:?}: {err}");
    };
    run(&["init".as_ref()]);
    run(&["backup".as_ref(), pc.image.as_os_str()]);
    let listed = || {
        let mode = ["-R", "-l", "--time-style=full-iso"];
        let out = std::process::Command::new("ls")
            .args(mode)
            .arg(&top)
            .output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let writable = |is: &str| {
        let chmod = std::process::Command::new("chmod")
            .args(["-R", is])
            .arg(&top)
            .status();
        assert!(chmod.unwrap().success());
    };
    writable("a-w");
    let before = listed();
    pc.fx.passwords = ["wrong", PASSWORD].map(String::from).into();
    let end = pc.update();
    let after = listed();
    writable("u+w");
    assert_eq!(end.0, 0, "{}", end.all());
    assert!(
        end.all().contains("That isn't the password."),
        "{}",
        end.all()
    );
    assert!(
        end.all().contains("ada: proven. Its 1 backup opened"),
        "{}",
        end.all()
    );
    assert_eq!(after, before);

    // A snapshot's file that is damaged.
    let snapshots = repo.join("snapshots");
    let one = std::fs::read_dir(&snapshots)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    writable("u+w");
    std::fs::write(one.path(), "damaged").unwrap();
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.fx.calls.set(0);
    pc.refused("backups_dont_open", "don't open");
}

/// A saved copy that names other backups: never used, and never lost.
#[test]
fn a_saved_copy_of_other_backups() {
    let old = stick();
    let mut pc = Pc::new(&old);
    pc.fx.cut = Some(Cut {
        at: 9,
        left: Left::All,
    });
    assert_eq!(pc.update().0, 1);
    let mut disk = pc.disk();
    // Its partition 4 was made again meanwhile.
    disk[at(P4.0 + 128) + 0x20] ^= 1;
    pc.set_disk(&disk);
    pc.fx.cut = None;
    pc.fx.calls.set(0);
    pc.fx.passwords = [PASSWORD.to_string()].into();
    pc.refused("other_saved", "other backups");
    assert!(pc.pending().join("files").exists());
}

#[test]
fn the_list() {
    let list = Ask::default();
    let mut pc = Pc::new(&stick());
    let end = pc.update_as(&list);
    assert_eq!(end.0, 0);
    assert_eq!(
        end.2,
        [
            &format!("{SDB}, named \"drawer\": a BackOtter stick with backups"),
            "To update it: sudo bko-backup stick update --serial AA0001 IMAGE",
        ]
    );
    let mut ask = pc.ask();
    ask.serial = None;
    let end = pc.update_as(&ask);
    assert!(
        end.2[1].contains(&format!("--sha256 {}", ask.sha256.unwrap())),
        "{end:?}"
    );
    assert!(
        end.2[1].ends_with(&pc.image.display().to_string()),
        "{end:?}"
    );
    ask.image = Some("/x/my images/it's.img".into());
    ask.sha256 = None;
    ask.manifest = Some("/x/a b.json".into());
    assert_eq!(
        pc.update_as(&ask).2[1],
        r"To update it: sudo bko-backup stick update --manifest '/x/a b.json' --serial AA0001 '/x/my images/it'\''s.img'"
    );
    pc.untouched(&stick());

    // One without backups; two with one serial number; none.
    let mut disk = stick();
    let t = old_table();
    put(&mut disk, &t.with(&[t.part(1), t.part(2), t.part(3)]));
    let end = Pc::new(&disk).update_as(&list);
    assert_eq!(
        end.2,
        [format!(
            "{SDB}, named \"drawer\": a BackOtter stick without backups: use bko-backup stick write"
        )]
    );
    pc.fx.add_stick("sdc", StickKind::Usb, None);
    pc.fx.set_serial("sdc", "AA0001");
    let end = pc.update_as(&list);
    assert_eq!((end.0, end.1), (3, "same_serial"));
    let end = Pc::new(&vec![0; 8 << 20]).update_as(&list);
    assert_eq!((end.0, end.1), (4, "no_disk"));
}

#[test]
fn the_fixture_is_a_stick() {
    let disk = MemSource(stick());
    assert_eq!(gpt::both(&disk).table(), Some(&old_table()));
    assert!(disk.size() == SECTORS * 512 && Path::new("/").is_absolute());
}
