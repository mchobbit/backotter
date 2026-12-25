//! As root only (a plain `main`, as `ns_root`: `ns::enter` needs one
//! thread).  In a child process with its own namespace: tmpfs sources
//! under `/run/bko-backup/s` stand for the system's mounts, and the live
//! tree is built from them (tree/build.rs): binds, a hint mount, a staged
//! directory with its source's metadata, read-only binds; then each
//! refusal (a link on the way, a directory of a file system, a staged
//! directory that isn't empty) and failure (a mount that isn't the
//! dump's), each leaving nothing mounted; then the release.  All with
//! something else mounted at a path that isn't UTF-8.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::exit::Exit;
    use bko_backup::ns;
    use bko_backup::tree::build::{Options, Tree};
    use bko_backup::tree::{Entry, Hint, Origin, Plan, facts};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CHILD: &str = "BKO_BACKUP_TREE_TEST_CHILD";
    const S: &str = "/run/bko-backup/s";

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("tree_root: not root, skipped");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = Command::new(exe).env(CHILD, "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("tree_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        // Nothing reached the system's namespace.
        let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!info.contains("/run/bko-backup/tree"), "{info}");
        println!("tree_root: ok ({} checks)", text.matches("check: ").count());
    }

    fn sh(args: &[&str]) {
        let st = Command::new(args[0]).args(&args[1..]).status().unwrap();
        assert!(st.success(), "{args:?}");
    }

    /// A tmpfs at S/NAME, source NAME.
    fn source(name: &str) -> String {
        let d = format!("{S}/{name}");
        std::fs::create_dir_all(&d).unwrap();
        sh(&["mount", "-t", "tmpfs", "-o", "mode=0755", name, &d]);
        d
    }

    fn live(path: &str, from: &str, source: &str) -> Entry {
        Entry {
            path: path.into(),
            fstype: "tmpfs".into(),
            source: source.into(),
            device: None,
            subvol: None,
            origin: Origin::Live { from: from.into() },
        }
    }

    fn mounts_under(p: &str) -> Vec<String> {
        bko_holt::mounts::parse_mountinfo(&String::from_utf8_lossy(
            &std::fs::read("/proc/thread-self/mountinfo").unwrap(),
        ))
        .into_iter()
        .filter(|m| m.target == p || m.target.starts_with(&format!("{p}/")))
        .map(|m| format!("{} {} {}", m.target, m.fstype, m.options))
        .collect()
    }

    fn opts() -> Options {
        Options {
            tree: PathBuf::from("/run/bko-backup/tree"),
            hint_dir: PathBuf::from("/run/bko-backup/hint"),
            holt: PathBuf::from("/nonexistent/bko-holt"),
        }
    }

    fn check(what: &str, ok: bool) {
        assert!(ok, "{what}");
        println!("check: {what}");
    }

    #[allow(clippy::too_many_lines)]
    fn child() {
        use std::os::unix::ffi::OsStrExt;
        ns::enter().unwrap();
        // Something else mounted, at a path in Latin-1.
        let other = Path::new(S).join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::fs::create_dir_all(&other).unwrap();
        let st = Command::new("mount")
            .args(["-t", "tmpfs", "latin1"])
            .arg(&other)
            .status()
            .unwrap();
        assert!(st.success());
        check("the machine's facts", facts::gather().is_ok());
        let root = source("rootsrc");
        let home = source("homesrc");
        let sub = source("subsrc");
        std::fs::create_dir(format!("{root}/home")).unwrap();
        std::fs::create_dir(format!("{root}/run")).unwrap();
        std::fs::set_permissions(
            format!("{root}/run"),
            std::fs::Permissions::from_mode(0o751),
        )
        .unwrap();
        sh(&["chown", "12:34", &format!("{root}/run")]);
        // An empty directory in it, as Void's root file system tarball has
        // (run/lock): made again in the stage, with its metadata.
        std::fs::create_dir(format!("{root}/run/lock")).unwrap();
        std::fs::set_permissions(
            format!("{root}/run/lock"),
            std::fs::Permissions::from_mode(0o1770),
        )
        .unwrap();
        sh(&["chown", "56:78", &format!("{root}/run/lock")]);
        sh(&[
            "touch",
            "-d",
            "2002-03-04 05:06:07",
            &format!("{root}/run/lock"),
        ]);
        sh(&["touch", "-d", "2001-02-03 04:05:06", &format!("{root}/run")]);
        std::fs::create_dir(format!("{root}/opt")).unwrap();
        std::fs::write(format!("{root}/opt/keep"), b"k").unwrap();
        std::os::unix::fs::symlink("opt", format!("{root}/srv")).unwrap();
        std::fs::write(format!("{root}/etc-file"), b"root").unwrap();
        std::fs::write(format!("{home}/file"), b"home").unwrap();
        std::fs::create_dir(format!("{sub}/inner")).unwrap();
        // A bind of a directory of a file system: its mount root isn't /.
        let part = format!("{S}/part");
        std::fs::create_dir_all(&part).unwrap();
        sh(&["mount", "--bind", &format!("{sub}/inner"), &part]);

        let hint = Hint {
            device: "hintsrc".into(),
            fstype: "tmpfs".into(),
            options: "ro,mode=0700".into(),
            command: None,
        };
        let good = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/home", &home, "homesrc"),
                Entry {
                    path: "/run/bko-be/a".into(),
                    fstype: "tmpfs".into(),
                    source: "hintsrc".into(),
                    device: None,
                    subvol: None,
                    origin: Origin::Hint(hint.clone()),
                },
                live("/run/bko-be/b", &home, "homesrc"),
            ],
            said: Vec::new(),
        };
        let mut said = Vec::new();
        let mut t = Tree::build(&good, &opts(), &mut |s| said.push(s.to_string())).unwrap();
        let tdir = "/run/bko-backup/tree";
        check("four entries built", t.built.len() == 4);
        check(
            "hows",
            t.built.iter().map(|b| b.how).collect::<Vec<_>>() == ["live", "live", "hint", "live"],
        );
        check("/run staged", t.staged == ["/run"]);
        check("said each", said.len() == 5);
        check(
            "root's file",
            std::fs::read(format!("{tdir}/etc-file")).unwrap() == b"root",
        );
        check(
            "home's file",
            std::fs::read(format!("{tdir}/home/file")).unwrap() == b"home",
        );
        check(
            "home again under the stage",
            std::fs::read(format!("{tdir}/run/bko-be/b/file")).unwrap() == b"home",
        );
        let w = std::fs::write(format!("{tdir}/home/new"), b"x");
        check("read-only", w.is_err_and(|e| e.raw_os_error() == Some(30)));
        let staged = std::fs::metadata(format!("{tdir}/run")).unwrap();
        let src = std::fs::metadata(format!("{root}/run")).unwrap();
        check("stage's mode", staged.mode() == src.mode());
        check("stage's owner", (staged.uid(), staged.gid()) == (12, 34));
        check("stage's mtime", staged.mtime() == src.mtime());
        let lock = std::fs::metadata(format!("{tdir}/run/lock")).unwrap();
        let slock = std::fs::metadata(format!("{root}/run/lock")).unwrap();
        check(
            "the stage's copied directory: mode, owner, mtime",
            lock.is_dir()
                && lock.mode() == slock.mode()
                && (lock.uid(), lock.gid()) == (56, 78)
                && lock.mtime() == slock.mtime(),
        );
        check(
            "the copied directory said",
            said.iter().any(|s| {
                s.contains("/run staged")
                    && s.contains("the directory it holds on its source: lock")
            }),
        );
        check(
            "stage's own dirs",
            std::fs::metadata(format!("{tdir}/run/bko-be"))
                .unwrap()
                .mode()
                & 0o777
                == 0o755,
        );
        let ms = mounts_under(tdir);
        check(
            "every mount read-only",
            ms.len() == 5
                && ms
                    .iter()
                    .all(|m| m.split(' ').nth(2).unwrap().split(',').any(|o| o == "ro")),
        );
        check(
            "the hint mounted",
            ms.iter()
                .any(|m| m.starts_with(&format!("{tdir}/run/bko-be/a tmpfs"))),
        );
        check(
            "the source untouched",
            std::fs::read_dir(format!("{root}/run")).unwrap().count() == 1,
        );
        let left = t.release();
        check(
            "released",
            left.is_empty()
                && mounts_under(tdir).is_empty()
                && mounts_under("/run/bko-backup/hint").is_empty(),
        );
        check("released twice", t.release().is_empty());
        drop(t);

        let refused = |p: Plan, code: &str| {
            let e = Tree::build(&p, &opts(), &mut |_| {}).unwrap_err();
            check(&format!("{code}: {}", e.text), e.code == code);
            check(
                &format!("{code}: nothing left mounted"),
                mounts_under(tdir).is_empty() && mounts_under("/run/bko-backup/hint").is_empty(),
            );
            e.exit
        };
        let link = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/srv/x", &home, "homesrc"),
            ],
            said: Vec::new(),
        };
        check(
            "a link: refused",
            refused(link, "tree_link") == Exit::Refused,
        );
        let partial = Plan {
            entries: vec![live("/", &root, "rootsrc"), live("/home", &part, "subsrc")],
            said: Vec::new(),
        };
        check(
            "a directory of a file system: refused",
            refused(partial, "tree_partial") == Exit::Refused,
        );
        let full = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/opt/x/y", &home, "homesrc"),
            ],
            said: Vec::new(),
        };
        check(
            "a full stage: refused",
            refused(full, "tree_stage") == Exit::Refused,
        );
        std::fs::create_dir_all(format!("{root}/var/sub")).unwrap();
        std::fs::write(format!("{root}/var/sub/f"), b"f").unwrap();
        let deep = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/var/x", &home, "homesrc"),
            ],
            said: Vec::new(),
        };
        check(
            "a stage whose directory holds a file: refused",
            refused(deep, "tree_stage") == Exit::Refused,
        );
        let moved = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/home", &home, "othersrc"),
            ],
            said: Vec::new(),
        };
        check(
            "another source: failed",
            refused(moved, "tree") == Exit::Failed,
        );
        let gone = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                live("/home", "/run/bko-backup/s/none", "homesrc"),
            ],
            said: Vec::new(),
        };
        check(
            "nothing mounted there: failed",
            refused(gone, "tree") == Exit::Failed,
        );
        let over_files = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                Entry {
                    path: "/opt".into(),
                    fstype: "tmpfs".into(),
                    source: "hintsrc".into(),
                    device: None,
                    subvol: None,
                    origin: Origin::Hint(hint.clone()),
                },
            ],
            said: Vec::new(),
        };
        check(
            "a hint over the files above: refused",
            refused(over_files, "tree_hidden") == Exit::Refused,
        );
        let live_over = Plan {
            entries: vec![live("/", &root, "rootsrc"), live("/opt", &home, "homesrc")],
            said: Vec::new(),
        };
        let mut said = Vec::new();
        let mut t = Tree::build(&live_over, &opts(), &mut |s| said.push(s.to_string())).unwrap();
        check(
            "a live mount over files: built, the files said",
            said.iter()
                .any(|s| s.starts_with("tree: /opt: 1 entry the file system above has")),
        );
        t.release();
        let bad_hint = Plan {
            entries: vec![
                live("/", &root, "rootsrc"),
                Entry {
                    path: "/home".into(),
                    fstype: "tmpfs".into(),
                    source: "x".into(),
                    device: None,
                    subvol: None,
                    origin: Origin::Hint(Hint {
                        fstype: "no-such-fs".into(),
                        ..hint
                    }),
                },
            ],
            said: Vec::new(),
        };
        check(
            "a hint that doesn't mount: failed",
            refused(bad_hint, "tree") == Exit::Failed,
        );
        // Still buildable after every refusal.
        let mut t = Tree::build(&good, &opts(), &mut |_| {}).unwrap();
        check(
            "built again",
            t.built.len() == 4 && Path::new(&format!("{tdir}/home/file")).exists(),
        );
        t.release();
        println!("tree_root-child: ok");
    }
}
