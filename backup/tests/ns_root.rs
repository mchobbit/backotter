//! As root only (a plain `main`, no test harness: `ns::enter` needs a
//! process of one thread, and the harness runs each test on a thread of its
//! own).  `enter` in a child process gives it a mount namespace of its own,
//! `/` rprivate with nothing shared, and a tmpfs at `RUN_DIR` the system's
//! namespace doesn't see, whatever else is mounted (a mount point whose
//! name isn't UTF-8); with a second thread running it refuses.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::ns::{self, RUN_DIR};
    use bko_holt::mounts::Mount;
    use std::io::BufRead;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// Set in the child: `one` enters with one thread, `two` with two.
    const CHILD: &str = "BKO_BACKUP_NS_TEST_CHILD";

    pub(super) fn main() {
        match std::env::var(CHILD).as_deref() {
            Ok("one") => child(false),
            Ok("two") => child(true),
            _ if bko_holt::sys::euid() != 0 => println!("ns_root: not root, skipped"),
            _ => {
                refuses_threads();
                isolates();
                takes_any_mount_point();
                println!("ns_root: ok");
            }
        }
    }

    /// Enters (with a second thread waiting first when TWO), says how it
    /// went, and stays until its standard input closes.
    fn child(two: bool) {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let waiter = two.then(|| std::thread::spawn(move || rx.recv()));
        match ns::enter() {
            Ok(n) => println!("bko-ns-ready {}", n.id),
            Err(e) => println!("bko-ns-error {e}"),
        }
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
        drop(tx);
        if let Some(w) = waiter {
            let _ = w.join();
        }
    }

    fn own() -> Vec<Mount> {
        bko_holt::mounts::parse_mountinfo(
            &std::fs::read_to_string("/proc/thread-self/mountinfo").unwrap(),
        )
    }

    fn ours(m: &Mount) -> bool {
        m.target == RUN_DIR && m.source == "bko-backup"
    }

    /// The child started in MODE, its first `bko-ns-` line, and what
    /// INSPECT (given its pid) finds while it is still in its namespace.
    fn with_child<T>(mode: &str, inspect: impl FnOnce(u32) -> T) -> (String, T) {
        let exe = std::env::current_exe().unwrap();
        with_command(Command::new(exe).env(CHILD, mode), inspect)
    }

    fn with_command<T>(child: &mut Command, inspect: impl FnOnce(u32) -> T) -> (String, T) {
        let made = !Path::new(RUN_DIR).exists();
        let mut child = child
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let line = out
            .lines()
            .map_while(Result::ok)
            .find(|l| l.starts_with("bko-ns-"))
            .unwrap_or_default();
        let seen = inspect(child.id());
        drop(child.stdin.take());
        let status = child.wait().unwrap();
        if made {
            let _ = std::fs::remove_dir(RUN_DIR);
        }
        assert!(status.success(), "{status}");
        (line, seen)
    }

    fn refuses_threads() {
        let (line, ()) = with_child("two", |_| ());
        assert!(
            line.starts_with("bko-ns-error 2 threads"),
            "a second thread wasn't refused: {line:?}"
        );
        assert!(!own().iter().any(ours));
    }

    fn isolates() {
        assert!(
            !own().iter().any(ours),
            "a bko-backup tmpfs is already at {RUN_DIR}"
        );
        let (line, (child_ns, child_info, parent)) = with_child("one", |pid| {
            (
                std::fs::read_link(format!("/proc/{pid}/ns/mnt")),
                std::fs::read_to_string(format!("/proc/{pid}/mountinfo")),
                own(),
            )
        });
        let id = line
            .strip_prefix("bko-ns-ready ")
            .unwrap_or_else(|| panic!("{line:?}"));
        assert_eq!(child_ns.unwrap().to_string_lossy(), id);
        let here = std::fs::read_link("/proc/thread-self/ns/mnt").unwrap();
        assert_ne!(here.to_string_lossy(), id);
        let child_info = child_info.unwrap();
        assert!(ns::propagated(&child_info).is_empty(), "{child_info}");
        let mounts = bko_holt::mounts::parse_mountinfo(&child_info);
        let m = ns::mount_at(&mounts, Path::new(RUN_DIR)).unwrap();
        assert!(ours(m) && m.fstype == "tmpfs", "{m:?}");
        assert!(!parent.iter().any(ours), "the tmpfs reached the system");
    }

    /// Something is mounted at a path in Latin-1 (in a namespace of the
    /// child's own, which it enters `ns::enter`'s from).
    fn takes_any_mount_point() {
        use std::os::unix::ffi::OsStrExt;
        let t = bko_holt::testutil::TempDir::new("bkob-ns-latin1");
        let at = t.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::fs::create_dir(&at).unwrap();
        let mut c = Command::new("unshare");
        c.args(["-m", "sh", "-c"])
            .arg("mount -t tmpfs bkob-latin1 \"$1\" && exec \"$0\"")
            .args([std::env::current_exe().unwrap(), at])
            .env(CHILD, "one");
        let (line, info) = with_command(&mut c, |pid| {
            std::fs::read(format!("/proc/{pid}/mountinfo")).unwrap()
        });
        assert!(info.windows(5).any(|w| w == b"caf\xe9 "), "not mounted");
        assert!(line.starts_with("bko-ns-ready "), "{line:?}");
    }
}
