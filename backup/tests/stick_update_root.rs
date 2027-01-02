//! As root only (a plain `main`, as `stick_image_root`), on a machine with
//! losetup, mkfs.btrfs and btrfs in its Linux: what `bko-backup stick update`
//! asks of Linux, on a loop device with partitions of its own (a sparse file in
//! a tmpfs).  A partition 3 in a file is mounted and filled, and no loop device
//! is left; the backups are mounted read-only, by their partition and, when the
//! first table is damaged, by their place on the disk; and the whole command
//! (`renew`) leaves every byte of them as it was.  No other device is opened to
//! be written.
//!
//! The command gets the machine's own `Media`, `Live`, but for what a person
//! types, and for sysfs, which has the loop device as a stick on USB.
//! rustic-bko is a shell script.
//!
//! Not as root it tests nothing, and says so; as root it fails when something
//! that it needs is missing.

#[cfg(target_os = "linux")]
#[allow(dead_code, reason = "only its `arch` is used here")]
#[path = "data/release/offer.rs"]
mod offer;
#[cfg(target_os = "linux")]
#[macro_use]
#[path = "data/update.rs"]
mod update;

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::offer::arch;
    use crate::update::{
        ADA, IMAGE, NEW, PASSWORD, RUSTIC, at, computer, image_for, lay, old_config, protected,
        system, whose_backups,
    };
    use bko_backup::exit::{Exit, Stop};
    use bko_backup::ns;
    use bko_backup::run::bundle::Programs;
    use bko_backup::run::report::Report;
    use bko_backup::run::{Host, Paths, Start};
    use bko_backup::setup::ask::Pw;
    use bko_backup::stick::Media;
    use bko_backup::stick::find::{Disk, disks};
    use bko_backup::stick::fixture::{STICK_B, small_fat};
    use bko_backup::stick::gpt::sample::{part, put, table};
    use bko_backup::stick::gpt::{BACKUPS_NAME, Table, both};
    use bko_backup::stick::live::Live;
    use bko_backup::stick::raw::{Raw, Taken};
    use bko_backup::stick::renew::{Ask, renew};
    use bko_holt::bytes::{MemSource, sha256_hex};
    use bko_holt::fatfs::Volume;
    use bko_holt::fatfs::testimg::{dir, file};
    use bko_holt::sys::Sys;
    use bko_holt::testutil::Tree;
    use std::os::unix::fs::{FileExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    const CHILD: &str = "BKO_BACKUP_STICK_TEST_CHILD";
    /// 200 MiB, partition 4 from 8 MiB up to the last table.
    const SECTORS: u64 = 409_600;
    const P4: (u64, u64) = (16384, SECTORS - 64);

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            let line = "*".repeat(72);
            eprintln!(
                "{line}\nstick_update_root: NOT RUN, so NOTHING was tested here: it needs root.\nRun it as root in a test guest (testvm/stick-update-check.py, case root).\n{line}"
            );
            println!("stick_update_root: skipped, nothing was tested: not root");
            return;
        }
        // As root it was meant to run: what is missing is a failure.
        for tool in [
            "losetup",
            "blockdev",
            "mount",
            "umount",
            "nsenter",
            "mkfs.btrfs",
        ] {
            let there = bko_backup::tool::which(tool).is_some();
            assert!(there, "NOTHING was tested: {tool} isn't installed");
        }
        let btrfs = Live::default().btrfs();
        assert!(btrfs, "NOTHING was tested: this Linux has no btrfs");
        let mut child = Command::new(std::env::current_exe().unwrap());
        let out = child.env(CHILD, "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("stick_update_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        print!("{text}");
        let checks = text.matches("check: ").count();
        println!("stick_update_root: ok ({checks} checks)");
    }

    fn run(args: &[&str]) -> std::process::Output {
        let tool = bko_backup::tool::which(args[0]).unwrap();
        Command::new(tool).args(&args[1..]).output().unwrap()
    }

    fn sh(args: &[&str]) -> String {
        let out = run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn check(what: &str, ok: bool) {
        assert!(ok, "{what}");
        println!("check: {what}");
    }

    /// The loop device, gone however the child ends.
    struct Dev(String);

    impl Drop for Dev {
        fn drop(&mut self) {
            let _ = run(&["losetup", "-d", &self.0]);
        }
    }

    impl Dev {
        fn disk(&self, m: &Live) -> Disk {
            let name = self.0.strip_prefix("/dev/").unwrap();
            let mut all = disks(m.sys(), Some(name));
            all.retain(|d| d.name == name);
            all.remove(0)
        }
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

    fn child() {
        let _ns = ns::enter().unwrap();
        let folder = Path::new("/run/bko-backup/t");
        std::fs::create_dir_all(folder).unwrap();
        sh(&[
            "mount",
            "-t",
            "tmpfs",
            "-o",
            "size=900m,mode=700",
            "tmpfs",
            "/run/bko-backup/t",
        ]);
        config_in_a_file(folder);

        // Partition 4: a btrfs with a computer's backups.
        let p4 = folder.join("p4");
        let size = (P4.1 + 1 - P4.0) * 512;
        std::fs::File::create(&p4).unwrap().set_len(size).unwrap();
        let p4 = p4.to_str().unwrap();
        sh(&["mkfs.btrfs", "-q", "-L", BACKUPS_NAME, p4]);
        let at = folder.join("at");
        std::fs::create_dir(&at).unwrap();
        let at = at.to_str().unwrap();
        sh(&["mount", "-o", "loop", p4, at]);
        let top = Path::new(at);
        std::fs::write(top.join("backup"), "kept").unwrap();
        std::fs::write(top.join("backotter-backup.json"), whose_backups()).unwrap();
        for (name, text) in computer("ada", PASSWORD, 2) {
            let p = top.join(ADA).join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        sh(&["umount", at]);
        let mut disk = vec![0; usize::try_from(SECTORS * 512).unwrap()];
        lay(&mut disk, 64, &system("2026-12-17", "linux", arch(), 500));
        lay(&mut disk, 2000, &old_config(Some(STICK_B)));
        put(&mut disk, &old_table());
        protected(&mut disk);
        let start = usize::try_from(P4.0 * 512).unwrap();
        let b = std::fs::read(p4).unwrap();
        disk[start..start + b.len()].copy_from_slice(&b);
        // (Two with one UUID would confuse btrfs.)
        std::fs::remove_file(p4).unwrap();
        let backing = folder.join("disk");
        std::fs::write(&backing, &disk).unwrap();
        let dev = sh(&["losetup", "-f", "--show", "-P", backing.to_str().unwrap()]);
        assert!(dev.starts_with("/dev/loop"), "{dev}");
        let dev = Dev(dev);
        backups(&dev);
        whole(&dev, folder, &disk);
        println!("stick_update_root-child: ok");
    }

    fn loops() -> usize {
        sh(&["losetup", "-a"]).lines().count()
    }

    /// Whether only BEFORE loop devices are left.  One goes when its last user
    /// closes it, and udev may still look at it after the unmount.
    fn loops_gone(before: usize) -> bool {
        let end = Instant::now() + Duration::from_secs(20);
        while loops() != before {
            if Instant::now() > end {
                eprintln!("{}", sh(&["losetup", "-a"]));
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    fn config_in_a_file(folder: &Path) {
        let before = loops();
        let image = folder.join("p3.img");
        let own = dir("backotter", vec![file("stick.json", "{}")]);
        std::fs::write(&image, small_fat(600, 7, "BACKOTTER", &[own])).unwrap();
        let mut m = Live::default();
        let at = m.mount_file(&image).unwrap();
        std::fs::create_dir(at.join("backotter/reports")).unwrap();
        std::fs::write(at.join("backotter/reports/Long name.txt"), "r").unwrap();
        m.unmount().unwrap();
        let b = MemSource(std::fs::read(&image).unwrap());
        let vol = Volume::open(&b).unwrap();
        let e = vol
            .find("backotter/reports/Long name.txt")
            .unwrap()
            .unwrap();
        check(
            "a file is put into a partition 3 that is a file",
            vol.read_file(&e, 100).unwrap() == b"r",
        );
        check("no loop device is left", loops_gone(before));
    }

    /// The backups mounted as the command does.
    fn open(m: &mut Live, d: &Disk, what: &str) {
        let before = loops();
        let top = m
            .mount_backups(d, P4.0 * 512, (P4.1 + 1 - P4.0) * 512)
            .unwrap();
        let text = std::fs::read(top.join("backup")).unwrap();
        check(&format!("the backups open {what}"), text == b"kept");
        let wrote = std::fs::write(top.join("x"), "x");
        check("and nothing can be written there", wrote.is_err());
        m.unmount_backups().unwrap();
        check("no loop device is left of it", loops_gone(before));
    }

    fn backups(dev: &Dev) {
        let mut m = Live::default();
        let d = dev.disk(&m);
        check("the loop device has its partitions", d.parts.len() == 4);
        open(&mut m, &d, "by their partition");
        let mut none = d;
        none.parts.clear();
        open(&mut m, &none, "by their place on the disk");
    }

    /// The machine's own `Media`, whose sysfs has the loop device as a stick on
    /// USB with the serial number LOOP0001, and a person who types.
    struct Seat {
        live: Live,
        name: String,
        tree: Tree,
        sys: Sys,
        asked: Vec<String>,
        past_cache: std::cell::Cell<bool>,
    }

    impl Seat {
        fn new(dev: &Dev) -> Self {
            let tree = Tree::new("bko-backup-stick-update-root");
            tree.symlink(&dev.0, &dev.0);
            let seat = Seat {
                live: Live::default(),
                name: dev.0.strip_prefix("/dev/").unwrap().into(),
                sys: Sys::sysroot(tree.root(), true),
                tree,
                asked: Vec::new(),
                past_cache: std::cell::Cell::new(false),
            };
            seat.show();
            seat
        }

        /// What sysfs and the mount tables have now, put in its tree.
        fn show(&self) {
            let base = format!("/sys/block/{}", self.name);
            let copy = |p: &str| {
                if let Ok(text) = std::fs::read_to_string(p) {
                    self.tree.file(p, text);
                }
            };
            // (Only files of its own are below it.)
            let _ = std::fs::remove_dir_all(self.tree.p(&base));
            for name in [
                "dev",
                "size",
                "removable",
                "ro",
                "diskseq",
                "queue/logical_block_size",
            ] {
                copy(&format!("{base}/{name}"));
            }
            for e in std::fs::read_dir(&base).unwrap() {
                let at = e.unwrap().path();
                if at.join("partition").exists() {
                    let at = at.to_str().unwrap();
                    for name in ["dev", "partition", "size"] {
                        copy(&format!("{at}/{name}"));
                    }
                    self.tree.dir(&format!("{at}/holders"));
                }
            }
            for p in ["/proc/self/mountinfo", "/proc/1/mountinfo", "/proc/swaps"] {
                copy(p);
            }
            let devno = std::fs::read_to_string(format!("{base}/dev")).unwrap();
            self.tree
                .dir(&format!("{base}/holders"))
                .file(&format!("{base}/device/model"), "Loop\n")
                .file(
                    &format!("/run/udev/data/b{}", devno.trim()),
                    "E:ID_BUS=usb\nE:ID_SERIAL_SHORT=LOOP0001\n",
                );
        }
    }

    impl Media for Seat {
        fn sys(&self) -> &Sys {
            &self.sys
        }
        fn marker(&mut self, _: &str) -> Result<Option<String>, String> {
            unreachable!()
        }
        fn mount(&mut self, _: &str, _: bool) -> Result<PathBuf, String> {
            unreachable!()
        }
        fn fsck(&mut self, _: &str, _: bool) -> Result<i32, String> {
            unreachable!()
        }
        fn mkfs(&mut self, _: &str, _: &str, _: &str) -> Result<(), String> {
            unreachable!()
        }
        fn unmount(&mut self) -> Result<(), String> {
            self.live.unmount()
        }
        fn free(&self, at: &Path) -> Option<u64> {
            self.live.free(at)
        }
        fn confirm(&mut self, prompt: &str, _: &str) -> bool {
            self.asked.push(prompt.into());
            true
        }
        fn at_terminal(&self) -> bool {
            true
        }
        fn password(&mut self, _: &str) -> Result<Option<Pw>, String> {
            Pw::new(PASSWORD.into()).map(Some)
        }
        fn take(&mut self, d: &Disk) -> Result<Taken, String> {
            self.live.take(d)
        }
        fn reread(&mut self, d: &Disk, parts: bool) -> Result<(), String> {
            let done = self.live.reread(d, parts);
            self.show();
            done
        }
        fn writer<'a>(&self, t: &'a mut Taken) -> Box<dyn Raw + 'a> {
            self.past_cache.set(t.is_by_sectors());
            self.live.writer(t)
        }
        fn mount_file(&mut self, file: &Path) -> Result<PathBuf, String> {
            self.live.mount_file(file)
        }
        fn btrfs(&mut self) -> bool {
            self.live.btrfs()
        }
        fn mount_backups(&mut self, d: &Disk, start: u64, bytes: u64) -> Result<PathBuf, String> {
            self.live.mount_backups(d, start, bytes)
        }
        fn unmount_backups(&mut self) -> Result<(), String> {
            self.live.unmount_backups()
        }
        fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String> {
            self.live.claim(dev, devno)
        }
        fn new_uuid(&mut self) -> Result<String, String> {
            self.live.new_uuid()
        }
    }

    struct Pc {
        seat: Seat,
        paths: Paths,
        exe: PathBuf,
    }

    impl Host for Pc {
        fn paths(&self) -> &Paths {
            &self.paths
        }
        fn start(&mut self, _: Start, _: &mut dyn FnMut(&str)) -> Result<(), Stop> {
            Ok(())
        }
        fn open_bundle(&mut self, _: &mut dyn FnMut(&str)) -> Result<Programs, Stop> {
            Ok(Programs {
                holt: self.exe.as_path().into(),
                rustic: self.exe.as_path().into(),
                backup: None,
                dir: self.exe.parent().unwrap().into(),
            })
        }
        fn stop_flag(&self) -> Option<&'static AtomicBool> {
            None
        }
        fn now(&self) -> i64 {
            1_800_000_000
        }
        fn stick_media(&mut self) -> Option<&mut dyn Media> {
            Some(&mut self.seat)
        }
        fn hold_awake(&mut self, _: &mut dyn FnMut(&str)) {}
        not_asked!();
    }

    /// The whole command on the stick, which is the file `disk` in FOLDER and
    /// held OLD; then once more with its first table damaged.
    fn whole(dev: &Dev, folder: &Path, old: &[u8]) {
        let place = |name: &str| folder.join(name);
        let new = image_for("2027-01-02", "linux", arch());
        assert_eq!(new.len(), at(IMAGE));
        std::fs::write(place("new.img"), &new).unwrap();
        let exe = place("rustic-bko");
        std::fs::write(&exe, RUSTIC).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir(place("work")).unwrap();
        std::fs::set_permissions(place("work"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut pc = Pc {
            seat: Seat::new(dev),
            paths: Paths {
                state: place("state"),
                logs: place("logs"),
                bundle: place("bundle"),
                cache: place("cache"),
                work: place("work"),
                pin: place("pin"),
                hooks_pending: place("hooks-pending"),
            },
            exe,
        };
        let ask = Ask {
            serial: Some("LOOP0001".into()),
            image: Some(place("new.img")),
            manifest: None,
            sha256: Some(sha256_hex(&new)),
        };
        let before = loops();
        for what in ["the whole command", "with the first table damaged"] {
            let log = place("run.log");
            let mut rep = Report::default();
            rep.log_to(std::fs::File::create(&log).unwrap(), PathBuf::new());
            let done = renew(&mut pc, &|| unreachable!(), &ask, &mut rep);
            let said = std::fs::read_to_string(log).unwrap();
            check(
                &format!("{what}: exit 0 ({said}{done:?})"),
                done == Ok(Exit::Checked),
            );
            let proven = "ada: proven. Its 2 backups opened with the password.";
            check("its backups are proven", said.contains(proven));
            check("the writes went past the cache", pc.seat.past_cache.get());
            check("no loop device is left of it", loops_gone(before));
            let copies = std::fs::read_dir(place("state/stick-update")).unwrap();
            check("no saved copy is left", copies.count() == 0);
            is_updated(&std::fs::read(place("disk")).unwrap(), old, &new);
            let mut m = Live::default();
            let d = dev.disk(&m);
            check("its new partitions show", d.parts.len() == 4);
            open(&mut m, &d, "after it");

            // Linux shows no partition then, and the backups open.
            let f = std::fs::File::options().write(true).open(&dev.0).unwrap();
            f.write_all_at(&[0xff; 512], 512).unwrap();
            f.sync_all().unwrap();
            drop(f);
            let _ = m.reread(&d, false);
            let d = dev.disk(&m);
            open(&mut m, &d, "with the first table damaged");
            pc.seat.show();
        }
    }

    /// NOW is the disk OLD with the rescue system NEW.
    fn is_updated(now: &[u8], old: &[u8], new: &[u8]) {
        let range = |first: u64, last: u64| at(first)..at(last + 1);
        let same = now[range(NEW[2].1 + 1, P4.1)] == old[range(NEW[2].1 + 1, P4.1)];
        check("every byte of the backups is as it was", same);
        check("its boot sector", now[..512] == new[..512]);
        let system = range(NEW[0].0, NEW[1].1);
        check(
            "the rescue system is there",
            now[system.clone()] == new[system],
        );
        let tables = both(&MemSource(now.to_vec()));
        let (start, end) = (tables.start.unwrap(), tables.end.unwrap());
        check("both tables are good and alike", start == end);
        check(
            "the backups' entry is as it was",
            start.part(4) == old_table().part(4),
        );
        let p3 = MemSource(now[range(NEW[2].0, NEW[2].1)].to_vec());
        let vol = Volume::open(&p3).unwrap();
        let read = |p: &str| {
            vol.read_file(&vol.find(p).unwrap().unwrap(), 1 << 20)
                .unwrap()
        };
        let key = read("backotter/ssh_host_ed25519_key");
        check("its settings are kept", key == b"a key");
        let id = String::from_utf8(read("backotter/stick.json")).unwrap();
        check("and its ID", id.contains(STICK_B));
        let holt = read("backotter/bin/bko-holt");
        check("with the image's programs", holt == b"new holt");
    }
}
