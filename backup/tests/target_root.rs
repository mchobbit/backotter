//! As root only (a plain `main`, as `drive_root`), on a machine with losetup
//! and mkfs.ext4: two bko-backups that mount one drive, each in a namespace
//! of its own, so neither sees the other's mount (`run/live.rs`
//! `mount_target`).  The drive is a loop device over a file in a temporary
//! folder; each child finds it by its UUID in a `/dev/disk` of its own.  Of
//! ext4, and of XFS, FAT and exFAT where their mkfs is there: with a run's
//! mount there, `status` gets one it can't write through, and the run goes on
//! writing; with `status`'s there, a run waits for its end; and (ext4 alone,
//! as it takes half a minute) a run is put off when it doesn't end.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::run::live::{System, TARGET_DIR};
    use bko_backup::run::{Host, Start};
    use bko_backup::tool::which;
    use bko_holt::testutil::TempDir;
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::path::Path;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::time::{Duration, Instant};

    /// The drive's node for a child, which mounts it `dry` or not.
    const CHILD: &str = "BKO_BACKUP_TARGET_TEST_CHILD";
    const UUID: &str = "U";

    pub(super) fn main() {
        if let Ok(node) = std::env::var(CHILD) {
            return child(&node, std::env::args().nth(1).as_deref() == Some("dry"));
        }
        if bko_holt::sys::euid() != 0 {
            println!("target_root: not root, skipped");
            return;
        }
        if !["losetup", "mount", "mkfs.ext4"]
            .iter()
            .all(|t| which(t).is_some())
        {
            println!("target_root: no losetup or mkfs.ext4 here, skipped");
            return;
        }
        for fs in ["ext4", "xfs", "vfat", "exfat"] {
            if which(&format!("mkfs.{fs}")).is_some() {
                shared(fs);
            } else {
                println!("target_root: no mkfs.{fs} here: {fs} skipped");
            }
        }
        println!("target_root: ok");
    }

    fn sh(args: &[&str]) -> String {
        let out = Command::new(which(args[0]).unwrap())
            .args(&args[1..])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The loop device, the test's own: gone however the test ends.
    struct Loop(String);

    impl Drop for Loop {
        fn drop(&mut self) {
            let _ = Command::new(which("losetup").unwrap())
                .args(["-d", &self.0])
                .status();
        }
    }

    /// A child that mounted the drive, or told why not; it ends, and its
    /// mount with it, when it is dropped.
    struct Mounter {
        child: Child,
        stdin: Option<ChildStdin>,
        out: BufReader<ChildStdout>,
    }

    impl Mounter {
        fn new(dev: &Loop, how: &str) -> Mounter {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg(how)
                .env(CHILD, &dev.0)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let (stdin, out) = (child.stdin.take(), child.stdout.take().unwrap());
            let out = BufReader::new(out);
            Mounter { child, stdin, out }
        }

        /// The child's next line.
        fn says(&mut self) -> String {
            let mut line = String::new();
            self.out.read_line(&mut line).unwrap();
            println!("  {}", line.trim_end());
            line.trim_end().to_string()
        }

        /// Whether the child can write on the drive now.
        fn writes(&mut self) -> String {
            self.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
            self.says()
        }
    }

    impl Drop for Mounter {
        fn drop(&mut self) {
            drop(self.stdin.take());
            let _ = self.child.wait();
        }
    }

    fn shared(fs: &str) {
        println!("== {fs}");
        let t = TempDir::new("bkob-target");
        let img = t.path().join("drive.img").display().to_string();
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(400 << 20).unwrap();
        sh(&[&format!("mkfs.{fs}"), &img]);
        let dev = Loop(sh(&["losetup", "--find", "--show", &img]));
        let mounted = format!("mounted at {TARGET_DIR}");
        let (read_only, written) = ("not written: read-only", "written");

        // Alone, each as it is asked for.
        let mut status = Mounter::new(&dev, "dry");
        assert_eq!(status.says(), format!("{mounted}, its file system ro"));
        assert_eq!(status.writes(), read_only);
        drop(status);
        let mut run = Mounter::new(&dev, "run");
        assert_eq!(run.says(), format!("{mounted}, its file system rw"));
        assert_eq!(run.writes(), written);

        // Beside the run.
        let mut status = Mounter::new(&dev, "dry");
        assert_eq!(status.says(), format!("{mounted}, its file system rw"));
        assert_eq!(status.writes(), read_only);
        assert_eq!(run.writes(), written);
        drop((status, run));

        // A run beside `status`, which ends in time.
        let mut status = Mounter::new(&dev, "dry");
        assert_eq!(status.says(), format!("{mounted}, its file system ro"));
        let mut run = Mounter::new(&dev, "run");
        assert!(run.says().contains("is in use"));
        std::thread::sleep(Duration::from_secs(2));
        drop(status);
        assert_eq!(run.says(), format!("{mounted}, its file system rw"));
        assert_eq!(run.writes(), written);
        drop(run);
        if fs != "ext4" {
            return;
        }

        // One that doesn't.
        let mut status = Mounter::new(&dev, "dry");
        status.says();
        let start = Instant::now();
        let mut run = Mounter::new(&dev, "run");
        assert!(run.says().contains("is in use"));
        assert!(run.says().starts_with("Deferred target_busy: "));
        assert!(start.elapsed() > Duration::from_secs(25));
        assert_eq!(status.writes(), read_only);
    }

    /// Mounts the drive as a run or `status` does; then, for each line it
    /// gets, tries to write on it.
    fn child(node: &str, dry: bool) {
        let mut s = System::default();
        // (The namespace alone: no lock, which the machine's own may hold.)
        s.start(Start::Status, &mut |_| {}).unwrap();
        sh(&["mount", "-t", "tmpfs", "bkob-test", "/dev/disk"]);
        std::fs::create_dir("/dev/disk/by-uuid").unwrap();
        std::os::unix::fs::symlink(node, format!("/dev/disk/by-uuid/{UUID}")).unwrap();
        let waits = &mut |l: &str| {
            if l.contains("is in use") {
                println!("{l}");
            }
        };
        let at = match s.mount_target(UUID, dry, waits) {
            Ok(at) => at.unwrap(),
            Err(e) => return println!("{:?} {}: {}", e.exit, e.code, e.text),
        };
        let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        let mounts = bko_holt::mounts::parse_mountinfo(&table);
        let own = mounts.iter().rfind(|m| Path::new(&m.target) == at).unwrap();
        let state = own.super_options.split(',').next().unwrap();
        println!("mounted at {}, its file system {state}", at.display());
        for _ in std::io::stdin().lines() {
            match std::fs::write(at.join("file"), "x") {
                Ok(()) => println!("written"),
                Err(e) if e.kind() == ErrorKind::ReadOnlyFilesystem => {
                    println!("not written: read-only");
                }
                Err(e) => println!("not written: {e}"),
            }
        }
    }
}
