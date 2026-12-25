//! As root only (a plain `main`, as `lvm_root`), on a machine with
//! device-mapper, losetup, mkfs.ext4 and filefrag: a drive that fails, and
//! what the checks make of it (`rustic/local.rs`).  In a child process
//! with its own namespace, an ext4 on a device-mapper device of its own
//! (`bkobdr<pid>`) over a loop device (a sparse file in the namespace's
//! tmpfs) holds a machine's folder with a repository: a real one, checked
//! by the driver, when a rustic-bko is named (`BKO_BACKUP_TEST_RUSTIC`, or
//! the first argument), else two made-up packs.  A pack stored with other
//! bytes than it was given: right from memory, found wrong by a check; a
//! bad sector (the device's `error` target) under the end of another: lost,
//! while the drive answers; that drive read-only, then gone: it doesn't
//! answer, and a check fails with no damage named.

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::ns;
    use bko_backup::rustic::local::{Drive, LocalDrive, PackRead};
    use bko_backup::rustic::{Backup, Cache, ReadData, Repo, Rustic};
    use std::collections::BTreeSet;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const CHILD: &str = "BKO_BACKUP_DRIVE_TEST_CHILD";
    const RUSTIC: &str = "BKO_BACKUP_TEST_RUSTIC";
    const S: &str = "/run/bko-backup/s";
    /// The drive's length, in 512-byte sectors (256 MiB).
    const SECTORS: u64 = (256 << 20) / 512;

    pub(super) fn main() {
        if std::env::var(CHILD).as_deref() == Ok("1") {
            child();
            return;
        }
        if bko_holt::sys::euid() != 0 {
            println!("drive_root: not root, skipped");
            return;
        }
        if ![
            "dmsetup",
            "losetup",
            "mount",
            "umount",
            "mkfs.ext4",
            "filefrag",
        ]
        .iter()
        .all(|t| bko_backup::tool::which(t).is_some())
        {
            println!("drive_root: no device-mapper, losetup, mkfs.ext4 or filefrag here, skipped");
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.env(CHILD, "1");
        let named = std::env::args().nth(1).filter(|a| a.starts_with('/'));
        if let Some(exe) = named {
            child.env(RUSTIC, exe);
        }
        let out = child.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        let pid = text
            .lines()
            .find_map(|l| l.strip_prefix("pid: "))
            .unwrap_or("?");
        let left = sh(&["dmsetup", "ls"]);
        assert!(!left.contains(&dm_name(pid)), "{left}\n{text}\n{err}");
        assert!(
            out.status.success() && text.contains("drive_root-child: ok"),
            "child: {}\n{text}\n{err}",
            out.status
        );
        print!("{text}");
        println!(
            "drive_root: ok ({} checks)",
            text.matches("check: ").count()
        );
    }

    fn dm_name(pid: &str) -> String {
        format!("bkobdr{pid}")
    }

    /// The tool NAME, wherever the caller's `PATH` leads.
    fn tool(name: &str) -> Command {
        Command::new(bko_backup::tool::which(name).unwrap_or_else(|| name.into()))
    }

    fn sh(args: &[&str]) -> String {
        let out = tool(args[0]).args(&args[1..]).output().unwrap();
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

    /// The device-mapper device over the loop device, both gone however the
    /// child ends (they are the host's).
    struct Dev {
        dm: String,
        under: String,
        top: String,
    }

    impl Drop for Dev {
        fn drop(&mut self) {
            for args in [
                &["umount", &self.top][..],
                &["dmsetup", "remove", "--retry", &self.dm],
                &["losetup", "-d", &self.under],
            ] {
                let _ = tool(args[0]).args(&args[1..]).status();
            }
        }
    }

    impl Dev {
        /// `dmsetup ACTION`, TABLE its standard input.
        fn table(&self, action: &str, table: &str) {
            let mut c = tool("dmsetup")
                .args([action, &self.dm])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(table.as_bytes()).unwrap();
            assert!(c.wait().unwrap().success(), "dmsetup {action}: {table}");
        }

        /// The drive whole, but for BAD: N sectors at FROM that can't be
        /// read.
        fn becomes(&self, bad: Option<(u64, u64)>) {
            let under = &self.under;
            let mut t = String::new();
            let (from, n) = bad.unwrap_or((SECTORS, 0));
            if from > 0 {
                t = format!("0 {from} linear {under} 0\n");
            }
            if n > 0 {
                t = format!("{t}{from} {n} error\n");
            }
            let end = from + n;
            if end < SECTORS {
                t = format!("{t}{end} {} linear {under} {end}\n", SECTORS - end);
            }
            self.table("load", &t);
            sh(&["dmsetup", "resume", &self.dm]);
        }
    }

    /// Where P's last extent lies on its drive: its first 512-byte sector
    /// and how many (`filefrag -v`: `0: 0.. 799: 270336.. 271135: 800:`).
    fn last_extent(p: &Path) -> (u64, u64) {
        let out = sh(&["filefrag", "-s", "-b512", "-v", p.to_str().unwrap()]);
        out.lines()
            .filter_map(|l| {
                let mut w = l.split(':');
                w.next()?.trim().parse::<u32>().ok()?;
                w.next()?;
                let from = w.next()?.split("..").next()?.trim().parse().ok()?;
                Some((from, w.next()?.trim().parse().ok()?))
            })
            .next_back()
            .unwrap_or_else(|| panic!("{out}"))
    }

    /// 16 bytes of the file IMG changed at AT; changed again, they are as
    /// they were.
    fn change(img: &str, at: u64) {
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(img)
            .unwrap();
        let mut b = [0u8; 16];
        f.seek(SeekFrom::Start(at)).unwrap();
        f.read_exact(&mut b).unwrap();
        for x in &mut b {
            *x ^= 0x55;
        }
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(&b).unwrap();
        f.sync_all().unwrap();
    }

    fn noise(seed: u64, len: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x.to_le_bytes()[3]
            })
            .collect()
    }

    /// The packs in REPO, by ID.
    fn packs(repo: &Path) -> BTreeSet<String> {
        let Ok(rd) = std::fs::read_dir(repo.join("data")) else {
            return BTreeSet::new();
        };
        rd.flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn pack_at(repo: &Path, id: &str) -> PathBuf {
        repo.join("data").join(&id[..2]).join(id)
    }

    /// REPO made with rustic-bko (EXE), or made up without it: the driver,
    /// and two data packs, each a run's own.
    fn repository(repo: &Path, exe: Option<PathBuf>) -> (Option<Rustic>, [String; 2]) {
        let sources = [noise(11, 300_000), noise(13, 300_000)];
        let Some(exe) = exe else {
            println!("no rustic-bko named: the packs are made up");
            let ids = sources.map(|b| {
                let id = bko_holt::bytes::sha256_hex(&b);
                let p = pack_at(repo, &id);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, b).unwrap();
                id
            });
            std::fs::write(repo.join("config"), b"{}").unwrap();
            return (None, ids);
        };
        let s = Path::new(S);
        let pw = s.join("password");
        std::fs::write(&pw, b"correct horse battery").unwrap();
        std::fs::set_permissions(&pw, std::fs::Permissions::from_mode(0o600)).unwrap();
        let tree = s.join("tree");
        std::fs::create_dir(&tree).unwrap();
        let repo_at = Repo::local(repo).unwrap();
        let r = Rustic::new(exe, &s.join("work"), pw, repo_at, Cache::None).unwrap();
        r.init().unwrap();
        let mut n = 0;
        let ids = sources.map(|b| {
            let before = packs(repo);
            n += 1;
            std::fs::write(tree.join(format!("f{n}")), b).unwrap();
            r.backup(&Backup {
                tree: tree.clone(),
                host: "h".into(),
                tags: Vec::new(),
                globs: Vec::new(),
                add_files: Vec::new(),
            })
            .unwrap();
            packs(repo)
                .into_iter()
                .filter(|p| !before.contains(p))
                .max_by_key(|p| std::fs::metadata(pack_at(repo, p)).unwrap().len())
                .unwrap()
        });
        (Some(r), ids)
    }

    #[allow(clippy::too_many_lines, reason = "one drive, one fault after another")]
    fn child() {
        let pid = std::process::id().to_string();
        println!("pid: {pid}");
        ns::enter().unwrap();
        let top = format!("{S}/drive");
        std::fs::create_dir_all(&top).unwrap();
        let img = format!("{S}/drive.img");
        std::fs::File::create(&img)
            .unwrap()
            .set_len(SECTORS * 512)
            .unwrap();
        let dev = Dev {
            dm: dm_name(&pid),
            under: sh(&["losetup", "--find", "--show", &img]),
            top: top.clone(),
        };
        dev.table("create", &format!("0 {SECTORS} linear {} 0\n", dev.under));
        let mapped = format!("/dev/mapper/{}", dev.dm);
        sh(&["mkfs.ext4", "-q", &mapped]);
        sh(&["mount", &mapped, &top]);
        let repo = Path::new(&top).join("m/repo");
        std::fs::create_dir_all(repo.parent().unwrap()).unwrap();
        let (r, [old, new]) = repository(&repo, std::env::var_os(RUSTIC).map(PathBuf::from));
        let drive = LocalDrive::new(&repo);
        // What a check of the newest snapshot finds damaged; Err: it
        // couldn't check.
        let damaged = || -> Option<Result<Vec<String>, String>> {
            let r = r.as_ref()?;
            let id = r.snapshots().map(|s| s.last().unwrap().id.clone());
            Some(
                id.and_then(|id| r.check(&[id], ReadData::All))
                    .map(|c| {
                        let d = c.findings.damaged();
                        // Whatever else it found would hide a fault here.
                        assert_eq!(c.passed, d.is_empty(), "{:?}", c.findings.errors);
                        d.iter().map(|p| (*p).to_string()).collect()
                    })
                    .map_err(|e| e.to_string()),
            )
        };
        drive.answers().unwrap();
        check(
            "the drive answers and its packs are whole",
            [&old, &new]
                .iter()
                .all(|p| drive.read_pack(p) == PackRead::Whole),
        );
        if let Some(d) = damaged() {
            check("a check passes", d == Ok(Vec::new()));
        }

        // Stored wrong: the drive has other bytes than the pack was
        // written with, memory still those.
        let p = pack_at(&repo, &new);
        let written = std::fs::read(&p).unwrap();
        let (from, n) = last_extent(&p);
        let at = (from + n / 2) * 512;
        change(&img, at);
        check(
            "from memory the pack is as written",
            std::fs::read(&p).unwrap() == written,
        );
        match damaged() {
            Some(d) => check(
                "a check reads the drive's bytes and names the pack",
                d.is_ok_and(|d| d.len() == 1 && new.starts_with(&d[0])),
            ),
            None => drive.fresh().unwrap(),
        }
        check("wrong bytes", std::fs::read(&p).unwrap() != written);
        check(
            "wrong when read again",
            drive.read_pack(&new) == PackRead::Wrong,
        );
        change(&img, at);
        check("put right", drive.read_pack(&new) == PackRead::Whole);

        // A bad sector under the end of the older pack: its header, where
        // rustic-bko only says it can't read it.
        let (from, n) = last_extent(&pack_at(&repo, &old));
        dev.becomes(Some((from + n - 8, 8)));
        drive.fresh().unwrap();
        let read = drive.read_pack(&old);
        check(
            "a pack over a bad sector is lost",
            matches!(&read, PackRead::Lost(e) if e.contains("os error 5")),
        );
        check("the drive still answers", drive.answers().is_ok());
        if let Some(d) = damaged() {
            check("a check finds it damaged", d == Ok(vec![old.clone()]));
        }

        // The same, the drive gone read-only: nothing is said of the pack.
        sh(&["mount", "-o", "remount,ro", &top]);
        let e = drive.answers().unwrap_err();
        check(
            "read-only, it doesn't answer",
            e.starts_with("a write to it failed: "),
        );
        if let Some(d) = damaged() {
            check(
                "a check on it names no damage",
                d.is_err_and(|e| e.contains("doesn't answer")),
            );
        }
        sh(&["mount", "-o", "remount,rw", &top]);
        check("writable again, it answers", drive.answers().is_ok());

        // Gone: every read and write fails.
        dev.becomes(Some((0, SECTORS)));
        check("gone, it doesn't answer", drive.answers().is_err());
        if let Some(d) = damaged() {
            check("a check on it fails", d.is_err());
        }
        println!("drive_root-child: ok");
    }
}
