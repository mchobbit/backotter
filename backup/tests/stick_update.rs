//! `bko-backup stick update` whole and without root (src/stick/renew.rs): a
//! stick that is a file with real tables, a real partition 3 and the start of a
//! btrfs; a folder for what is on that btrfs; and a shell script for
//! rustic-bko.  The writes alone, cut off at each: src/stick/carry.rs.  With
//! real devices and mounts: `tests/stick_update_root.rs`.

#[allow(dead_code, reason = "its `write_file` is for stick write's tests")]
#[path = "data/release/offer.rs"]
mod offer;

use bko_backup::exit::{Exit, Stop};
use bko_backup::run::bundle::Programs;
use bko_backup::run::report::Report;
use bko_backup::run::{Host, Paths, Start};
use bko_backup::stick::Media;
use bko_backup::stick::fixture::{
    Cut, Fixture, Left, NEW_ID, STICK_B, StickKind, marker, small_fat,
};
use bko_backup::stick::gpt::sample::{part, put, table};
use bko_backup::stick::gpt::{self, BACKUPS_NAME, Entry, Table};
use bko_backup::stick::iso;
use bko_backup::stick::renew::{Ask, renew};
use bko_holt::bytes::{ByteSource as _, MemSource, sha256_hex};
use bko_holt::fatfs::Volume;
use bko_holt::fatfs::testimg::{Node, dir, file};
use bko_holt::json::{Value, parse};
use bko_holt::testutil::TempDir;
use offer::{Offer, arch};
use std::collections::BTreeMap;
use std::os::unix::fs::{FileExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const SDB: &str = "/dev/sdb (Cruzer Blade, 0.0 GB, serial AA0001)";
const STICK_JSON: &str = "backotter/stick.json";
const SECTORS: u64 = 12288;
/// Partition 4, up to the last table.
const P4: (u64, u64) = (8192, SECTORS - 64);
/// The image's partitions 1 to 3, and its size.
const NEW: [(u64, u64); 3] = [(64, 1999), (2000, 2999), (3000, 3599)];
const IMAGE: u64 = 4200;
const PASSWORD: &str = "correct horse";
const ADA: &str = "backotter/machines/aaaa";
const NEXT: &str = "backotter/machines/bbbb";

type Files = BTreeMap<String, Vec<u8>>;

fn noise(seed: u64, sectors: u64) -> Vec<u8> {
    (0..sectors * 64)
        .flat_map(|i| (i + seed).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes())
        .collect()
}

fn at(sector: u64) -> usize {
    usize::try_from(sector * 512).unwrap()
}

fn lay(disk: &mut [u8], sector: u64, b: &[u8]) {
    disk[at(sector)..at(sector) + b.len()].copy_from_slice(b);
}

fn stick_json(id: Option<&str>) -> String {
    let id = id.map_or("null".into(), |id| format!("\"{id}\""));
    format!(
        r#"{{"format": "backotter-stick", "schema": 1, "image_id": "{}", "stick_id": {id}}}"#,
        bko_backup::stick::fixture::IMAGE_ID
    )
}

/// A partition 1 built on the day BUILT: its marker for PLATFORM, and its info.
fn system(built: &str, platform: &str, processor: &str, sectors: u64) -> Vec<u8> {
    let mut doc = parse(&marker()).unwrap();
    doc.put("built", format!("{built}T10:00:00Z"));
    doc.put("platform", platform);
    let mut config = doc.get("config_partition").unwrap().clone();
    config.put("sectors", sectors);
    doc.put("config_partition", config);
    let info = format!("Ubuntu-Server 26.10 \"X\" - Official {processor} (20261010)");
    iso::sample(&[("info", &info), ("backotter.json", &doc.pretty())])
}

/// A partition 3 of SECTORS, with OWN in the folder backotter and ROOT beside.
fn config(sectors: u64, mut own: Vec<Node>, root: Vec<Node>, id: Option<&str>) -> Vec<u8> {
    own.push(file("stick.json", stick_json(id)));
    let mut all = vec![dir("backotter", own)];
    all.extend(root);
    small_fat(
        u32::try_from(sectors).unwrap(),
        bko_backup::stick::fixture::SERIAL,
        bko_backup::stick::fixture::LABEL,
        &all,
    )
}

fn image_for(built: &str, platform: &str, processor: &str) -> Vec<u8> {
    let mut b = noise(9000, IMAGE);
    let parts = [(0x11, "ISO"), (0x12, "EFI"), (0x13, "config")];
    let parts: Vec<Entry> = parts
        .iter()
        .zip(NEW)
        .map(|(&(n, name), (first, last))| part(n, name, first, last))
        .collect();
    put(&mut b, &table(0x77, IMAGE, &parts));
    lay(&mut b, 64, &system(built, platform, processor, 600));
    let own = vec![
        file("settings.json", "{}"),
        dir("bin", vec![file("bko-holt", "new holt")]),
        dir("machines", vec![]),
    ];
    let p3 = config(600, own, vec![file("README.txt", "new")], None);
    lay(&mut b, NEW[2].0, &p3);
    b
}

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

fn old_config(id: Option<&str>) -> Vec<u8> {
    let machine = dir(
        "0b54c3de-1111-4222-8333-444455556666",
        vec![file("system.json", "{}")],
    );
    let own = vec![
        file("settings.json", "{\"name\": \"drawer\"}"),
        file("ssh_host_ed25519_key", "a key"),
        file("empty", ""),
        dir(
            "reports",
            vec![dir("2027", vec![file("Long name (1).txt", "r")])],
        ),
        dir("machines", vec![machine]),
        dir("bin", vec![file("bko-holt", "old holt")]),
        dir("stick-backup", vec![file("gpt.bin", "old table")]),
    ];
    let root = vec![file("README.txt", "old"), file("photo.jpg", "p")];
    config(500, own, root, id)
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
    paths: Paths,
    fx: Fixture,
    image: PathBuf,
    offer: Option<Offer>,
    stop: Option<&'static AtomicBool>,
}

/// How a command ended: its exit, a stop's code, and all it said.
#[derive(Debug)]
struct End(i32, &'static str, Vec<String>);

impl End {
    fn all(&self) -> String {
        self.2.join("\n")
    }
}

const RUSTIC: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
here=$(dirname "$0")
echo "$*" >> "$here/rustic.log"
while [ $# -gt 0 ]; do
    case $1 in
        --password-file) password=$(cat "$2"); shift;;
        config) what=config;;
        snapshots) what=snapshots;;
    esac
    shift
done
repo=${RUSTIC_REPOSITORY#local:}
[ -e "$repo/config" ] || { echo "No repository config file found" >&2; exit 1; }
[ -e "$repo/broken" ] && { echo "pack is damaged" >&2; exit 1; }
if [ "$password" != "$(cat "$repo/pw")" ]; then
    echo "The password that has been entered, seems to be incorrect" >&2
    exit 1
fi
cat "$repo/$what.out"
"#;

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
            paths,
            fx,
            image: image_at,
            offer: None,
            stop: None,
        };
        pc.set_disk(disk);
        pc.on_p4(
            "backotter-backup.json",
            &format!(
                r#"{{"format": "backotter-stick-backup", "schema": 1, "stick_id": "{STICK_B}"}}"#
            ),
        );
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
        let id = |n: usize| format!("{n:064x}");
        let list: Vec<String> = (1..=backups)
            .map(|n| {
                format!(
                    r#"{{"id":"{}","time":"2027-01-0{n}T10:00:00Z","tree":"e1","paths":["/"],"hostname":"{name}","username":"","uid":0,"gid":0}}"#,
                    id(n)
                )
            })
            .collect();
        let config = format!(r#"{{"id":"{}","version":2}}"#, id(77));
        let rows: Vec<String> = (1..=backups)
            .map(|n| format!("bko27010{n}1000  checked  {name}  0000"))
            .collect();
        for (file, text) in [
            ("repo/config", "x"),
            ("repo/pw", password),
            ("repo/config.out", &config),
            ("repo/snapshots.out", &format!("[{}]", list.join(","))),
            ("backups.txt", &rows.join("\n")),
        ] {
            self.on_p4(&format!("{at}/{file}"), text);
        }
    }

    fn ask(&self) -> Ask {
        let image = std::fs::read(&self.image).unwrap_or_default();
        Ask {
            serial: Some("AA0001".into()),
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

    fn pending(&self) -> PathBuf {
        self.paths.state.join("stick-update").join(STICK_B)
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
    fn mount_target(
        &mut self,
        _: &str,
        _: bool,
        _: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        unreachable!()
    }
    fn pin(&mut self, _: &bko_backup::store::Machine) -> Result<PathBuf, String> {
        unreachable!()
    }
    fn busy(&mut self) -> Vec<String> {
        unreachable!()
    }
    fn hold_awake(&mut self, _: &mut dyn FnMut(&str)) {
        unreachable!()
    }
    fn dump(&mut self, _: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        unreachable!()
    }
    fn special(&self) -> bko_backup::special::Live {
        unreachable!()
    }
    fn others(&mut self, _: &Value, _: &bko_backup::tree::Setup<'_>) -> Result<Vec<String>, Stop> {
        unreachable!()
    }
    fn root_meta(&self) -> Result<Value, String> {
        unreachable!()
    }
    fn build_tree(
        &mut self,
        _: &bko_backup::tree::Plan,
        _: &mut dyn FnMut(&str),
    ) -> Result<PathBuf, Stop> {
        unreachable!()
    }
    fn release_tree(&mut self) -> Vec<String> {
        unreachable!()
    }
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
    let aside = other.pending().with_file_name(format!("{STICK_B}.old-1"));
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
    with(&|disk| lay(disk, 2000, &old_config(None))).refused("other_stick_id", "no stick");
    let mut pc = Pc::new(&stick());
    std::fs::remove_file(pc.dir.path().join("p4/backotter-backup.json")).unwrap();
    pc.refused("not_our_backups", "backotter-backup.json");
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
    assert!(end.all().contains("another than before"), "{}", end.all());
    assert!(pc.pending().exists());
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
