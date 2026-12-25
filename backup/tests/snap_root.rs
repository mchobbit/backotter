//! As root only (a plain `main`, as `tree_root`: `ns::enter` needs one
//! thread).  In a child process with its own namespace, a btrfs on a loop
//! device (a sparse file in the namespace's tmpfs) stands for the system's:
//! its top level is the tree's `/` with a nested subvolume (`home`) and
//! one nested in that (`home/c`), and the subvolume `srv` its own entry.
//! The snapshots are listed (`snap/btrfs.rs`), made (`snap/btrfs_live.rs`):
//! read-only, as `.bko-backup-snap/<stamp>/<subvolid>` in folders of
//! root's closed to others, the top level's root directory's times put
//! back; the tree built from their views; then every node of the tree
//! compared with the live file system's as it was when the snapshots were
//! made (the same type, mode, owner, size, mtime, inode and link count;
//! what the live system wrote after them not in the tree); then the
//! release (nothing of the run's left: no snapshot, no folder, no mount).
//! Last, the btrfs with a second device: both among the machine's facts
//! (tree/facts.rs).

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod linux {
    use bko_backup::config::Room;
    use bko_backup::ns;
    use bko_backup::snap::{self, btrfs_live::Made};
    use bko_backup::tree::build::{Options, Tree};
    use bko_backup::tree::{Entry, Origin, Plan};
    use std::collections::BTreeMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CHILD: &str = "BKO_BACKUP_SNAP_TEST_CHILD";
    const S: &str = "/run/bko-backup/s";

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("snap_root: not root, skipped");
            return;
        }
        if !["mkfs.btrfs", "btrfs", "losetup"]
            .iter()
            .all(|t| bko_backup::tool::which(t).is_some())
        {
            println!("snap_root: no btrfs-progs or losetup here, skipped");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = Command::new(exe).env(CHILD, "1").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("snap_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!info.contains("/run/bko-backup/"), "{info}");
        println!("snap_root: ok ({} checks)", text.matches("check: ").count());
    }

    fn sh(args: &[&str]) -> String {
        let out = Command::new(args[0]).args(&args[1..]).output().unwrap();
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

    /// The loop device, detached however the child ends (it is the host's).
    struct Loop(String);

    impl Drop for Loop {
        fn drop(&mut self) {
            for m in mounts_under("/run/bko-backup").iter().rev() {
                let _ = Command::new("umount").args(["-l", m]).status();
            }
            let _ = Command::new("losetup").args(["-d", &self.0]).status();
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
                format!(" {:?}", std::fs::read(&p).unwrap())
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

    #[allow(clippy::too_many_lines, reason = "one btrfs, one run, in order")]
    fn child() {
        ns::enter().unwrap();
        std::fs::create_dir_all(S).unwrap();
        let img = format!("{S}/btrfs.img");
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(320 << 20).unwrap();
        drop(f);
        let dev = sh(&["losetup", "--find", "--show", &img]);
        let _guard = Loop(dev.clone());
        let name = dev.trim_start_matches("/dev/").to_string();
        sh(&["mkfs.btrfs", "-q", "-f", &dev]);
        let uuid = sh(&[
            "blkid",
            "-c",
            "/dev/null",
            "-o",
            "value",
            "-s",
            "UUID",
            &dev,
        ]);
        // The system's mounts: the top level at S/root, srv at S/root/srv.
        let root = format!("{S}/root");
        std::fs::create_dir_all(&root).unwrap();
        sh(&["mount", "-o", "subvolid=5", &dev, &root]);
        sh(&["btrfs", "subvolume", "create", &format!("{root}/home")]);
        sh(&["btrfs", "subvolume", "create", &format!("{root}/home/c")]);
        sh(&["btrfs", "subvolume", "create", &format!("{root}/srv")]);
        std::fs::create_dir(format!("{root}/etc")).unwrap();
        std::fs::write(format!("{root}/etc/hostname"), b"snap\n").unwrap();
        std::fs::write(format!("{root}/home/file"), b"home").unwrap();
        std::fs::hard_link(format!("{root}/home/file"), format!("{root}/home/link")).unwrap();
        std::fs::write(format!("{root}/home/c/file"), b"c").unwrap();
        std::fs::write(format!("{root}/srv/data"), b"srv").unwrap();
        std::os::unix::fs::symlink("data", format!("{root}/srv/sym")).unwrap();
        sh(&["chown", "1000:1000", &format!("{root}/home/file")]);
        std::fs::set_permissions(
            format!("{root}/home/c"),
            std::fs::Permissions::from_mode(0o750),
        )
        .unwrap();
        sh(&[
            "touch",
            "-d",
            "2001-02-03 04:05:06",
            &format!("{root}/home/file"),
        ]);
        sh(&["touch", "-d", "2003-04-05 06:07:08", &root]);
        let srv = format!("{root}/srv");
        sh(&["mount", "-o", "subvol=/srv", &dev, &srv]);
        let ids: BTreeMap<String, u64> = sh(&["btrfs", "subvolume", "list", &root])
            .lines()
            .filter_map(|l| {
                let w: Vec<&str> = l.split_whitespace().collect();
                Some((String::from(*w.last()?), w.get(1)?.parse().ok()?))
            })
            .collect();
        check("three subvolumes", ids.len() == 3);
        let layout = bko_holt::json::parse(&format!(
            r#"{{"storage": {{
                "btrfs": [{{"uuid": "{uuid}", "devices": ["{name}"], "subvolumes": [
                    {{"id": {h}, "path": "<FS_TREE>/home"}},
                    {{"id": {c}, "path": "<FS_TREE>/home/c"}},
                    {{"id": {s}, "path": "<FS_TREE>/srv"}}]}}],
                "mounts": [
                    {{"target": "{root}", "device": "{name}", "root": "/", "fstype": "btrfs", "super_options": "rw,subvolid=5,subvol=/", "size_bytes": 335544320}},
                    {{"target": "{srv}", "device": "{name}", "root": "/srv", "fstype": "btrfs", "super_options": "rw,subvolid={s},subvol=/srv", "size_bytes": 335544320}}]}}}}"#,
            h = ids["home"],
            c = ids["home/c"],
            s = ids["srv"],
        ))
        .unwrap();
        let entry = |path: &str, from: &str, subvol: &str| Entry {
            path: path.into(),
            fstype: "btrfs".into(),
            source: dev.clone(),
            device: Some(name.clone()),
            subvol: Some(subvol.into()),
            origin: Origin::Live { from: from.into() },
        };
        let plan = Plan {
            entries: vec![entry("/", &root, "/"), entry("/srv", &srv, "/srv")],
            said: Vec::new(),
        };
        let facts = snap::Facts {
            btrfs: [(
                uuid.to_ascii_lowercase(),
                snap::btrfs::Facts {
                    usage: Some(snap::btrfs::Usage {
                        size: 100,
                        unallocated: 50,
                        data_free: 0,
                    }),
                    carriers: Some(vec![name.clone()]),
                    held: None,
                },
            )]
            .into(),
            swap_files: Vec::new(),
            zfs: snap::zfs::Facts::default(),
            lvm: snap::lvm::Facts::default(),
        };
        let sp = snap::plan(&layout, &plan, &facts, &Room::default());
        check(
            &format!("one btrfs snapshotted: {:?}", sp.said),
            sp.groups.len() == 1,
        );
        let snap::Group::Btrfs(p) = &sp.groups[0] else {
            panic!("{:?}", sp.groups);
        };
        let mut binds: Vec<String> = p
            .binds
            .iter()
            .map(|b| format!("{} {} {}", b.path, b.subvol, b.entry))
            .collect();
        binds.sort();
        check(
            &format!("binds {binds:?}"),
            binds
                == [
                    "/  true",
                    "/home home false",
                    "/home/c home/c false",
                    "/srv srv true",
                ],
        );
        check("the top level a source", p.top_sources == ["/"]);
        check(
            "the capture table",
            snap::capture(&sp, None, &std::collections::BTreeSet::new())
                .iter()
                .all(|c| c.how == bko_backup::system::How::Snapshot),
        );

        // What the live system has right before the snapshots.
        let live_root = nodes(Path::new(&root));
        let live_home = nodes(&Path::new(&root).join("home"));
        let live_c = nodes(&Path::new(&root).join("home/c"));
        let live_srv = nodes(Path::new(&srv));
        let top_before = std::fs::metadata(&root).unwrap();

        let stamp = bko_backup::store::log_stamp(1_766_300_000);
        let mut made = Made::default();
        let mut taken = snap::Taken::default();
        let mut said = Vec::new();
        made.take(0, p, &stamp, &mut taken, &mut |l| said.push(l.to_string()))
            .unwrap();
        check(&format!("said {said:?}"), said.len() == 1);
        // The live system writes on.
        std::fs::write(format!("{root}/etc/hostname"), b"changed\n").unwrap();
        std::fs::write(format!("{root}/home/new"), b"new").unwrap();
        std::fs::write(format!("{srv}/later"), b"later").unwrap();

        // The folders and snapshots, as the sweep knows them.
        let top = "/run/bko-backup/btrfs/0";
        let folder = format!("{top}/.bko-backup-snap");
        for d in [folder.clone(), format!("{folder}/{stamp}")] {
            let m = std::fs::symlink_metadata(&d).unwrap();
            check(
                &format!("{d}: root's, 0700"),
                m.is_dir() && m.uid() == 0 && m.mode() & 0o7777 == 0o700,
            );
        }
        let mut names: Vec<u64> = std::fs::read_dir(format!("{folder}/{stamp}"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().parse().unwrap())
            .collect();
        names.sort_unstable();
        let mut want = vec![5, ids["home"], ids["home/c"], ids["srv"]];
        want.sort_unstable();
        check(&format!("snapshots {names:?}"), names == want);
        for id in &names {
            let s = format!("{folder}/{stamp}/{id}");
            check(
                &format!("{s}: a subvolume"),
                std::fs::metadata(&s).unwrap().ino() == 256,
            );
            let ro = sh(&["btrfs", "property", "get", "-ts", &s, "ro"]);
            check(&format!("{s}: read-only ({ro})"), ro == "ro=true");
        }
        // The top level's snapshot: its root's times as before the run's
        // folder was made in it.
        let top_snap = std::fs::metadata(format!("{folder}/{stamp}/5")).unwrap();
        check(
            "the top level's root mtime kept",
            top_snap.mtime() == top_before.mtime()
                && top_snap.mtime_nsec() == top_before.mtime_nsec(),
        );
        check(
            "its mode and owner",
            top_snap.mode() == top_before.mode() && top_snap.uid() == top_before.uid(),
        );
        check(
            "the views: two entries, two nested",
            taken.entries.len() == 2 && taken.nested.len() == 2,
        );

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
            &format!("the tree built from snapshots: {lines:?}"),
            t.built.iter().filter(|b| b.how == "snapshot").count() == 2
                && t.built.iter().filter(|b| b.how == "nested").count() == 2,
        );
        let tp = t.dir.clone();
        let mut in_tree = nodes(&tp);
        // The run's folder, empty in the top level's snapshot, is
        // excluded from the backup (run::excludes).
        let excl = run_excludes(&sp);
        check(
            &format!("excluded {excl:?}"),
            excl.contains(&"/.bko-backup-snap".to_string()),
        );
        in_tree.retain(|k, _| !k.starts_with("./.bko-backup-snap"));
        let mut live = live_root.clone();
        live.retain(|k, _| !k.starts_with("./.bko-backup-snap"));
        // The root's own node: its ctime aside (not compared), the same.
        check(
            &format!(
                "/ the same nodes as the live read: {:?}",
                diff(&live, &in_tree)
            ),
            diff(&live, &in_tree).is_empty(),
        );
        for (p, l) in [
            ("home", &live_home),
            ("home/c", &live_c),
            ("srv", &live_srv),
        ] {
            let got = nodes(&tp.join(p));
            check(
                &format!("/{p} the same nodes as the live read: {:?}", diff(l, &got)),
                diff(l, &got).is_empty(),
            );
        }
        check(
            "the live system's writes after the snapshots not in the tree",
            std::fs::read(tp.join("etc/hostname")).unwrap() == b"snap\n"
                && !tp.join("home/new").exists()
                && !tp.join("srv/later").exists(),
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
            out.iter().any(|l| l.contains("4 snapshots removed")),
        );
        check("again: nothing", made.release().is_empty());
        let left: Vec<String> = sh(&["btrfs", "subvolume", "list", &root])
            .lines()
            .map(str::to_string)
            .collect();
        check(&format!("no snapshot left: {left:?}"), left.len() == 3);
        check(
            "no folder left",
            !Path::new(&format!("{root}/.bko-backup-snap")).exists(),
        );
        check(
            "no mount of the run's left",
            mounts_under("/run/bko-backup")
                .iter()
                .all(|m| m.starts_with(S)),
        );

        // A btrfs whose UUID a second device carries (a copy): read live.
        let mut f2 = facts.clone();
        if let Some(b) = f2.btrfs.values_mut().next() {
            b.carriers = Some(vec![name.clone(), "loop99".into()]);
        }
        let sp2 = snap::plan(&layout, &plan, &f2, &Room::default());
        check(
            &format!("a copy's UUID: read live {:?}", sp2.said),
            sp2.groups.is_empty() && sp2.said.iter().any(|s| s.contains("loop99")),
        );
        // A failure while making (the stamp folder there already): what
        // was made is taken away.
        let mut m2 = Made::default();
        let mut tk = snap::Taken::default();
        let _ = std::fs::create_dir_all(format!("{root}/.bko-backup-snap/{stamp}"));
        std::fs::set_permissions(
            format!("{root}/.bko-backup-snap"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let e = m2.take(0, p, &stamp, &mut tk, &mut |_| {}).unwrap_err();
        check(&format!("refused: {e}"), e.contains("File exists"));
        let _ = m2.release();
        std::fs::remove_dir(format!("{root}/.bko-backup-snap/{stamp}")).unwrap();
        std::fs::remove_dir(format!("{root}/.bko-backup-snap")).unwrap();
        // A folder there that others can enter: refused, left alone.
        std::fs::create_dir(format!("{root}/.bko-backup-snap")).unwrap();
        std::fs::set_permissions(
            format!("{root}/.bko-backup-snap"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let mut m3 = Made::default();
        let e = m3.take(0, p, &stamp, &mut tk, &mut |_| {}).unwrap_err();
        check(&format!("refused: {e}"), e.contains("closed to others"));
        let _ = m3.release();
        check(
            "the other folder left alone",
            Path::new(&format!("{root}/.bko-backup-snap")).is_dir(),
        );
        std::fs::remove_dir(format!("{root}/.bko-backup-snap")).unwrap();
        // The btrfs grown onto a second device (QA 8): the machine's facts
        // name both, whichever of them a mount names.
        let img2 = format!("{S}/btrfs2.img");
        let f = std::fs::File::create(&img2).unwrap();
        f.set_len(320 << 20).unwrap();
        drop(f);
        let dev2 = sh(&["losetup", "--find", "--show", &img2]);
        let _guard2 = Loop(dev2.clone());
        sh(&["btrfs", "device", "add", "-f", &dev2, &root]);
        let mut both = vec![name, dev2.trim_start_matches("/dev/").to_string()];
        both.sort();
        let f = bko_backup::tree::facts::gather().unwrap();
        check(
            &format!("its devices {both:?}: {:?}", f.members),
            both.iter().all(|d| f.members.get(d) == Some(&both))
                && f.devices("btrfs", &dev, None) == both,
        );
        println!("snap_root-child: ok");
    }

    fn run_excludes(sp: &snap::SnapPlan) -> Vec<String> {
        let (globs, _) = bko_backup::run::excludes(
            &[],
            Path::new("/var/cache/backotter/rustic"),
            Path::new("/nonexistent"),
            &sp.top_level_paths(),
        );
        globs
            .iter()
            .filter_map(|g| match g {
                bko_backup::rustic::Glob::Whole(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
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
