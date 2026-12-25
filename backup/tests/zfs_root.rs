//! As root only (a plain `main`, as `snap_root`: `ns::enter` needs one
//! thread), on a machine with ZFS.  In a child process with its own
//! namespace, a pool of its own (`bkobb8t<pid>`, no cache file) on a loop
//! device (a sparse file in the namespace's tmpfs) stands for the system's:
//! a root dataset with a dataset mounted inside it (`home`), a
//! `mountpoint=legacy` one mounted as fstab would (`leg`), an encrypted one
//! with its key loaded (`enc`), a `canmount=on` one nothing mounts
//! (`data`), one near its `quota` (`q`) and two with spaces in their names
//! (`My Data`, and ` odd ` at its start and end).  The facts are read from the
//! machine (`zfs_live::facts`), the snapshot listed (`snap/zfs.rs`: one
//! group naming seven datasets, `q` read live and said), made
//! (`snap/zfs_live.rs`: one `zfs snapshot`, each mounted read-only); the
//! system can mount `data` itself while the run holds its snapshot (BB5's
//! read-only mount of it gave EBUSY); the tree built from the views; every
//! node of the tree compared with the live file systems' as they were when
//! the snapshot was made (type, mode, owner, size, mtime, inode, link
//! count, contents; xattrs and ACLs where getfattr is installed); what the
//! live system wrote after it not in the tree; then the release (no
//! snapshot, no view left).  Then: a key unloaded is read live; a snapshot
//! of the run's name there already is refused and left alone; an ext4 on a
//! volume of the pool is found on the pool's disks (`tree/facts.rs`).

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod linux {
    use bko_backup::config::Room;
    use bko_backup::ns;
    use bko_backup::snap::{self, zfs_live::Made};
    use bko_backup::tree::build::{Options, Tree};
    use bko_backup::tree::{Entry, Hint, Origin, Plan};
    use std::collections::BTreeMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CHILD: &str = "BKO_BACKUP_ZFS_TEST_CHILD";
    const S: &str = "/run/bko-backup/s";
    /// Datasets (and their mount points) with spaces in their names.
    const SPACED: [&str; 2] = [" odd ", "My Data"];

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("zfs_root: not root, skipped");
            return;
        }
        if !["zpool", "zfs", "losetup", "mount"]
            .iter()
            .all(|t| bko_backup::tool::which(t).is_some())
            || !Path::new("/dev/zfs").exists()
        {
            println!("zfs_root: no ZFS or losetup here, skipped");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = Command::new(exe).env(CHILD, "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("zfs_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!info.contains("/run/bko-backup/"), "{info}");
        let pools = sh(&["zpool", "list", "-H", "-o", "name"]);
        assert!(
            !pools.lines().any(|p| p == pool_name(out_pid(&text))),
            "{pools}"
        );
        for l in text.lines().filter(|l| {
            l.contains("xattrs") || l.contains("snapshot root's inode") || l.contains("refused")
        }) {
            println!("{}", l.chars().take(300).collect::<String>());
        }
        println!("zfs_root: ok ({} checks)", text.matches("check: ").count());
    }

    fn pool_name(pid: u32) -> String {
        format!("bkobb8t{pid}")
    }

    fn out_pid(text: &str) -> u32 {
        text.lines()
            .find_map(|l| l.strip_prefix("pid: "))
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(0)
    }

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(args[0]).args(&args[1..]).output().unwrap()
    }

    fn sh(args: &[&str]) -> String {
        let out = run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn check(what: &str, ok: bool) {
        assert!(ok, "{what}");
        println!("check: {what}");
    }

    /// The pool destroyed and the loop device detached, however the child
    /// ends (they are the host's).
    struct Pool {
        name: String,
        dev: String,
    }

    impl Drop for Pool {
        fn drop(&mut self) {
            for m in mounts_under("/run/bko-backup").iter().rev() {
                let _ = Command::new("umount").args(["-l", m]).status();
            }
            let _ = Command::new("zpool")
                .args(["destroy", "-f", &self.name])
                .status();
            let _ = Command::new("losetup").args(["-d", &self.dev]).status();
        }
    }

    fn mounts_under(p: &str) -> Vec<String> {
        bko_holt::mounts::parse_mountinfo(
            &std::fs::read_to_string("/proc/thread-self/mountinfo").unwrap(),
        )
        .into_iter()
        .filter(|m| m.target.starts_with(&format!("{p}/")))
        .map(|m| m.target)
        .collect()
    }

    /// Each node under ROOT on its file system: type and mode, owner,
    /// size, mtime, inode, links (a file's contents too).
    fn nodes(root: &Path) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let dev = std::fs::symlink_metadata(root).unwrap().dev();
        let mut todo = vec![(root.to_path_buf(), String::from("."))];
        while let Some((p, rel)) = todo.pop() {
            let m = std::fs::symlink_metadata(&p).unwrap();
            let body = if m.is_file() {
                format!(" {:x}", digest(&std::fs::read(&p).unwrap()))
            } else if m.file_type().is_symlink() {
                format!(" -> {}", std::fs::read_link(&p).unwrap().display())
            } else {
                String::new()
            };
            out.insert(
                rel.clone(),
                format!(
                    "{:o} {}:{} {} {}.{} ino {} links {}{body}",
                    m.mode(),
                    m.uid(),
                    m.gid(),
                    if m.is_dir() { 0 } else { m.size() },
                    m.mtime(),
                    m.mtime_nsec(),
                    m.ino(),
                    m.nlink()
                ),
            );
            if m.is_dir() && m.dev() == dev {
                for e in std::fs::read_dir(&p).unwrap() {
                    let e = e.unwrap();
                    let n = e.file_name().to_string_lossy().into_owned();
                    todo.push((e.path(), format!("{rel}/{n}")));
                }
            }
        }
        out
    }

    /// FNV-1a, enough to tell contents apart.
    fn digest(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| {
            (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Bytes that don't compress.
    fn noise(n: usize) -> Vec<u8> {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x.to_le_bytes()[0]
            })
            .collect()
    }

    /// `getfattr -d -m - -h` of P, without its header (None: no getfattr).
    fn xattrs(p: &Path) -> Option<String> {
        bko_backup::tool::which("getfattr")?;
        let out = run(&[
            "getfattr",
            "-d",
            "-m",
            "-",
            "-h",
            "--absolute-names",
            p.to_str()?,
        ]);
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter(|l| !l.starts_with("# file:"))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn live(path: &str, from: &str, ds: &str) -> Entry {
        Entry {
            path: path.into(),
            fstype: "zfs".into(),
            source: ds.into(),
            device: None,
            subvol: None,
            origin: Origin::Live { from: from.into() },
        }
    }

    #[allow(clippy::too_many_lines, reason = "one pool, one run, in order")]
    fn child() {
        println!("pid: {}", std::process::id());
        ns::enter().unwrap();
        std::fs::create_dir_all(S).unwrap();
        let img = format!("{S}/zfs.img");
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(512 << 20).unwrap();
        drop(f);
        let dev = sh(&["losetup", "--find", "--show", &img]);
        let pool = pool_name(std::process::id());
        let _guard = Pool {
            name: pool.clone(),
            dev: dev.clone(),
        };
        sh(&[
            "zpool",
            "create",
            "-f",
            "-o",
            "cachefile=none",
            "-O",
            "mountpoint=none",
            "-O",
            "canmount=off",
            "-O",
            "acltype=posix",
            "-O",
            "xattr=sa",
            "-O",
            "compression=off",
            &pool,
            &dev,
        ]);
        let root = format!("{S}/root");
        let ds = |n: &str| format!("{pool}/{n}");
        let mp = |n: &str| format!("mountpoint={root}{n}");
        sh(&["zfs", "create", "-o", &mp(""), &ds("root")]);
        sh(&["zfs", "create", "-o", &mp("/home"), &ds("home")]);
        sh(&["zfs", "create", "-o", &mp("/data"), &ds("data")]);
        sh(&["zfs", "create", "-o", "mountpoint=legacy", &ds("leg")]);
        std::fs::create_dir(format!("{root}/leg")).unwrap();
        sh(&["mount", "-t", "zfs", &ds("leg"), &format!("{root}/leg")]);
        sh(&["zfs", "create", "-o", &mp("/q"), &ds("q")]);
        for n in SPACED {
            sh(&["zfs", "create", "-o", &mp(&format!("/{n}")), &ds(n)]);
        }
        let key = format!("{S}/key");
        std::fs::write(&key, b"bko-backup-test-key\n").unwrap();
        sh(&[
            "zfs",
            "create",
            "-o",
            &mp("/enc"),
            "-o",
            "encryption=on",
            "-o",
            "keyformat=passphrase",
            "-o",
            &format!("keylocation=file://{key}"),
            &ds("enc"),
        ]);
        // Contents.
        std::fs::create_dir(format!("{root}/etc")).unwrap();
        std::fs::write(format!("{root}/etc/hostname"), b"zfs\n").unwrap();
        std::fs::write(format!("{root}/home/file"), b"home").unwrap();
        std::fs::hard_link(format!("{root}/home/file"), format!("{root}/home/link")).unwrap();
        std::os::unix::fs::symlink("file", format!("{root}/home/sym")).unwrap();
        sh(&["chown", "1000:1000", &format!("{root}/home/file")]);
        std::fs::set_permissions(
            format!("{root}/home"),
            std::fs::Permissions::from_mode(0o750),
        )
        .unwrap();
        sh(&[
            "touch",
            "-d",
            "2001-02-03 04:05:06",
            &format!("{root}/home/file"),
        ]);
        let tagged = bko_backup::tool::which("setfattr").is_some()
            && bko_backup::tool::which("setfacl").is_some();
        if tagged {
            sh(&[
                "setfattr",
                "-n",
                "user.bko",
                "-v",
                "kept",
                &format!("{root}/home/file"),
            ]);
            sh(&["setfacl", "-m", "u:1234:r", &format!("{root}/home/file")]);
        }
        std::fs::write(format!("{root}/data/kept"), b"data").unwrap();
        std::fs::write(format!("{root}/leg/legacy"), b"leg").unwrap();
        std::fs::write(format!("{root}/enc/secret"), b"enc").unwrap();
        for n in SPACED {
            std::fs::write(format!("{root}/{n}/a file"), n).unwrap();
        }
        std::fs::write(format!("{root}/q/big"), noise(37 << 20)).unwrap();
        sh(&["touch", "-d", "2003-04-05 06:07:08", &root]);
        sh(&["zpool", "sync", &pool]);
        // Its quota set once it holds 37 MiB (a write that near its quota
        // could be refused early: ZFS reserves for writes in flight).
        sh(&["zfs", "set", "quota=40M", &ds("q")]);
        // `data`: canmount=on, nothing mounts it.
        let live_data = nodes(&Path::new(&root).join("data"));
        sh(&["zfs", "unmount", &ds("data")]);
        check(
            "data isn't mounted",
            sh(&["zfs", "get", "-H", "-o", "value", "mounted", &ds("data")]) == "no",
        );
        let plan = Plan {
            entries: vec![
                live("/", &root, &ds("root")),
                live("/ odd ", &format!("{root}/ odd "), &ds(" odd ")),
                live("/My Data", &format!("{root}/My Data"), &ds("My Data")),
                Entry {
                    origin: Origin::Unmounted(Hint {
                        device: ds("data"),
                        fstype: "zfs".into(),
                        options: bko_backup::tree::coverage::DATASET_OPTIONS.into(),
                        command: None,
                    }),
                    ..live("/data", "", &ds("data"))
                },
                live("/enc", &format!("{root}/enc"), &ds("enc")),
                live("/home", &format!("{root}/home"), &ds("home")),
                live("/leg", &format!("{root}/leg"), &ds("leg")),
                live("/q", &format!("{root}/q"), &ds("q")),
            ],
            said: Vec::new(),
        };
        let layout = bko_holt::json::parse("{}").unwrap();
        let wanted = snap::zfs::wanted(&plan.entries);
        check(
            &format!("the facts wanted {wanted:?}"),
            wanted.len() == 9 && wanted.contains(&pool),
        );
        let zf = snap::zfs_live::facts(&wanted);
        check(
            &format!("the facts read {zf:?}"),
            zf.pools.contains_key(&pool)
                && zf.datasets.len() == 9
                && zf.datasets[&ds("enc")].key_loaded
                && zf.datasets[&ds("q")].quota == 40 << 20,
        );
        let facts = snap::Facts {
            zfs: zf,
            ..snap::Facts::default()
        };
        let sp = snap::plan(&layout, &plan, &facts, &Room::default());
        check(
            &format!("one pool snapshotted: {:?}", sp.said),
            sp.groups.len() == 1,
        );
        let snap::Group::Zfs(p) = &sp.groups[0] else {
            panic!("{:?}", sp.groups);
        };
        check(
            &format!("its datasets {:?}", p.names()),
            p.paths() == ["/", "/ odd ", "/My Data", "/data", "/enc", "/home", "/leg"],
        );
        check(
            &format!("q near its quota, read live: {:?}", sp.said),
            sp.said.len() == 1
                && sp.said[0].starts_with(&format!(
                    "ZFS dataset {} (/q): read live: its quota has less than 10% left",
                    ds("q")
                )),
        );
        let table: Vec<String> = snap::capture(&sp, None, &std::collections::BTreeSet::new())
            .iter()
            .map(|c| format!("{} {}", c.path, c.how.as_str()))
            .collect();
        check(
            &format!("the capture table {table:?}"),
            table
                == [
                    "/ snapshot",
                    "/ odd  snapshot",
                    "/My Data snapshot",
                    "/data snapshot",
                    "/enc snapshot",
                    "/home snapshot",
                    "/leg snapshot",
                    "/q live",
                ],
        );

        // What the live system has right before the snapshot.
        let live_root = nodes(Path::new(&root));
        let live_of = |n: &str| nodes(&Path::new(&root).join(n));
        let before: BTreeMap<&str, BTreeMap<String, String>> = ["home", "leg", "enc"]
            .into_iter()
            .chain(SPACED)
            .map(|n| (n, live_of(n)))
            .collect();
        let x_before = xattrs(&Path::new(&root).join("home/file"));

        let stamp = bko_backup::store::log_stamp(1_766_300_000);
        let name = bko_backup::sweep::snap_name(&stamp);
        let mut made = Made::default();
        let mut taken = snap::Taken::default();
        let mut said = Vec::new();
        made.take(p, &stamp, &mut taken, &mut |l| said.push(l.to_string()))
            .unwrap();
        check(&format!("said {said:?}"), said.len() == 1);
        let snaps = sh(&[
            "zfs", "list", "-H", "-t", "snapshot", "-o", "name", "-r", &pool,
        ]);
        let mut want: Vec<String> = ["root", "data", "enc", "home", "leg"]
            .into_iter()
            .chain(SPACED)
            .map(|n| format!("{}@{name}", ds(n)))
            .collect();
        want.sort();
        let mut have: Vec<String> = snaps.lines().map(str::to_string).collect();
        have.sort();
        check(&format!("the snapshots {have:?}"), have == want);
        let mut swept = bko_backup::sweep::zfs_leftovers(&snaps);
        swept.sort();
        check("a later run's sweep would name each", swept == want);
        check(
            "seven views, each a snapshot",
            taken.entries.len() == 7 && taken.entries.values().all(|v| v.snapshot && v.root == "/"),
        );
        check(
            "the view of data knows nothing mounts it",
            taken.entries["/data"].unmounted && !taken.entries["/"].unmounted,
        );
        for (path, v) in &taken.entries {
            let m = mounts_under("/run/bko-backup/zfs");
            check(&format!("{path}'s view mounted"), m.contains(&v.at));
        }
        // The system mounts data itself while the run reads its snapshot.
        let o = run(&["zfs", "mount", &ds("data")]);
        check(
            &format!(
                "the system can mount data during the run: {}",
                String::from_utf8_lossy(&o.stderr)
            ),
            o.status.success(),
        );
        // The live system writes on.
        std::fs::write(format!("{root}/etc/hostname"), b"changed\n").unwrap();
        std::fs::write(format!("{root}/home/new"), b"new").unwrap();
        std::fs::write(format!("{root}/data/new"), b"new").unwrap();
        std::fs::write(format!("{root}/leg/new"), b"new").unwrap();
        std::fs::write(format!("{root}/enc/new"), b"new").unwrap();
        for n in SPACED {
            std::fs::write(format!("{root}/{n}/new"), b"new").unwrap();
        }
        sh(&["zfs", "unmount", &ds("data")]);

        // The tree from the views.
        let tree_plan = snap::apply(&plan, &taken);
        let o = Options {
            tree: PathBuf::from("/run/bko-backup/tree"),
            hint_dir: PathBuf::from("/run/bko-backup/hint"),
            holt: PathBuf::from("/nonexistent/bko-holt"),
        };
        let mut lines = Vec::new();
        let mut t = Tree::build(&tree_plan, &o, &mut |l| lines.push(l.to_string())).unwrap();
        check(
            &format!("the tree built from the snapshot: {lines:?}"),
            t.built.iter().filter(|b| b.how == "snapshot").count() == 7
                && t.built.iter().filter(|b| b.how == "live").count() == 1,
        );
        check(
            "each said bound from its snapshot by name",
            lines
                .iter()
                .any(|l| l.contains(&format!("bound from its snapshot ({}@{name})", ds("home")))),
        );
        let tp = t.dir.clone();
        // A snapshot's mount gives its root directory the inode number of
        // its entry under `.zfs/snapshot` (2^48 less a small number), not
        // the dataset's root's (34): every other node keeps its inode.
        // Inode numbers aren't restored (nor among what a restore must
        // keep: hard links are, by their link groups), so the roots are
        // compared without them.
        for (rel, n) in [
            (".", ""),
            ("./enc", "enc"),
            ("./home", "home"),
            ("./leg", "leg"),
            ("./data", "data"),
            ("./ odd ", " odd "),
            ("./My Data", "My Data"),
        ] {
            let ino = std::fs::symlink_metadata(tp.join(n)).unwrap().ino();
            check(
                &format!("{rel}: a snapshot root's inode {ino}"),
                ino > 1 << 47,
            );
        }
        let roots = |m: &mut BTreeMap<String, String>, keys: &[&str]| {
            for k in keys {
                if let Some(v) = m.get_mut(*k) {
                    *v = strip_ino(v);
                }
            }
        };
        // /data: the root dataset's own empty directory there, live; the
        // dataset's snapshot in the tree, as where the system mounts it.
        let mut in_tree = nodes(&tp);
        let mut lr = live_root.clone();
        for m in [&mut in_tree, &mut lr] {
            m.retain(|k, _| k != "./data");
            roots(
                m,
                &[".", "./enc", "./home", "./leg", "./ odd ", "./My Data"],
            );
        }
        check(
            &format!(
                "/ the same nodes as the live read: {:?}",
                diff(&lr, &in_tree)
            ),
            diff(&lr, &in_tree).is_empty(),
        );
        let mut ld = live_data.clone();
        roots(&mut ld, &["."]);
        let mut got = nodes(&tp.join("data"));
        roots(&mut got, &["."]);
        check(
            &format!(
                "/data the same nodes as when it was mounted: {:?}",
                diff(&ld, &got)
            ),
            diff(&ld, &got).is_empty(),
        );
        for (n, l) in &before {
            let mut l = l.clone();
            roots(&mut l, &["."]);
            let mut got = nodes(&tp.join(n));
            roots(&mut got, &["."]);
            let (l, got) = (&l, got);
            check(
                &format!("/{n} the same nodes as the live read: {:?}", diff(l, &got)),
                diff(l, &got).is_empty(),
            );
        }
        if tagged {
            let x = xattrs(&tp.join("home/file"));
            check(
                &format!("xattrs and ACL the same: {x:?} / {x_before:?}"),
                x == x_before
                    && x.as_deref().is_some_and(|x| {
                        x.contains("user.bko") && x.contains("system.posix_acl_access")
                    }),
            );
        } else {
            println!("zfs_root: no setfattr/setfacl/getfattr here: xattrs not compared");
        }
        check(
            "the live system's writes after the snapshot not in the tree",
            std::fs::read(tp.join("etc/hostname")).unwrap() == b"zfs\n"
                && !tp.join("home/new").exists()
                && !tp.join("data/new").exists()
                && !tp.join("leg/new").exists()
                && !tp.join("enc/new").exists()
                && SPACED.iter().all(|n| !tp.join(n).join("new").exists()),
        );
        check(
            "/q read live",
            std::fs::metadata(tp.join("q/big")).unwrap().len() == 37 << 20,
        );
        check(
            "the tree is read-only",
            std::fs::write(tp.join("etc/x"), b"x").is_err(),
        );

        // The release: the tree, then the snapshots.
        let _ = t.release();
        let out = made.release();
        check(
            &format!("released {out:?}"),
            out.iter().any(|l| l.contains("7 snapshots removed")),
        );
        check("again: nothing", made.release().is_empty());
        let left = sh(&[
            "zfs", "list", "-H", "-t", "snapshot", "-o", "name", "-r", &pool,
        ]);
        check(&format!("no snapshot left: {left:?}"), left.is_empty());
        check(
            "no view left",
            mounts_under("/run/bko-backup")
                .iter()
                .all(|m| m.starts_with(S)),
        );

        // Files in the root dataset's own /data, where nothing mounts
        // data: the system shows them, so a tree that would hide them
        // under data's snapshot is refused (`tree_hidden`), as BB5's
        // read-only mount of it was; what was made is taken away.
        std::fs::write(format!("{root}/data/shown"), b"shown").unwrap();
        let stamp3 = bko_backup::store::log_stamp(1_766_300_200);
        let mut m3 = Made::default();
        let mut tk3 = snap::Taken::default();
        m3.take(p, &stamp3, &mut tk3, &mut |_| {}).unwrap();
        let e = Tree::build(&snap::apply(&plan, &tk3), &o, &mut |_| {}).unwrap_err();
        check(
            &format!(
                "hidden under data's snapshot: refused ({}: {})",
                e.code, e.text
            ),
            e.code == "tree_hidden" && e.text.contains("/data"),
        );
        check(
            "its snapshot released",
            m3.release()
                .iter()
                .any(|l| l.contains("7 snapshots removed")),
        );
        std::fs::remove_file(format!("{root}/data/shown")).unwrap();

        // A key unloaded: read live, said.
        sh(&["zfs", "unmount", &ds("enc")]);
        sh(&["zfs", "unload-key", &ds("enc")]);
        let zf = snap::zfs_live::facts(&wanted);
        check(
            "its key read as unloaded",
            !zf.datasets[&ds("enc")].key_loaded,
        );
        let sp2 = snap::plan(
            &layout,
            &plan,
            &snap::Facts {
                zfs: zf,
                ..snap::Facts::default()
            },
            &Room::default(),
        );
        check(
            &format!("an unloaded key: read live {:?}", sp2.said),
            sp2.said
                .iter()
                .any(|s| s.contains("/enc): read live: it is encrypted and its key isn't loaded")),
        );
        // A snapshot of the run's name there already: refused, left alone,
        // nothing else made.
        let stamp2 = bko_backup::store::log_stamp(1_766_300_100);
        let other = format!("{}@{}", ds("home"), bko_backup::sweep::snap_name(&stamp2));
        sh(&["zfs", "snapshot", &other]);
        let mut m2 = Made::default();
        let mut tk = snap::Taken::default();
        let e = m2.take(p, &stamp2, &mut tk, &mut |_| {}).unwrap_err();
        check(&format!("refused: {e}"), e.contains("there already"));
        check("again: nothing to release", m2.release().is_empty());
        let left = sh(&[
            "zfs", "list", "-H", "-t", "snapshot", "-o", "name", "-r", &pool,
        ]);
        check(&format!("only the other left: {left:?}"), left == other);
        sh(&["zfs", "destroy", &other]);
        // A file system on a volume of the pool (QA 43): sysfs has no disk
        // under the volume, so the machine's facts take its pool's: a loop
        // device's here, so none.  One whose pool isn't found is on no disk
        // of the machine.
        let vol = ds("vol");
        sh(&["zfs", "create", "-s", "-V", "64M", &vol]);
        let node = format!("/dev/zvol/{vol}");
        for _ in 0..100 {
            if Path::new(&node).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        sh(&["mkfs.ext4", "-q", &node]);
        let at = format!("{S}/vol");
        std::fs::create_dir(&at).unwrap();
        sh(&["mount", &node, &at]);
        let k = std::fs::canonicalize(&node).unwrap();
        let k = k.file_name().unwrap().to_string_lossy().into_owned();
        let f = bko_backup::tree::facts::gather().unwrap();
        // The mount table names the volume's node, not udev's link to it.
        let m = f.mounts.iter().find(|m| m.target == at).unwrap();
        let on = f.devices(&m.fstype, &m.source, Some(&m.devno));
        check(
            &format!(
                "the volume {k} ({} is {on:?}) on its pool's disks: {:?}, on none: {:?}",
                m.source,
                f.disks_of.get(&k),
                f.elsewhere
            ),
            !Path::new("/sys/class/block")
                .join(&k)
                .join("device")
                .exists()
                && on == [k.clone()]
                && f.disks_of.get(&k) == Some(&Vec::new())
                && f.volume_pools.get(&k) == Some(&[pool.clone()].into())
                && !f.elsewhere.contains(&k),
        );
        sh(&["umount", &at]);
        println!("zfs_root-child: ok");
    }

    /// A node's line without its inode number.
    fn strip_ino(v: &str) -> String {
        let w: Vec<&str> = v.split(' ').collect();
        match w.iter().position(|x| *x == "ino") {
            Some(i) => [&w[..i], &w[i + 2..]].concat().join(" "),
            None => v.to_string(),
        }
    }

    /// What differs between two node maps.
    fn diff(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<String> {
        let mut out = Vec::new();
        for (k, v) in a {
            match b.get(k) {
                None => out.push(format!("{k} missing")),
                Some(w) if w != v => out.push(format!("{k}: {v} / {w}")),
                Some(_) => {}
            }
        }
        for k in b.keys() {
            if !a.contains_key(k) {
                out.push(format!("{k} extra"));
            }
        }
        out
    }
}
