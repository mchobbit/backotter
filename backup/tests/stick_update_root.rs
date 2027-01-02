//! As root only (a plain `main`, as `stick_image_root`), on a machine with
//! losetup, mkfs.btrfs and btrfs in its Linux: what `bko-backup stick update`
//! asks of Linux, on a loop device with partitions of its own (a sparse file in
//! a tmpfs).  A partition 3 in a file is mounted and filled, and no loop device
//! is left; the backups are mounted read-only, by their partition and, when the
//! first table is damaged, by their place on the disk; and the writes past the
//! cache leave every byte of them as it was.  No other device is opened to be
//! written.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::ns;
    use bko_backup::stick::Media;
    use bko_backup::stick::carry::{Checked, Plan, carry_out};
    use bko_backup::stick::find::{Disk, disks};
    use bko_backup::stick::fixture::small_fat;
    use bko_backup::stick::gpt::sample::{part, put, table};
    use bko_backup::stick::gpt::{BACKUPS_NAME, Table, both};
    use bko_backup::stick::live::Live;
    use bko_backup::stick::raw::Raw as _;
    use bko_holt::bytes::MemSource;
    use bko_holt::fatfs::Volume;
    use bko_holt::fatfs::testimg::{dir, file};
    use std::os::unix::fs::FileExt as _;
    use std::path::Path;
    use std::process::Command;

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
            println!("stick_update_root: not root, skipped");
            return;
        }
        let tools = [
            "losetup",
            "blockdev",
            "mount",
            "umount",
            "nsenter",
            "mkfs.btrfs",
        ];
        if !tools.iter().all(|t| bko_backup::tool::which(t).is_some()) {
            println!("stick_update_root: not all of {tools:?} here, skipped");
            return;
        }
        if !Live::default().btrfs() {
            println!("stick_update_root: this Linux has no btrfs, skipped");
            return;
        }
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
            "size=600m",
            "tmpfs",
            "/run/bko-backup/t",
        ]);
        config_in_a_file(folder);

        // Partition 4: a btrfs with a file in it.
        let p4 = folder.join("p4");
        let size = (P4.1 + 1 - P4.0) * 512;
        std::fs::File::create(&p4).unwrap().set_len(size).unwrap();
        let p4 = p4.to_str().unwrap();
        sh(&["mkfs.btrfs", "-q", "-L", BACKUPS_NAME, p4]);
        let at = folder.join("at");
        std::fs::create_dir(&at).unwrap();
        let at = at.to_str().unwrap();
        sh(&["mount", "-o", "loop", p4, at]);
        std::fs::write(Path::new(at).join("backup"), "kept").unwrap();
        sh(&["umount", at]);
        let mut disk = vec![0; usize::try_from(SECTORS * 512).unwrap()];
        put(&mut disk, &old_table());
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
        written(&dev, folder, &disk);
        println!("stick_update_root-child: ok");
    }

    fn loops() -> usize {
        sh(&["losetup", "-a"]).lines().count()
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
        check("no loop device is left", loops() == before);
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
        check("no loop device is left of it", loops() == before);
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

    /// An update's writes on the disk, which held OLD.
    fn written(dev: &Dev, folder: &Path, old: &[u8]) {
        let new = table(
            0x77,
            5000,
            &[
                part(0x11, "ISO", 64, 1999),
                part(0x12, "EFI", 2000, 2999),
                part(0x13, "config", 3000, 3599),
            ],
        );
        let image: Vec<u8> = (0..5000u32 * 128).flat_map(u32::to_le_bytes).collect();
        let checked = |name: &str, b: &[u8]| {
            let p = folder.join(name);
            std::fs::write(&p, b).unwrap();
            Checked::new(std::fs::File::open(p).unwrap(), None)
                .unwrap()
                .0
        };
        let (rescue, settings) = (checked("image", &image), checked("p3", &vec![3; 600 * 512]));
        let plan = Plan::new(
            SECTORS,
            &old_table(),
            &new,
            &[[9; 16]; 3],
            image[..512].into(),
        );
        let plan = plan.unwrap();

        let mut m = Live::default();
        let d = dev.disk(&m);
        let mut taken = m.take(&d).unwrap();
        taken.by_sectors().unwrap();
        check("its size", taken.size() == SECTORS * 512);
        let put = carry_out(
            &mut taken,
            &plan,
            &rescue,
            &settings,
            1 << 20,
            None,
            &mut |_| (),
        );
        check("the rescue system is written and compared", put == Ok(()));
        taken.written();
        m.reread(&d, true).unwrap();
        let now = std::fs::read(&dev.0).unwrap();
        let range = |first: u64, last: u64| {
            usize::try_from(first * 512).unwrap()..usize::try_from((last + 1) * 512).unwrap()
        };
        check(
            "it is there",
            now[range(64, 2999)] == image[range(64, 2999)],
        );
        check(
            "with its settings",
            now[range(3000, 3599)] == vec![3; 600 * 512],
        );
        check(
            "every byte of the backups is as it was",
            now[range(3600, P4.1)] == old[range(3600, P4.1)],
        );
        let tables = both(&MemSource(now));
        check("both tables", plan.is_open(&tables, &image[..512]));
        let d = dev.disk(&m);
        check("its new partitions show", d.parts.len() == 4);
        open(&mut m, &d, "after it");
        drop(taken);

        // The first table damaged: Linux shows no partition, and the backups open.
        let f = std::fs::File::options().write(true).open(&dev.0).unwrap();
        f.write_all_at(&[0xff; 512], 512).unwrap();
        f.sync_all().unwrap();
        drop(f);
        let _ = m.reread(&d, false);
        let d = dev.disk(&m);
        open(&mut m, &d, "with the first table damaged");
    }
}
