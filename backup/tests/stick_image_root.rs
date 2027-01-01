//! As root only (a plain `main`, as `drive_root`), on a machine with losetup,
//! nsenter and blockdev: what `bko-backup stick write` asks of Linux
//! (stick/live.rs), on a loop device with partitions of its own (a sparse file
//! in a tmpfs).  A disk is taken only while nothing has it, in any namespace;
//! while it is taken nothing mounts it; the image is put on it by `put_image`;
//! its table is read again once it is let go; and a mount is taken away in both
//! namespaces.  No other device is opened to be written.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::ns;
    use bko_backup::stick::Media;
    use bko_backup::stick::find::{Disk, disks};
    use bko_backup::stick::live::Live;
    use bko_backup::stick::raw::{Raw, put_image};
    use bko_holt::fatfs::testimg::{fat16, file};
    use std::path::Path;
    use std::process::Command;

    const CHILD: &str = "BKO_BACKUP_STICK_TEST_CHILD";
    const MIB: usize = 1 << 20;

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("stick_image_root: not root, skipped");
            return;
        }
        let tools = ["losetup", "blockdev", "mount", "umount", "nsenter"];
        if !tools.iter().all(|t| bko_backup::tool::which(t).is_some()) {
            println!("stick_image_root: not all of {tools:?} here, skipped");
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap());
        let out = child.env(CHILD, "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("stick_image_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        print!("{text}");
        let checks = text.matches("check: ").count();
        println!("stick_image_root: ok ({checks} checks)");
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

    /// `take`'s refusal of D.
    fn refused(m: &mut Live, d: &Disk, what: &str, want: &str) {
        assert_eq!(m.take(d).err().as_deref(), Some(want), "{what}");
        println!("check: {what}");
    }

    fn check(what: &str, ok: bool) {
        assert!(ok, "{what}");
        println!("check: {what}");
    }

    /// The loop device, gone however the child ends, and what is mounted of it
    /// in the system's namespace.
    struct Dev {
        dev: String,
        theirs: String,
    }

    impl Drop for Dev {
        fn drop(&mut self) {
            let _ = run(&[
                "nsenter",
                "-t",
                "1",
                "-m",
                "--",
                "umount",
                "--",
                &self.theirs,
            ]);
            let _ = run(&["losetup", "-d", &self.dev]);
            let _ = std::fs::remove_dir(&self.theirs);
        }
    }

    impl Dev {
        /// The disk as the command's own search sees it.
        fn disk(&self, m: &Live) -> Disk {
            let name = self.dev.strip_prefix("/dev/").unwrap();
            let mut all = disks(m.sys(), Some(name));
            all.retain(|d| d.name == name);
            all.remove(0)
        }

        fn p1(&self) -> String {
            format!("{}p1", self.dev)
        }
    }

    /// A disk of 24 MiB with one FAT partition named LABEL.
    fn a_disk(label: &str) -> Vec<u8> {
        let fat = fat16(16384, 7, label, &[file("a.txt", "x")]);
        let mut b = vec![0; 24 * MIB];
        b[MIB..MIB + fat.len()].copy_from_slice(&fat);
        // An MBR: one partition, from 1 MiB.
        b[446 + 4] = 0x0e;
        b[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        b[446 + 12..446 + 16].copy_from_slice(&16384u32.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        b
    }

    fn child() {
        // The system's own table is needed too: a mount there.
        let theirs = format!("/run/bko-stick-test-{}", std::process::id());
        std::fs::create_dir(&theirs).unwrap();
        let _ns = ns::enter().unwrap();
        let folder = Path::new("/run/bko-backup/t");
        std::fs::create_dir_all(folder).unwrap();
        sh(&["mount", "-t", "tmpfs", "tmpfs", "/run/bko-backup/t"]);
        let backing = folder.join("disk");
        std::fs::write(&backing, a_disk("OLD")).unwrap();
        let dev = sh(&["losetup", "-f", "--show", "-P", backing.to_str().unwrap()]);
        assert!(dev.starts_with("/dev/loop"), "{dev}");
        let dev = Dev { dev, theirs };
        checks(&dev, folder);
        println!("stick_image_root-child: ok");
    }

    fn checks(dev: &Dev, folder: &Path) {
        let mut m = Live::default();
        let mut d = dev.disk(&m);
        check("the loop device has its partition", d.parts.len() == 1);
        check("it is found free", d.in_use.is_empty());

        // Mounted in this namespace, then in the system's alone: not taken.
        let busy =
            "is in use: mounted or held, maybe by the desktop or another program's namespace";
        let ours = folder.join("ours");
        std::fs::create_dir(&ours).unwrap();
        let ours = ours.to_str().unwrap();
        let p1 = dev.p1();
        sh(&["mount", "-o", "ro", &p1, ours]);
        refused(&mut m, &d, "not taken while mounted here", busy);
        sh(&["umount", ours]);
        let in_init = [
            "nsenter",
            "-t",
            "1",
            "-m",
            "--",
            "mount",
            "-o",
            "ro",
            &p1,
            &dev.theirs,
        ];
        sh(&in_init);
        d = dev.disk(&m);
        check(
            "the system's mount is found",
            d.mounted == [dev.theirs.as_str()],
        );
        refused(
            &mut m,
            &d,
            "not taken while mounted in the system's namespace",
            busy,
        );
        m.unmount_for_all(&dev.theirs).unwrap();
        d = dev.disk(&m);
        check("that mount is taken away", d.mounted.is_empty());
        check(
            "one that isn't there is no error",
            m.unmount_for_all(&dev.theirs) == Ok(()),
        );

        // Another program's lock is waited for, then told.
        let lock = std::fs::File::open(&dev.dev).unwrap();
        lock.lock().unwrap();
        let start = std::time::Instant::now();
        refused(
            &mut m,
            &d,
            "not taken while another has its lock",
            "is locked by another program",
        );
        check("the lock was waited for", start.elapsed().as_secs() >= 9);
        drop(lock);

        // Another size, another number.
        let mut other = d.clone();
        other.bytes += 512;
        let want = format!("is {} bytes now, and was {}", d.bytes, other.bytes);
        refused(&mut m, &other, "not taken with another size", &want);
        other = d.clone();
        other.devno = "8:0".into();
        check("not taken with another number", m.take(&other).is_err());

        written(dev, &mut m, &d, ours, &in_init);
    }

    /// The free disk D taken, written and read again.  OURS: a folder to mount
    /// on here; `IN_INIT`: the command that mounts it in the system's namespace.
    fn written(dev: &Dev, m: &mut Live, d: &Disk, ours: &str, in_init: &[&str]) {
        let p1 = dev.p1();
        // Taken: nobody mounts it.
        let mut taken = m.take(d).unwrap();
        check("its size", taken.size() == d.bytes);
        let seq = format!("/sys/block/{}/diskseq", d.name);
        check(
            "another card would be noticed, where the kernel tells",
            taken.sees_a_swap() == Path::new(&seq).exists(),
        );
        refused(m, d, "not taken twice", "is locked by another program");
        check(
            "no mount while it is taken",
            !run(&["mount", "-o", "ro", &p1, ours]).status.success(),
        );
        check(
            "no mount in the system's namespace",
            !run(in_init).status.success(),
        );

        // An image with a table of its own, and compared past the cache.
        let image = a_disk("NEW");
        let image = &image[..20 * MIB];
        let sum = bko_holt::bytes::sha256_hex(image);
        let mut said = Vec::new();
        let put = put_image(
            &mut taken,
            &mut &image[..],
            image.len() as u64,
            &sum,
            None,
            &mut |l| said.push(l.to_string()),
        );
        check("the image is put on it", put == Ok(()));
        check(
            "and compared",
            said.last().map(String::as_str) == Some("comparing: 100%"),
        );
        check(
            "the disk holds it",
            std::fs::read(&dev.dev).unwrap().starts_with(image),
        );

        // Let go but for the lock: its table is read again, and it mounts.
        taken.written();
        m.reread(d, true).unwrap();
        check("its new partition shows", dev.disk(m).parts.len() == 1);
        let marker = m.marker(&p1);
        check("it has no marker", !matches!(marker, Ok(Some(_))));
        sh(&["mount", "-o", "ro", &p1, ours]);
        check(
            "its partition mounts",
            Path::new(ours).join("a.txt").exists(),
        );
        sh(&["umount", ours]);
        drop(taken);

        // A stopped write: nothing on it, and no partition any more.
        let stop = std::sync::atomic::AtomicBool::new(true);
        let mut taken = m.take(d).unwrap();
        let failed = put_image(
            &mut taken,
            &mut &image[..],
            image.len() as u64,
            &sum,
            Some(&stop),
            &mut |_| (),
        );
        check("a stop leaves it empty", failed.unwrap_err().empty);
        taken.written();
        m.reread(d, false).unwrap();
        check("its partition is gone", dev.disk(m).parts.is_empty());
        check(
            "none is waited for in vain without a word",
            m.reread(d, true) == Err("its new partitions didn't show".into()),
        );
        drop(taken);
    }
}
