//! As root only (a plain `main`, as `zfs_root`: `ns::enter` needs one
//! thread), on a machine with LVM and device-mapper's snapshot and thin
//! targets, with `BKO_BACKUP_TEST_HOLT` naming a bko-holt (its
//! `ro-mount`).  In a child process with its own namespace, a volume group
//! of its own (`bkobb8l<pid>`) on a loop device (a sparse file in the
//! namespace's tmpfs) stands for the system's: an ext4 root LV, an XFS
//! `/home` LV, a thin LV in a thin pool at `/srv`, and a small ext4 LV at
//! `/small`.  The layout is the real dump's (`bko_holt::dump_layout`), the
//! facts the machine's (`lvm_live::facts`), the snapshots listed
//! (`snap/lvm.rs`: one group of four), made (`snap/lvm_live.rs`:
//! `lvcreate --snapshot`, read-only, tagged, activation skipped, each
//! mounted by `bko-holt ro-mount`); a second dump compared with the first
//! finds nothing (the run's own LVs, `snapshotN`, `-real`/`-cow`, the
//! throwaway replay snapshot and the thin pool's `transaction_id` left
//! out), and an LV made between the dump and the snapshots is a
//! difference (F5); the tree built from the views; every node of it
//! compared with the live file systems' as they were when the snapshots
//! were made (type, mode, owner, size, mtime, inode, link count, contents;
//! a file's xattrs and ACL where getfattr is installed); what the live
//! system wrote after them not in the tree.  Then the watch: the small
//! LV's snapshot overflowed by writes (F6), the thin pool written to its
//! ceiling (F13, the live writes all succeed): the halt flag set, a call
//! it watches stopped, both named; the release (no snapshot, no view, no
//! throwaway snapshot left); a pool over 70% read live; a name of the
//! run's there already refused, left alone.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
#[allow(clippy::many_single_char_names, reason = "short-lived test values")]
mod linux {
    use bko_backup::config::Room;
    use bko_backup::ns;
    use bko_backup::snap::{self, lvm, lvm_live::Made};
    use bko_backup::tree::build::{Options, Tree};
    use bko_backup::tree::{Entry, Origin, Plan};
    use std::collections::BTreeMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const CHILD: &str = "BKO_BACKUP_LVM_TEST_CHILD";
    const S: &str = "/run/bko-backup/s";

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("lvm_root: not root, skipped");
            return;
        }
        let Some(holt) = std::env::var_os("BKO_BACKUP_TEST_HOLT") else {
            println!("lvm_root: BKO_BACKUP_TEST_HOLT is not set, skipped");
            return;
        };
        if ![
            "lvcreate",
            "lvs",
            "vgcreate",
            "losetup",
            "mount",
            "mkfs.ext4",
            "mkfs.xfs",
        ]
        .iter()
        .all(|t| bko_backup::tool::which(t).is_some())
        {
            println!("lvm_root: no LVM, losetup or mkfs here, skipped");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = Command::new(exe)
            .env(CHILD, "1")
            .env("BKO_BACKUP_TEST_HOLT", holt)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && text.contains("lvm_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!info.contains("/run/bko-backup/"), "{info}");
        let vg = vg_name(out_pid(&text));
        let vgs = sh(&["vgs", "--noheadings", "-o", "vg_name"]);
        assert!(!vgs.lines().any(|v| v.trim() == vg), "{vgs}");
        let dm = sh(&["dmsetup", "ls"]);
        assert!(
            !dm.lines()
                .any(|l| l.starts_with(&vg) || l.starts_with("bko-holt-")),
            "{dm}"
        );
        for l in text.lines().filter(|l| {
            l.contains("xattrs")
                || l.contains("refused")
                || l.contains("F5")
                || l.contains("F6")
                || l.contains("F13")
        }) {
            println!("{}", l.chars().take(300).collect::<String>());
        }
        println!("lvm_root: ok ({} checks)", text.matches("check: ").count());
    }

    fn vg_name(pid: u32) -> String {
        format!("bkobb8l{pid}")
    }

    fn out_pid(text: &str) -> u32 {
        text.lines()
            .find_map(|l| l.strip_prefix("pid: "))
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(0)
    }

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(args[0])
            .args(&args[1..])
            .env("LVM_SUPPRESS_FD_WARNINGS", "1")
            .output()
            .unwrap()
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

    /// The VG removed and the loop device detached, however the child
    /// ends (they are the host's).
    struct Vg {
        name: String,
        dev: String,
    }

    impl Drop for Vg {
        fn drop(&mut self) {
            for m in mounts_under("/run/bko-backup").iter().rev() {
                let _ = Command::new("umount").args(["-l", m]).status();
            }
            std::thread::sleep(Duration::from_millis(500));
            let _ = Command::new("vgremove")
                .args(["-f", "-y", &self.name])
                .env("LVM_SUPPRESS_FD_WARNINGS", "1")
                .output();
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
                    "{:o} {}:{} {} {}.{} ino {} links {} blocks {}{body}",
                    m.mode(),
                    m.uid(),
                    m.gid(),
                    if m.is_dir() { 0 } else { m.size() },
                    m.mtime(),
                    m.mtime_nsec(),
                    m.ino(),
                    m.nlink(),
                    if m.is_file() { m.blocks() } else { 0 },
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
    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15 ^ seed;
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

    /// The kernel name (`dm-N`) of VG's LV.
    fn kname(vg: &str, lv: &str) -> String {
        std::fs::canonicalize(format!("/dev/{vg}/{lv}"))
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    fn dump() -> bko_holt::json::Value {
        let text = bko_holt::dump_layout(&bko_holt::DumpRequest {
            compact: true,
            ..Default::default()
        })
        .unwrap();
        bko_holt::json::parse(&text).unwrap()
    }

    /// The thin pool's data, in hundredths of a percent.
    fn pool_data(vg: &str) -> u32 {
        lvm::pct(&sh(&[
            "lvs",
            "--noheadings",
            "-o",
            "data_percent",
            &format!("{vg}/pool"),
        ]))
        .unwrap()
    }

    fn write_sync(p: &str, b: &[u8]) {
        use std::io::Write;
        let mut f = std::fs::File::create(p).unwrap();
        f.write_all(b).unwrap();
        f.sync_all().unwrap();
    }

    #[allow(clippy::too_many_lines, reason = "one VG, one run, in order")]
    fn child() {
        println!("pid: {}", std::process::id());
        let holt = PathBuf::from(std::env::var_os("BKO_BACKUP_TEST_HOLT").unwrap());
        ns::enter().unwrap();
        std::fs::create_dir_all(S).unwrap();
        let img = format!("{S}/lvm.img");
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(1280 << 20).unwrap();
        drop(f);
        let dev = sh(&["losetup", "--find", "--show", &img]);
        let vg = vg_name(std::process::id());
        let _guard = Vg {
            name: vg.clone(),
            dev: dev.clone(),
        };
        sh(&["vgcreate", "-q", &vg, &dev]);
        let lv = |n: &str| format!("{vg}/{n}");
        sh(&["lvcreate", "-q", "-y", "-n", "root", "-L", "200M", &vg]);
        sh(&["lvcreate", "-q", "-y", "-n", "home", "-L", "320M", &vg]);
        sh(&["lvcreate", "-q", "-y", "-n", "small", "-L", "40M", &vg]);
        sh(&[
            "lvcreate",
            "-q",
            "-y",
            "--type",
            "thin-pool",
            "-n",
            "pool",
            "-L",
            "240M",
            &vg,
        ]);
        sh(&[
            "lvcreate",
            "-q",
            "-y",
            "-n",
            "srv",
            "-V",
            "400M",
            "--thinpool",
            "pool",
            &vg,
        ]);
        for (n, fs) in [("root", "ext4"), ("small", "ext4"), ("srv", "ext4")] {
            sh(&[&format!("mkfs.{fs}"), "-q", &format!("/dev/{}", lv(n))]);
        }
        sh(&["mkfs.xfs", "-q", &format!("/dev/{}", lv("home"))]);
        let root = format!("{S}/root");
        std::fs::create_dir(&root).unwrap();
        sh(&["mount", &format!("/dev/{}", lv("root")), &root]);
        for (n, at) in [("home", "/home"), ("srv", "/srv"), ("small", "/small")] {
            let p = format!("{root}{at}");
            std::fs::create_dir(&p).unwrap();
            sh(&["mount", &format!("/dev/{}", lv(n)), &p]);
        }
        // Contents.
        std::fs::create_dir(format!("{root}/etc")).unwrap();
        std::fs::write(format!("{root}/etc/hostname"), b"lvm\n").unwrap();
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
        // A sparse file: a hole between two written blocks.
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = std::fs::File::create(format!("{root}/srv/sparse")).unwrap();
            f.write_all(b"head").unwrap();
            f.seek(SeekFrom::Start(64 << 20)).unwrap();
            f.write_all(b"tail").unwrap();
        }
        std::fs::write(format!("{root}/small/kept"), b"small").unwrap();
        let tagged = bko_backup::tool::which("setfattr").is_some()
            && bko_backup::tool::which("setfacl").is_some();
        if tagged {
            for f in ["home/file", "etc/hostname", "srv/sparse"] {
                sh(&[
                    "setfattr",
                    "-n",
                    "user.bko",
                    "-v",
                    "kept",
                    &format!("{root}/{f}"),
                ]);
                sh(&["setfacl", "-m", "u:1234:r", &format!("{root}/{f}")]);
            }
        }
        sh(&["touch", "-d", "2003-04-05 06:07:08", &root]);
        // An orphan on root: open and unlinked while its snapshot is made
        // (the snapshot's ext4 has an orphan to clean: ro-mount replays
        // into a throwaway snapshot of it).
        let orphan = std::fs::File::create(format!("{root}/orphan")).unwrap();
        std::fs::remove_file(format!("{root}/orphan")).unwrap();
        sh(&["sync"]);

        // The layout and the tree's entries, as a run has them.
        let layout = dump();
        let entry = |path: &str, fstype: &str, n: &str, from: &str| Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: format!("/dev/mapper/{}", snap::lvm_live::dm_name(&vg, n)),
            device: Some(kname(&vg, n)),
            subvol: None,
            origin: Origin::Live { from: from.into() },
        };
        let plan = Plan {
            entries: vec![
                entry("/", "ext4", "root", &root),
                entry("/home", "xfs", "home", &format!("{root}/home")),
                entry("/small", "ext4", "small", &format!("{root}/small")),
                entry("/srv", "ext4", "srv", &format!("{root}/srv")),
            ],
            said: Vec::new(),
        };
        let vgs = snap::lvm_vgs(&layout, &plan.entries);
        check(&format!("the VGs wanted {vgs:?}"), vgs == [vg.clone()]);
        let lf = snap::lvm_live::facts(&vgs);
        check(
            &format!("the facts read {lf:?}"),
            lf.vgs
                .get(&vg)
                .is_some_and(|v| v.extent == 4 << 20 && v.free > 20)
                && lf
                    .lvs
                    .get(&lv("srv"))
                    .is_some_and(|l| l.segtype == "thin" && l.pool == "pool")
                && lf
                    .lvs
                    .get(&lv("pool"))
                    .is_some_and(|l| l.data.is_some() && l.meta.is_some())
                && lf
                    .lvs
                    .get(&lv("root"))
                    .is_some_and(|l| l.segtype == "linear"),
        );
        let facts = snap::Facts {
            lvm: lf.clone(),
            ..snap::Facts::default()
        };
        let sp = snap::plan(&layout, &plan, &facts, &Room::default());
        check(
            &format!("one VG snapshotted: {:?} {:?}", sp.groups, sp.said),
            sp.groups.len() == 1 && sp.said.is_empty(),
        );
        let snap::Group::Lvm(p) = &sp.groups[0] else {
            panic!("{:?}", sp.groups);
        };
        check(
            &format!("its LVs {:?}", p.snaps),
            p.paths() == ["/", "/home", "/small", "/srv"]
                && p.snaps[0].how == lvm::How::Classic { extents: 5 }
                && p.snaps[1].how == lvm::How::Classic { extents: 8 }
                && p.snaps[2].how == lvm::How::Classic { extents: 1 }
                && p.snaps[3].how == lvm::How::Thin { pool: lv("pool") },
        );
        let table: Vec<String> = snap::capture(&sp, None, &std::collections::BTreeSet::new())
            .iter()
            .map(|c| format!("{} {}", c.path, c.how.as_str()))
            .collect();
        check(
            &format!("the capture table {table:?}"),
            table.iter().all(|t| t.ends_with(" snapshot")) && table.len() == 4,
        );

        // What the live system has right before the snapshots.
        let live_of = |n: &str| nodes(&Path::new(&root).join(n));
        let before: BTreeMap<&str, BTreeMap<String, String>> = ["", "home", "small", "srv"]
            .into_iter()
            .map(|n| (n, live_of(n)))
            .collect();
        let x_before: Vec<Option<String>> = ["home/file", "etc/hostname", "srv/sparse"]
            .iter()
            .map(|f| xattrs(&Path::new(&root).join(f)))
            .collect();

        let stamp = bko_backup::store::log_stamp(1_766_300_000);
        let mut made = Made::default();
        let mut taken = snap::Taken::default();
        let mut said = Vec::new();
        made.take(p, &stamp, &holt.as_path().into(), &mut taken, &mut |l| {
            said.push(l.to_string());
        })
        .unwrap();
        drop(orphan);
        check(&format!("said {said:?}"), said.len() == 4);
        let ours = sh(&[
            "lvs",
            "--noheadings",
            "--separator",
            "|",
            "-o",
            "lv_name,lv_attr,lv_tags,origin",
            &vg,
        ]);
        let mine: Vec<&str> = ours
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("bko-backup-"))
            .collect();
        check(
            &format!("four snapshots, read-only, tagged, skipped by activation: {mine:?}"),
            mine.len() == 4
                && mine.iter().all(|l| {
                    let f: Vec<&str> = l.split('|').collect();
                    bko_backup::sweep::is_our_lv(f[0])
                        && f[1].chars().nth(1) == Some('r')
                        && f[1].chars().nth(9) == Some('k')
                        && f[2] == "bko-backup"
                        && !f[3].is_empty()
                }),
        );
        check(
            "four views, each a snapshot's",
            taken.entries.len() == 4 && taken.entries.values().all(|v| v.snapshot && v.root == "/"),
        );
        for (path, v) in &taken.entries {
            let m = mounts_under(snap::lvm_live::VIEW_DIR);
            check(&format!("{path}'s view mounted"), m.contains(&v.at));
        }
        // The second dump: the run's own things are no difference.
        let again = dump();
        let d = snap::shape::differences(
            &snap::shape::shape(&layout),
            &snap::shape::shape(&again),
            None,
        );
        check(&format!("the second dump the same: {d:?}"), d.is_empty());
        // F5: an LV made between the dump and the snapshots is one.
        sh(&["lvcreate", "-q", "-y", "-n", "f5", "-L", "8M", &vg]);
        let d = snap::shape::differences(
            &snap::shape::shape(&layout),
            &snap::shape::shape(&dump()),
            None,
        );
        check(
            &format!("F5: an LV made since the dump is a difference: {d:?}"),
            d.iter().any(|l| l == &format!("lv {vg}/f5 was made")),
        );
        sh(&["lvremove", "-q", "-y", &lv("f5")]);
        // The watch, quick for the test.
        made.watch(90, Duration::from_millis(300));

        // The live system writes on.
        std::fs::write(format!("{root}/etc/hostname"), b"changed\n").unwrap();
        std::fs::write(format!("{root}/home/new"), b"new").unwrap();
        std::fs::write(format!("{root}/srv/new"), b"new").unwrap();
        std::fs::write(format!("{root}/small/new"), b"new").unwrap();
        sh(&["sync"]);

        // The tree from the views.
        let tree_plan = snap::apply(&plan, &taken);
        let o = Options {
            tree: PathBuf::from("/run/bko-backup/tree"),
            hint_dir: PathBuf::from("/run/bko-backup/hint"),
            holt: holt.clone().into(),
        };
        let mut lines = Vec::new();
        let mut t = Tree::build(&tree_plan, &o, &mut |l| lines.push(l.to_string())).unwrap();
        check(
            &format!("the tree built from the snapshots: {lines:?}"),
            t.built.iter().filter(|b| b.how == "snapshot").count() == 4,
        );
        check(
            "each said bound from its snapshot",
            lines
                .iter()
                .filter(|l| l.contains("bound from its snapshot (/dev/mapper/"))
                .count()
                == 4,
        );
        let tp = t.dir.clone();
        for (n, l) in &before {
            let got = nodes(&tp.join(n));
            // The tree's / holds the mount points of the others: compare
            // each file system's own nodes.
            let (mut l, mut got) = (l.clone(), got);
            if n.is_empty() {
                for m in [&mut l, &mut got] {
                    m.retain(|k, _| {
                        !["./home/", "./srv/", "./small/"]
                            .iter()
                            .any(|p| k.starts_with(p))
                    });
                }
            }
            check(
                &format!("/{n} the same nodes as the live read: {:?}", diff(&l, &got)),
                diff(&l, &got).is_empty(),
            );
        }
        check("the orphan not in the tree", !tp.join("orphan").exists());
        if tagged {
            for (i, f) in ["home/file", "etc/hostname", "srv/sparse"]
                .iter()
                .enumerate()
            {
                let x = xattrs(&tp.join(f));
                check(
                    &format!("{f}: xattrs and ACL the same: {x:?}"),
                    x == x_before[i]
                        && x.as_deref().is_some_and(|x| {
                            x.contains("user.bko") && x.contains("system.posix_acl_access")
                        }),
                );
            }
        } else {
            println!("lvm_root: no setfattr/setfacl/getfattr here: xattrs not compared");
        }
        check(
            "the live system's writes after the snapshots not in the tree",
            std::fs::read(tp.join("etc/hostname")).unwrap() == b"lvm\n"
                && !tp.join("home/new").exists()
                && !tp.join("srv/new").exists()
                && !tp.join("small/new").exists(),
        );
        check(
            "the tree is read-only",
            std::fs::write(tp.join("etc/x"), b"x").is_err(),
        );
        let _ = t.release();
        check("no halt yet", !snap::lvm_live::HALT.load(Ordering::SeqCst));

        // F6: the small LV's snapshot (one extent) overflowed by writes.
        write_sync(&format!("{root}/small/big"), &noise(12 << 20, 6));
        // F13: the thin pool written to its ceiling, its writes all taken.
        let start = pool_data(&vg);
        let mut n = 0;
        while pool_data(&vg) < 9100 {
            assert!(n < 64, "the pool didn't fill: {}", pool_data(&vg));
            write_sync(&format!("{root}/srv/fill{n}"), &noise(4 << 20, n));
            n += 1;
        }
        check(
            &format!(
                "F13: the pool from {} to {}, the live writes all taken",
                lvm::shown_pct(start),
                lvm::shown_pct(pool_data(&vg))
            ),
            true,
        );
        // The watch looks at the full pool: the flag, up since F6, goes up
        // again after each look, and the second one began after the first.
        for _ in 0..2 {
            snap::lvm_live::HALT.store(false, Ordering::SeqCst);
            let from = Instant::now();
            while !snap::lvm_live::HALT.load(Ordering::SeqCst) {
                assert!(from.elapsed() < Duration::from_secs(120), "no look");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // A call the halt flag watches (rustic-bko's backup) is stopped.
        let halted = std::thread::scope(|s| {
            let argv = vec!["-c".to_string(), "exec sleep 60".to_string()];
            let red = bko_backup::rustic::redact::Redactor::new();
            let h = s.spawn(move || {
                bko_backup::rustic::exec::run(
                    &bko_backup::rustic::exec::Call {
                        exe: &"/bin/sh".into(),
                        argv: &argv,
                        env: &[],
                        stdout_max: 10,
                        timeout: Some(Duration::from_secs(120)),
                        redactor: &red,
                        stop: None,
                        halt: Some(&snap::lvm_live::HALT),
                        log: None,
                        kill: true,
                    },
                    &mut |_| {},
                )
                .unwrap()
                .end
            });
            h.join().unwrap()
        });
        check(
            &format!("the watch stopped the call: {halted:?}"),
            halted == bko_backup::rustic::exec::End::Halted,
        );
        let faults = made.faults();
        check(
            &format!("F6: the overflow named: {:?}", faults.overflowed),
            faults.overflowed.len() == 1
                && faults.overflowed[0].contains(&format!("of {} (/small)", lv("small"))),
        );
        check(
            &format!("F13: the ceiling named: {:?}", faults.ceiling),
            faults.ceiling.len() == 1
                && faults.ceiling[0].lv == lv("srv")
                && faults.ceiling[0].pool == lv("pool")
                && faults.ceiling[0].why.starts_with("its data is "),
        );

        // The release.
        let out = made.release();
        check(
            &format!("released {out:?}"),
            out.iter().any(|l| l == "LVM: 4 snapshots removed"),
        );
        check("again: nothing", made.release().is_empty());
        let left = sh(&["lvs", "--noheadings", "-a", "-o", "lv_name", &vg]);
        check(
            &format!("no snapshot left: {left:?}"),
            !left.contains("bko-backup-") && !left.contains("snapshot"),
        );
        check(
            "no view left",
            mounts_under("/run/bko-backup")
                .iter()
                .all(|m| m.starts_with(S)),
        );
        let start = Instant::now();
        while sh(&["dmsetup", "ls"]).contains("bko-holt-")
            && start.elapsed() < Duration::from_secs(10)
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        check(
            "no throwaway snapshot left",
            !sh(&["dmsetup", "ls"]).contains("bko-holt-"),
        );

        // The pool over 70% now: its LV read live, said.
        let f2 = snap::Facts {
            lvm: snap::lvm_live::facts(&vgs),
            ..snap::Facts::default()
        };
        let sp2 = snap::plan(&layout, &plan, &f2, &Room::default());
        check(
            &format!("a full pool: read live {:?}", sp2.said),
            sp2.said.iter().any(|s| {
                s.starts_with(&format!(
                    "LVM {} (/srv): read live: its thin pool {} is ",
                    lv("srv"),
                    lv("pool")
                ))
            }),
        );
        // A name of the run's there already: refused, left alone, nothing
        // else made.
        let stamp2 = bko_backup::store::log_stamp(1_766_300_100);
        let other = bko_backup::sweep::lv_name(&stamp2, 0);
        sh(&[
            "lvcreate",
            "-q",
            "-y",
            "--snapshot",
            "-l",
            "1",
            "-n",
            &other,
            &lv("root"),
        ]);
        let mut m2 = Made::default();
        let mut tk = snap::Taken::default();
        let e = m2
            .take(p, &stamp2, &holt.as_path().into(), &mut tk, &mut |_| {})
            .unwrap_err();
        check(&format!("refused: {e}"), e.contains("there already"));
        check("again: nothing to release", m2.release().is_empty());
        let left = sh(&["lvs", "--noheadings", "-o", "lv_name", &vg]);
        check(
            &format!("only the other left: {left:?}"),
            left.lines().filter(|l| l.contains("bko-backup-")).count() == 1
                && left.contains(&other),
        );
        sh(&["lvremove", "-q", "-y", &lv(&other)]);
        println!("lvm_root-child: ok");
    }
}
