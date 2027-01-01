//! `bko-backup stick write` whole and without root (src/stick/image.rs): a test
//! machine's sticks (`stick::fixture`), and a release signed by the real
//! minisign with throwaway keys (tests/data/release/make.sh).  With a real
//! repository, so that this computer's record is written: `tests/run_whole.rs`.
//! With real disks: `tests/stick_image_root.rs`, `testvm/stick-write-check.sh`.

#[path = "data/release/offer.rs"]
mod offer;

use bko_backup::exit::{Exit, Stop};
use bko_backup::run::{Host, Paths, Start};
use bko_backup::state;
use bko_backup::stick::fixture::{
    AtConfirm, BABBAGE, Busy, Fixture, Flash, LOVELACE, NEW_ID, STICK_B, StickKind,
};
use bko_backup::stick::{Media, StickJsonStep};
use bko_holt::fatfs::testimg::{dir, file};
use bko_holt::json::{Value, parse};
use bko_holt::testutil::TempDir;
use offer::{Offer, arch, image};
use std::collections::BTreeMap;
use std::os::unix::fs::{FileExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

const SDB: &str = "/dev/sdb (Cruzer Blade, 0.0 GB, serial AA0001)";
const STICK_JSON: &str = "backotter/stick.json";
const DONE: &str = "You can take the stick out. Try it once: start this computer from it.";
const NOT_SET_UP: &str = "BackOtter isn't set up here yet, so the stick doesn't know this computer. After bko-backup setup, each backup writes it to the stick when it is plugged in.";
const EMPTY: &str = "The stick is erased and doesn't start a computer. Run the same command again.";

type Files = BTreeMap<String, Vec<u8>>;

/// A computer with sticks, and a release offered to it.
struct Pc {
    offer: Rc<Offer>,
    dir: TempDir,
    paths: Paths,
    fx: Fixture,
    stop: Option<&'static AtomicBool>,
    locked: bool,
}

/// How a command ended: its exit, a stop's code, and all it said.
#[derive(Debug, PartialEq)]
struct End(i32, &'static str, Vec<String>);

impl Pc {
    fn new(mut fx: Fixture) -> Self {
        fx.yes = true;
        let dir = TempDir::new("bko-backup-stick-image");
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
        // What was at the disk's start.
        disk(&fx).write_all_at(&[7; 8192], 0).unwrap();
        Pc {
            offer: Rc::new(Offer::new()),
            dir,
            paths,
            fx,
            stop: None,
            locked: false,
        }
    }

    fn write(&mut self) -> End {
        let image = self.offer.image.clone();
        self.write_file(&image)
    }

    fn write_file(&mut self, file: &Path) -> End {
        let (done, mut said) = Rc::clone(&self.offer).write_file(self, file);
        assert!(self.fx.mounted().is_none());
        match done {
            Ok(exit) => End(exit as i32, "", said),
            Err(e) => {
                said.push(e.text);
                End(e.exit as i32, e.code, said)
            }
        }
    }

    /// `write`, which ends with EXIT and CODE: the last thing it said.
    fn ends(&mut self, exit: Exit, code: &str) -> String {
        let End(got, its, mut said) = self.write();
        assert_eq!((got, its), (exit as i32, code), "{said:?}");
        said.pop().unwrap()
    }

    fn saved(&self) -> PathBuf {
        self.paths.state.join("stick-saved")
    }

    /// What setup leaves, its drive not plugged in.
    fn set_up(&self) {
        let dir = &self.paths.state;
        state::ensure_dir(dir).unwrap();
        let config = format!(
            r#"{{"format": "bko-backup-config", "schema": 1,
                "target": {{"kind": "local", "uuid": "1b2c3d4e-0000-4000-8000-000000000001"}},
                "repository_id": "{}", "disks": ["S4EWNX0R123456"]}}"#,
            "0a".repeat(32)
        );
        for (name, text) in [
            ("config.json", config.as_str()),
            ("install-id", LOVELACE),
            ("password", "correct horse"),
        ] {
            state::write_file(dir, name, format!("{text}\n").as_bytes()).unwrap();
        }
    }

    /// The question asked last, its lines.
    fn question(&self) -> Vec<&str> {
        self.fx.asked.last().unwrap().lines().collect()
    }
}

/// The whole disk sdb.
fn disk(fx: &Fixture) -> std::fs::File {
    let p = fx.tree.p("/dev/sdb");
    std::fs::File::options()
        .read(true)
        .write(true)
        .open(p)
        .unwrap()
}

fn disk_bytes(fx: &Fixture) -> Vec<u8> {
    std::fs::read(fx.tree.p("/dev/sdb")).unwrap()
}

/// The image is on sdb, and its last MiB is clean.
fn is_written(fx: &Fixture) -> bool {
    let b = disk_bytes(fx);
    b.starts_with(&image()) && b[b.len() - (1 << 20)..].iter().all(|&x| x == 0)
}

fn blank() -> Fixture {
    let mut fx = Fixture::with_fat("sdb", "X", &[]);
    fx.drop_partitions("sdb");
    fx
}

/// A stick of `BackOtter` with two computers' records and more.
fn used() -> Fixture {
    let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
    fx.set_removable("sdb", true);
    fx.set_stick_id("sdb", Some(STICK_B));
    for (path, b) in own_files() {
        fx.put("sdb", &path, &b);
    }
    // Not kept.
    for path in [
        "backotter/stick.json.new",
        "backotter/bin/bko-holt",
        "backotter/stick-backup/gpt.bin",
        "photo.jpg",
        "notes/a.txt",
    ] {
        fx.put("sdb", path, b"not kept");
    }
    fx
}

fn own_files() -> Files {
    [
        ("backotter/settings.json".into(), "{\"changed\": true}"),
        ("backotter/authorized_keys".into(), "ssh-ed25519 AAAA m"),
        ("backotter/ssh_host_ed25519_key".into(), "a key"),
        ("backotter/boot.env".into(), ""),
        ("backotter/.hidden".into(), "h"),
        ("backotter/reports/2027/Long name (1).txt".into(), "r"),
        (format!("backotter/machines/{LOVELACE}/system.json"), "{}"),
        (format!("backotter/machines/{BABBAGE}/system.json"), "{ }"),
    ]
    .map(|(path, text): (String, _)| (path, text.as_bytes().to_vec()))
    .into()
}

/// The stick has the own files again, its ID, and else what is the image's.
fn has_all_back(fx: &Fixture, id: &str) {
    has_back(fx, id, &own_files());
}

fn has_back(fx: &Fixture, id: &str, files: &Files) {
    let mut now = fx.files("sdb");
    let doc = now.remove(STICK_JSON).unwrap();
    let doc = parse(std::str::from_utf8(&doc).unwrap()).unwrap();
    assert_eq!(doc.get_str("stick_id"), Some(id));
    assert!(doc.get_str("image_id").is_some());
    now.remove("README.txt").unwrap();
    assert_eq!(&now, files);
}

impl Host for Pc {
    fn paths(&self) -> &Paths {
        &self.paths
    }
    fn start(&mut self, how: Start, _: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        assert!(matches!(how, Start::Check));
        if self.locked {
            return Err(Stop::new(Exit::Deferred, "locked", "another run"));
        }
        Ok(())
    }
    fn open_bundle(
        &mut self,
        _: &mut dyn FnMut(&str),
    ) -> Result<bko_backup::run::bundle::Programs, Stop> {
        Err(Stop::new(Exit::Failed, "bundle", "no programs here"))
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
        Ok(None)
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

fn gets() -> String {
    format!(
        "It gets: BackOtter's rescue image 0.4.0 for {}, 0.0 GB, of 2027-03-01T10:00:00Z.",
        arch()
    )
}

#[test]
fn a_blank_stick() {
    let mut pc = Pc::new(blank());
    disk(&pc.fx).write_all_at(&[0; 8192], 0).unwrap();
    let End(exit, _, said) = pc.write();
    assert_eq!(exit, 0, "{said:?}");
    assert_eq!(
        said,
        [
            &format!("checking {}", pc.offer.image.display()),
            "writing: 100%",
            "comparing: 100%",
            &format!("The rescue image 0.4.0 is on the stick, and compared: {SDB}"),
            NOT_SET_UP,
            DONE,
        ]
    );
    assert!(is_written(&pc.fx));
    assert_eq!(
        pc.question(),
        [
            &format!("This stick will be erased: {SDB}"),
            "On it now:",
            "  nothing that BackOtter knows",
            &gets(),
            "Everything on the stick is lost. Nothing brings it back.",
            "Type ERASE to go on. Anything else stops: ",
        ]
    );
    assert_eq!(pc.fx.word, "ERASE");
    // Nothing is mounted to be written, and nothing was saved.
    assert!(!pc.fx.mounts().iter().any(|m| m.ends_with("rw")));
    assert!(!pc.paths.state.exists());
    assert_eq!(pc.fx.claims, ["/dev/sdb"]);
}

#[test]
fn a_stick_that_the_desktop_mounted() {
    let mut fx = Fixture::with_fat("sdb", "PHOTOS", &[file("a.jpg", "x")]);
    fx.mounted_at("1", "sdb", 1, "/media/anna/PHOTOS");
    fx.add_stick("sdc", StickKind::Usb, None);
    let mut pc = Pc::new(fx);
    Rc::get_mut(&mut pc.offer).unwrap().version = "0.5.0";
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    assert!(is_written(&pc.fx));
    assert_eq!(pc.fx.closed, ["/media/anna/PHOTOS"]);
    assert_eq!(
        pc.question(),
        [
            &format!("This stick will be erased: {SDB}"),
            "On it now:",
            "  /dev/sdb1: vfat, named PHOTOS, 0.0 GB, open at /media/anna/PHOTOS (it is closed first)",
            &gets(),
            "It is older than this BackOtter (0.5.0).",
            "Everything on the stick is lost. Nothing brings it back.",
            "Left alone: /dev/sdc (Cruzer Blade, 0.0 GB, serial BB0001) (a USB hard disk: name it with --device)",
            "Type ERASE to go on. Anything else stops: ",
        ]
    );
}

#[test]
fn a_backotter_sticks_own_files_come_back() {
    let mut pc = Pc::new(used());
    // Written since the question, by the desktop.
    let late = "backotter/reports/late";
    pc.fx.at_take = Some(Box::new(|fx| fx.put("sdb", late, b"l")));
    // While the files go back, the disk is held.
    pc.fx.after_unmount = Some(Box::new(|fx| assert!(disk(fx).try_lock().is_err())));
    let End(exit, _, said) = pc.write();
    assert_eq!(exit, 0, "{said:?}");
    assert!(pc.fx.after_unmount.is_none());
    let mut files = own_files();
    files.insert(late.into(), b"l".to_vec());
    has_back(&pc.fx, STICK_B, &files);
    assert!(is_written(&pc.fx));
    let back = "The stick's settings and the records of 2 computers are back on it.";
    assert_eq!(said[4], back);
    assert_eq!(std::fs::read_dir(&pc.paths.state).unwrap().count(), 0);
    let q = pc.question();
    assert_eq!(
        q[2..],
        [
            "  /dev/sdb1: nothing that BackOtter knows, 0.0 GB",
            "  /dev/sdb2: nothing that BackOtter knows, 0.0 GB",
            "  /dev/sdb3: vfat, named BACKOTTER, 0.0 GB",
            "It is a BackOtter stick. Its settings and the records of 2 computers are saved first and put back.",
            "Lost from its settings partition: notes, photo.jpg",
            "Was a whole computer ever backed up onto this stick itself, and the stick written again since? Those backups may still be there. Then stop here.",
            &gets(),
            "Everything on the stick is lost. Nothing brings it back.",
            "Type ERASE to go on. Anything else stops: ",
        ]
    );

    // And once more, over the new image.
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    has_back(&pc.fx, STICK_B, &files);
    let q = pc.question();
    assert!(!q.iter().any(|l| l.starts_with("Lost")), "{q:?}");
}

#[test]
fn a_stick_without_an_id_gets_one_and_an_untouched_one_loses_nothing() {
    let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
    fx.set_removable("sdb", true);
    let mut pc = Pc::new(fx);
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    let q = pc.question();
    assert_eq!(
        q[5],
        "It is a BackOtter stick. Its settings and the records of 0 computers are saved first and put back."
    );
    assert!(q[6].starts_with("Was a whole computer"), "{q:?}");
    let doc = &pc.fx.files("sdb")[STICK_JSON];
    let doc = parse(std::str::from_utf8(doc).unwrap()).unwrap();
    assert_eq!(doc.get_str("stick_id"), Some(NEW_ID));

    // Six more at its root: five are named.  What a name holds can't harm the terminal.
    for n in 1..=6 {
        pc.fx.put("sdb", &format!("f{n} é"), b"x");
    }
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    let q = pc.question();
    assert_eq!(
        q[6],
        "Lost from its settings partition: f1 é, f2 é, f3 é, f4 é, f5 é, and 1 more"
    );
}

/// The exit statuses 2, 3 and 4 say that nothing was erased: not a byte is
/// changed, and nothing is taken away.
#[test]
fn refused_with_nothing_changed() {
    type Change = fn(&mut Pc);
    let cases: [(&str, i32, Change); 17] = [
        ("no_terminal", 2, |pc| pc.fx.terminal = false),
        ("locked", 4, |pc| pc.locked = true),
        ("not_confirmed", 3, |pc| pc.fx.yes = false),
        ("bad_file", 1, |pc| {
            let f = std::fs::File::options().write(true).open(&pc.offer.image);
            f.unwrap().write_all_at(b"x", 2 << 20).unwrap();
        }),
        ("no_disk", 4, |pc| {
            pc.fx.tree.file("/sys/block/sdb/size", "0\n");
        }),
        ("name_the_disk", 2, |pc| pc.fx.set_removable("sdb", false)),
        ("several_disks", 2, |pc| {
            pc.fx.add_stick("sdc", StickKind::Usb, None);
            pc.fx.set_removable("sdc", true);
        }),
        ("disk_refused", 3, |pc| pc.fx.busy("sdb", Busy::Swap)),
        ("has_backups", 3, |pc| {
            pc.fx.set_partition("sdb", 4, &[0; 4096]);
        }),
        ("backup_drive", 3, |pc| {
            pc.set_up();
            let link = "/dev/disk/by-uuid/1b2c3d4e-0000-4000-8000-000000000001";
            pc.fx.links.insert(link.into(), "/dev/sdb2".into());
        }),
        // The settings can't be read, so the drive can't be compared.
        ("bad_state", 2, |pc| {
            pc.set_up();
            let p = pc.paths.state.join("config.json");
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o666)).unwrap();
        }),
        ("config_unreadable", 3, |pc| {
            pc.fx.put("sdb", "backotter/caf\u{e9}", b"x");
        }),
        ("other_backotter", 3, |pc| pc.fx.no_marker("/dev/sdb1")),
        ("in_use", 3, |pc| pc.fx.claimed.push("/dev/sdb".into())),
        ("unmount_failed", 3, |pc| {
            pc.fx.busy("sdb", Busy::SystemMounted);
            pc.fx.close_fails = Some("busy".into());
        }),
        ("disk_changed", 3, |pc| {
            let swap: AtConfirm = Box::new(|fx| fx.set_stick_id("sdb", Some(NEW_ID)));
            pc.fx.at_confirm = Some(swap);
        }),
        ("save_failed", 1, |pc| {
            // Its folder can't be made: that of the state isn't there.
            pc.paths.state = pc.dir.path().join("none/state");
        }),
    ];
    for (code, exit, change) in cases {
        let mut pc = Pc::new(used());
        change(&mut pc);
        let before = disk_bytes(&pc.fx);
        let files = pc.fx.files("sdb");
        let End(got, its, said) = pc.write();
        assert_eq!((got, its), (exit, code), "{said:?}");
        assert!(disk_bytes(&pc.fx) == before, "{code}");
        assert!(!pc.saved().exists(), "{code}");
        if code != "disk_changed" {
            assert_eq!(pc.fx.files("sdb"), files, "{code}");
        }
        // Asked only when nothing else speaks against it.
        let after = [
            "not_confirmed",
            "unmount_failed",
            "disk_changed",
            "save_failed",
        ];
        assert_eq!(
            pc.fx.asked.len(),
            usize::from(after.contains(&code)),
            "{code}"
        );
        assert!(!pc.fx.mounts().iter().any(|m| m.ends_with("rw")));
    }
}

#[test]
fn the_words_of_the_first_refusals() {
    let mut pc = Pc::new(blank());
    pc.fx.terminal = false;
    assert_eq!(
        pc.ends(Exit::Usage, "no_terminal"),
        "this erases a stick, so it asks at a terminal, and there is none. No option skips the question"
    );
    pc.fx.terminal = true;
    pc.fx.yes = false;
    assert_eq!(
        pc.ends(Exit::Refused, "not_confirmed"),
        "ERASE wasn't typed. Nothing was erased"
    );
    let xz = Path::new("/x/a.img.xz");
    let text = "/x/a.img.xz is packed: unpack it with xz -d, or get the plain one with backotter-get image";
    let end = End(3, "packed_image", vec![text.into()]);
    assert_eq!(pc.write_file(xz), end);

    // Signed, but no image for this computer.
    for (name, what) in [
        ("backotter_0.4.0_amd64.deb", "of kind deb for linux, amd64"),
        (
            "backotter-live-freebsd-0.4.0-amd64.img",
            "of kind image for freebsd, amd64",
        ),
    ] {
        let p = pc.offer.image.with_file_name(name);
        let bytes = if what.contains("deb") {
            b"a package\n".to_vec()
        } else {
            image()
        };
        std::fs::write(&p, bytes).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let text = format!(
            "{name} is {what}, not a rescue image for this computer (linux, {})",
            arch()
        );
        let End(exit, code, said) = pc.write_file(&p);
        assert_eq!((exit, code), (3, "wrong_image"));
        assert_eq!(said.last(), Some(&text));
    }
}

/// The image is the file that was checked, whatever is at its path later; and
/// one changed in place is found.
#[test]
fn the_checked_image_is_written() {
    let mut pc = Pc::new(blank());
    let p = pc.offer.image.clone();
    pc.fx.at_confirm = Some(Box::new(move |_| {
        std::fs::remove_file(&p).unwrap();
        std::fs::write(&p, vec![9; 3 << 20]).unwrap();
    }));
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    assert!(is_written(&pc.fx));

    let mut pc = Pc::new(blank());
    let p = pc.offer.image.clone();
    pc.fx.at_confirm = Some(Box::new(move |_| {
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.write_all_at(b"x", 2 << 20).unwrap();
    }));
    let text = format!(
        "the image changed while it was read, or can't be read: it isn't the released file any more. {EMPTY}"
    );
    assert_eq!(pc.ends(Exit::Failed, "image_changed"), text);
    assert!(disk_bytes(&pc.fx)[..1 << 20].iter().all(|&b| b == 0));
}

fn saved_line(pc: &Pc) -> String {
    format!(
        " Its own files are saved in {}, and that run puts them back.",
        pc.saved().display()
    )
}

#[test]
fn a_write_that_fails_and_is_done_again() {
    let not_empty = "The stick may still hold what was on it before. Don't give it away as empty. Run the same command again, or use another stick.";
    for flash in [Flash::ReadOnly, Flash::Forgets] {
        let mut pc = Pc::new(used());
        pc.fx.flash = flash;
        let (code, start, tail) = match flash {
            Flash::ReadOnly => (
                "write_failed",
                "the stick couldn't be written near byte 0: ",
                not_empty,
            ),
            _ => (
                "compare_failed",
                "the stick doesn't give back what was written: other bytes came back. It is broken, or smaller than it says. Use another.",
                EMPTY,
            ),
        };
        // (A power cut then leaves the note, and the next run keeps the copy.)
        let noted = (flash == Flash::Forgets).then(|| noted_before_erasing(&pc));
        let text = pc.ends(Exit::Failed, code);
        let noted = noted.is_none_or(|noted| noted.join().unwrap());
        assert!(noted, "erased before that was noted");
        assert!(text.starts_with(start), "{text}");
        assert!(
            text.ends_with(&(tail.to_string() + &saved_line(&pc))),
            "{text}"
        );
        assert!(pc.saved().join("erased").exists());

        // The same again, on a stick that works.
        pc.fx.flash = Flash::Good;
        assert_eq!(pc.ends(Exit::Checked, ""), DONE);
        has_all_back(&pc.fx, STICK_B);
        assert!(!pc.saved().exists());
        let on = format!(
            "The files saved on 2027-01-15T08:00:00Z from a stick (Cruzer Blade, 18907136 bytes, serial AA0001) are put on this one. To stop that, answer no and move {} away.",
            pc.saved().display()
        );
        // The first wipe failed: that stick has its files yet, and they are saved anew.
        let on = match flash {
            Flash::ReadOnly => {
                "It is a BackOtter stick. Its settings and the records of 2 computers are saved first and put back."
            }
            _ => &on,
        };
        assert!(pc.question().contains(&on), "{:?}", pc.question());
    }
}

/// Watches sdb until its first byte is erased: whether `erased` was there then.
/// (Ends by itself when nothing erases it.)
fn noted_before_erasing(pc: &Pc) -> std::thread::JoinHandle<bool> {
    let (disk, note) = (disk(&pc.fx), pc.saved().join("erased"));
    std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut b = [7];
        while b != [0] && std::time::Instant::now() < end {
            disk.read_exact_at(&mut b, 0).unwrap();
        }
        note.exists()
    })
}

/// The first wipe failed on a stick whose `stick.json` is damaged: it can't be
/// told from another stick, and the words say how to use it all the same.
#[test]
fn a_damaged_stick_that_couldnt_be_erased() {
    let mut pc = Pc::new(used());
    pc.fx.put("sdb", STICK_JSON, b"{");
    pc.fx.flash = Flash::ReadOnly;
    pc.ends(Exit::Failed, "write_failed");
    pc.fx.flash = Flash::Good;
    let text = pc.ends(Exit::Refused, "other_saved");
    let clear = "or clear this one, which loses what is on it: wipefs -a /dev/sdb3 /dev/sdb. ";
    assert!(text.contains(clear), "{text}");
    pc.fx.drop_partitions("sdb");
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    has_all_back(&pc.fx, NEW_ID);
}

/// A signal: before anything is erased, and after.
#[test]
fn stopped() {
    let stopping = |fx: Fixture| {
        let mut pc = Pc::new(fx);
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        pc.stop = Some(stop);
        (pc, stop)
    };
    let nothing = "stopped. Nothing was erased";
    // Before the question, which isn't asked; at it; then with the disk taken.
    let (mut pc, stop) = stopping(used());
    let before = disk_bytes(&pc.fx);
    stop.store(true, Ordering::SeqCst);
    assert_eq!(pc.ends(Exit::Failed, "interrupted"), nothing);
    assert!(pc.fx.asked.is_empty());
    stop.store(false, Ordering::SeqCst);
    pc.fx.at_confirm = Some(Box::new(|_| stop.store(true, Ordering::SeqCst)));
    assert_eq!(pc.ends(Exit::Failed, "interrupted"), nothing);
    assert!(!pc.saved().exists());
    stop.store(false, Ordering::SeqCst);
    pc.fx.at_take = Some(Box::new(|_| stop.store(true, Ordering::SeqCst)));
    assert_eq!(pc.ends(Exit::Failed, "interrupted"), nothing);
    assert!(disk_bytes(&pc.fx) == before);
    assert!(!pc.saved().exists());
    stop.store(false, Ordering::SeqCst);
    pc.fx.remove("sdb", "backotter/.hidden");
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    assert!(!pc.fx.files("sdb").contains_key("backotter/.hidden"));
    assert_eq!(pc.fx.files("sdb").len(), own_files().len() - 1 + 2);

    // With nothing to save.
    let (mut pc, stop) = stopping(blank());
    let before = disk_bytes(&pc.fx);
    pc.fx.at_take = Some(Box::new(|_| stop.store(true, Ordering::SeqCst)));
    assert_eq!(pc.ends(Exit::Failed, "interrupted"), nothing);
    assert!(disk_bytes(&pc.fx) == before);
}

/// The files don't all go back: exit 5, the copy stays, and the next run puts
/// them back, wherever it was cut.
#[test]
fn putting_the_files_back_is_cut() {
    type Cut = fn(&mut Fixture);
    let cuts: [(&str, Cut); 6] = [
        ("its new partitions didn't show", |fx| {
            fx.reread_fails = Some("its new partitions didn't show".into());
        }),
        ("umount: target is busy", |fx| fx.unmount_fails = true),
        // A file that doesn't keep its bytes.
        ("came back as other bytes", |fx| {
            fx.after_unmount = Some(Box::new(|fx| {
                fx.put("sdb", "backotter/settings.json", b"?");
            }));
        }),
        ("No such file or directory (os error 2)", |fx| {
            fx.after_unmount = Some(Box::new(|fx| fx.remove("sdb", "backotter/reports")));
        }),
        ("backotter/stick.json: ", |fx| {
            fx.stick_json_fails = Some((StickJsonStep::New, std::io::ErrorKind::StorageFull));
        }),
        ("backotter/stick.json: ", |fx| {
            fx.stick_json_fails = Some((StickJsonStep::Rename, std::io::ErrorKind::Other));
        }),
    ];
    for (why, cut) in cuts {
        let mut pc = Pc::new(used());
        cut(&mut pc.fx);
        let text = pc.ends(Exit::Partial, "");
        let start = "The image is on the stick, but its earlier settings aren't back: ";
        let end = format!(
            ". They are saved in {}. Run the same command again.",
            pc.saved().display()
        );
        assert!(text.starts_with(start) && text.ends_with(&end), "{text}");
        assert!(text.contains(why), "{text}");
        assert!(is_written(&pc.fx));

        pc.fx.reread_fails = None;
        pc.fx.unmount_fails = false;
        pc.fx.stick_json_fails = None;
        assert_eq!(pc.ends(Exit::Checked, ""), DONE, "{why}");
        has_all_back(&pc.fx, STICK_B);
        assert!(!pc.saved().exists());
        let isnt = "What is in this stick's settings partition now isn't kept.";
        assert!(pc.question().contains(&isnt), "{:?}", pc.question());
    }

    // With no files of its own.
    let mut pc = Pc::new(blank());
    pc.fx.reread_fails = Some("WHY.".into());
    assert_eq!(
        pc.ends(Exit::Partial, ""),
        "The image is on the stick, and compared, but this computer doesn't see it as a BackOtter stick: WHY. Take it out, plug it in again, then run: bko-backup stick"
    );
}

/// Two sticks of one model with no serial: the second one's files are never
/// lost unsaid.
#[test]
fn another_stick_while_files_are_saved() {
    let mut pc = Pc::new(used());
    pc.fx.set_serial("sdb", "");
    pc.fx.flash = Flash::Forgets;
    pc.ends(Exit::Failed, "compare_failed");
    let copy = std::fs::read(pc.saved().join("about.json")).unwrap();

    let mut second = used();
    second.set_serial("sdb", "");
    second.set_stick_id("sdb", Some(NEW_ID));
    second.yes = true;
    pc.fx = second;
    let before = disk_bytes(&pc.fx);
    let text = format!(
        "the files of a stick (Cruzer Blade, 18907136 bytes, serial none) are still saved in {}, and /dev/sdb (Cruzer Blade, 0.0 GB) has other files of its own. To put the saved ones on a stick, use an empty one, or clear this one, which loses what is on it: wipefs -a /dev/sdb3 /dev/sdb. If you don't need them, move that folder away",
        pc.saved().display()
    );
    assert_eq!(pc.ends(Exit::Refused, "other_saved"), text);
    assert!(disk_bytes(&pc.fx) == before && pc.fx.asked.is_empty());
    // Its `stick.json` damaged, it isn't fresh, and is refused too.
    pc.fx.put("sdb", STICK_JSON, b"{");
    pc.ends(Exit::Refused, "other_saved");
    assert_eq!(std::fs::read(pc.saved().join("about.json")).unwrap(), copy);

    // An empty one gets them.
    pc.fx = blank();
    pc.fx.yes = true;
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    has_all_back(&pc.fx, STICK_B);

    // A copy whose stick has all back already is no copy.
    let state = pc.paths.state.clone();
    let left = state.join("stick-saved");
    let mode = |p: &Path, m| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    };
    std::fs::create_dir_all(left.join("files/backotter")).unwrap();
    mode(&left, 0o700);
    for (name, b) in [("about.json", &copy[..]), ("erased", b"")] {
        std::fs::write(left.join(name), b).unwrap();
        mode(&left.join(name), 0o600);
    }
    std::fs::write(left.join("files/backotter/settings.json"), "old").unwrap();
    assert_eq!(pc.ends(Exit::Checked, ""), DONE);
    has_all_back(&pc.fx, STICK_B);
}

#[test]
fn a_saved_copy_that_cant_be_used() {
    let mut pc = Pc::new(used());
    pc.fx.flash = Flash::Forgets;
    pc.ends(Exit::Failed, "compare_failed");
    std::fs::write(pc.saved().join("about.json"), "{").unwrap();
    pc.fx.flash = Flash::Good;
    let text = pc.ends(Exit::Usage, "bad_state");
    let end = format!(
        "about.json can't be used. The files of a stick that was erased are saved in {}: move that folder away, then run this again",
        pc.saved().display()
    );
    assert!(text.ends_with(&end), "{text}");
    assert!(pc.saved().join("files/backotter/settings.json").exists());
}

/// Set up, but its record can't be written: the stick is good all the same.
#[test]
fn this_computers_record_fails() {
    let mut pc = Pc::new(blank());
    pc.set_up();
    assert_eq!(
        pc.ends(Exit::Partial, ""),
        "The stick starts a computer, but this computer's record isn't on it: no programs here. Then run: bko-backup stick"
    );
    assert!(is_written(&pc.fx));
}

/// A backup drive of another computer, this one never set up.
#[test]
fn anothers_backup_drive() {
    let store = [dir("backotter", vec![file("store.json", "{}")])];
    let mut pc = Pc::new(Fixture::with_fat("sdb", "DRIVE", &store));
    let before = disk_bytes(&pc.fx);
    let text = format!(
        "{SDB} holds backups (/dev/sdb1), or may hold some: this command never erases them. Use another stick"
    );
    assert_eq!(pc.ends(Exit::Refused, "has_backups"), text);
    assert!(disk_bytes(&pc.fx) == before && pc.fx.asked.is_empty());
}
