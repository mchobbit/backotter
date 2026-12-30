//! `bko-holt log-copy ROOT DIR` (not in the usage: run by load's boot
//! stage, last before its tail): this restore's log, the regular files in
//! `RUN_DIR/log`, copied into DIR (`ROOT/var/log/bko-holt`) of the restored
//! system whose root is ROOT.  It runs on the rescue host, outside any
//! chroot, so the restored tree's symbolic links on the way to DIR are
//! followed as a chroot at ROOT would (`rewrite::resolve_in_target`): an
//! absolute `/var/log -> /persist/log` leads to ROOT/persist/log, a
//! relative one from its directory, and neither ever to the rescue
//! system's own files (ext-audit 003).  The directories missing on the way
//! are made, as `mkdir -p` would (under the umask); a link that leads
//! nowhere, or to what isn't a directory, is an error.
//!
//! ROOT itself is reached through the host's own resolution, and for
//! ostree (`ostree/deploy/STATEROOT`) and Ubuntu Core
//! (`run/mnt/data/system-data`) through restored directories: a ROOT with
//! a symbolic link anywhere on its way (`std::fs::canonicalize` differs) is
//! an error, so a stateroot that is a link to /etc never puts the log on
//! the rescue host.  The generic boot stage runs log-copy while the rescue
//! host's /dev, /proc, /sys and /run are bound onto ROOT's for the chroot:
//! a link that leads into one of those (`/var/log -> /run/log`) is the
//! host's, so nothing is copied there; it says so, and the log stays only
//! in `RUN_DIR/log` (exit status 0: on the restored system those are
//! filled at boot, so a copy there would be gone anyway).
//!
//! DIR itself is bko-holt's own: anything there but a directory (a link
//! included) is replaced by a new one, and it gets `RUN_DIR/log`'s mode
//! (0700), as `cp -a` gave it.  In it, each file of the log replaces
//! whatever has its name (a link, a FIFO, a directory, a file with other
//! hard links), so nothing is written through: a new file, with the log's
//! mode and times, as `cp -a` gave them.  DIR's other entries, and the
//! restored files anywhere else, are left as they are.  It prints where the
//! log went; the first failure is an error (exit status 1), but on `FreeBSD`
//! and `MidnightBSD` a warning (exit status 0: `not_copied`).

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use std::path::{Component, Path, PathBuf};

/// Where `log_dir` found DIR.
#[derive(Debug, PartialEq)]
enum Dir {
    /// The restored system's directory, there now.
    Made(PathBuf),
    /// A path in ROOT/dev, /proc, /sys or /run on the way: the rescue
    /// host's own while the boot stage binds them in; nothing made there.
    HostBind(PathBuf),
}

/// The top directories of ROOT that the generic boot stage binds the
/// rescue host's own onto for its chroot (`mount --rbind`).
const HOST_BINDS: [&str; 4] = ["dev", "proc", "sys", "run"];

/// Whether P (under ROOT) is in one of ROOT's `HOST_BINDS`.
fn in_host_bind(root: &Path, p: &Path) -> bool {
    p.strip_prefix(root)
        .ok()
        .and_then(|r| r.components().next())
        .is_some_and(|c| matches!(c, Component::Normal(n) if HOST_BINDS.iter().any(|d| n == *d)))
}

/// The directory DIR (an absolute path under ROOT, without `.` or `..`)
/// as a chroot at ROOT would find it, each missing directory on the way
/// made; DIR itself made anew, with MODE, when it's anything but a
/// directory (and given MODE when it is one).  ROOT must be a directory
/// with no link on its way.
fn log_dir(root: &str, dir: &str, mode: u32) -> Result<Dir, String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    match std::fs::canonicalize(root) {
        Ok(c) if c == Path::new(root) && c.is_dir() => {}
        Ok(c) if c == Path::new(root) => return Err(format!("{root}: not a directory")),
        Ok(c) => {
            return Err(format!(
                "{root}: a symbolic link on its way (it is {}): not the restored system's own directory",
                c.display()
            ));
        }
        Err(e) => return Err(format!("{root}: {e}")),
    }
    let Some(rel) = Path::new(dir)
        .strip_prefix(root)
        .ok()
        .filter(|r| !r.as_os_str().is_empty())
    else {
        return Err(format!("{dir}: not under {root}"));
    };
    let mut names = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(n) => names.push(n),
            _ => return Err(format!("{dir}: not a plain path under {root}")),
        }
    }
    let Some((last, up)) = names.split_last() else {
        return Err(format!("{dir}: not under {root}"));
    };
    let mut real = PathBuf::from(root);
    for n in up {
        let next = real.join(n);
        let found = resolve_in_target(root, &next)?;
        if let Some(p) = found.as_ref().filter(|p| in_host_bind(Path::new(root), p)) {
            return Ok(Dir::HostBind(p.clone()));
        }
        match found {
            Some(p) if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) => real = p,
            Some(p) => {
                return Err(format!(
                    "{}: not a directory in the restored system (on the way to {dir})",
                    p.display()
                ));
            }
            // Not there: made, unless something is (a link that leads
            // nowhere, or through what isn't a directory).
            None => {
                if in_host_bind(Path::new(root), &next) {
                    return Ok(Dir::HostBind(next));
                }
                if std::fs::symlink_metadata(&next).is_ok() {
                    return Err(format!(
                        "{}: leads to no directory in the restored system (on the way to {dir})",
                        next.display()
                    ));
                }
                std::fs::create_dir(&next).map_err(|e| format!("{}: {e}", next.display()))?;
                real = next;
            }
        }
    }
    let d = real.join(last);
    if in_host_bind(Path::new(root), &d) {
        return Ok(Dir::HostBind(d));
    }
    let err = |e: std::io::Error| format!("{}: {e}", d.display());
    match std::fs::symlink_metadata(&d) {
        Ok(m) if m.is_dir() => {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode)).map_err(err)?;
            return Ok(Dir::Made(d));
        }
        Ok(_) => std::fs::remove_file(&d).map_err(err)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(err(e)),
    }
    std::fs::DirBuilder::new()
        .mode(mode)
        .create(&d)
        .map_err(err)?;
    // The umask had its say in mkdir: MODE as it is.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode)).map_err(err)?;
    Ok(Dir::Made(d))
}

/// Each regular file in SRC (load's log directory) copied into DIR under
/// ROOT (`log_dir`, DIR with SRC's mode), replacing whatever has its name
/// there: a new file, with the source's mode and times.  Ok with where DIR
/// was found (nothing copied into a host bind).
fn copy(src: &Path, root: &str, dir: &str) -> Result<Dir, String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let src_mode = std::fs::metadata(src)
        .map_err(|e| format!("{}: {e}", src.display()))?
        .permissions()
        .mode()
        & 0o7777;
    let d = match log_dir(root, dir, src_mode)? {
        Dir::Made(d) => d,
        h @ Dir::HostBind(_) => return Ok(h),
    };
    let mut files: Vec<_> = std::fs::read_dir(src)
        .map_err(|e| format!("{}: {e}", src.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .collect();
    files.sort_by_key(std::fs::DirEntry::file_name);
    for f in files {
        let to = d.join(f.file_name());
        let err = |e: std::io::Error| format!("{}: {e}", to.display());
        match std::fs::symlink_metadata(&to) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&to).map_err(err)?,
            Ok(_) => std::fs::remove_file(&to).map_err(err)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }
        let from = f.path();
        let mut i = std::fs::File::open(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        let m = i
            .metadata()
            .map_err(|e| format!("{}: {e}", from.display()))?;
        let mode = m.permissions().mode() & 0o7777;
        // O_EXCL: whatever got there since is refused, not written through.
        let mut o = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&to)
            .map_err(err)?;
        std::io::copy(&mut i, &mut o).map_err(err)?;
        o.set_permissions(std::fs::Permissions::from_mode(mode))
            .map_err(err)?;
        let times = std::fs::FileTimes::new()
            .set_accessed(m.accessed().map_err(err)?)
            .set_modified(m.modified().map_err(err)?);
        o.set_times(times).map_err(err)?;
    }
    Ok(Dir::Made(d))
}

/// `bko-holt log-copy ROOT DIR`.
pub fn main(args: &[String]) -> u8 {
    let [root, dir] = args else {
        eprintln!("usage: bko-holt log-copy ROOT DIR");
        return 2;
    };
    let src = format!("{RUN_DIR}/log");
    // DECISION(restore-log-on-system): the restore's log is left in the restored system's
    // /var/log/bko-holt. Alternative: leave no trace there. Default, not asked.
    match copy(Path::new(&src), root, dir) {
        Ok(Dir::Made(d)) => {
            println!("log-copy: {src} into {}", d.display());
            0
        }
        Ok(Dir::HostBind(p)) => {
            println!(
                "log-copy: {dir} leads to {}, where the rescue host's own /dev, /proc, /sys or /run is bound in for the chroot: nothing copied there (the restored system fills those at boot); this restore's log stays in {src}",
                p.display()
            );
            0
        }
        Err(e) => {
            let (said, code) = not_copied(&e, root, dir, &src, cfg!(target_os = "freebsd"));
            eprintln!("bko-holt log-copy: {said}");
            code
        }
    }
}

/// What `main` says when E kept the log SRC out of ROOT's DIR, and its exit status.  FREEBSD
/// (`MidnightBSD` too): a warning, as all is restored by then, and a flag of the
/// source's (`schg` on /var/log) must not fail the restore.  The flag stays: it guards
/// that system's logs, and this one is only ours.  Elsewhere
/// an error, as before: a step after it may need the copy (ostree.rs's label).
fn not_copied(e: &str, root: &str, dir: &str, src: &str, freebsd: bool) -> (String, u8) {
    if !freebsd {
        return (e.to_string(), 1);
    }
    // (The restored system's own path: load has unmounted ROOT when this is read.)
    let dir = dir.strip_prefix(root).unwrap_or(dir);
    let said = format!(
        "warning: this restore's log couldn't be copied whole to the restored system's {dir}: {e}. The restore doesn't need it there. What is there can be from an earlier restore, or a part of this one's. To keep this log, copy {src} from the rescue system before you stop that"
    );
    (said, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A restored tree R and load's log directory L (with load.log), in
    /// one temporary directory.
    fn setup(tag: &str) -> (crate::testutil::TempDir, String, PathBuf) {
        let d = crate::testutil::TempDir::new(tag);
        let r = d.path().join("root");
        let l = d.path().join("log");
        std::fs::create_dir_all(&r).unwrap();
        std::fs::create_dir_all(&l).unwrap();
        // ROOT with no link on its way (Haiku's /tmp is one).
        let r = std::fs::canonicalize(&r).unwrap();
        std::fs::write(l.join("load.log"), "==== bko-holt load\nmkfs\n").unwrap();
        let r = r.to_str().unwrap().to_string();
        (d, r, l)
    }

    /// Where a copy went, which must be the restored system's directory.
    fn made(d: Result<Dir, String>) -> PathBuf {
        match d {
            Ok(Dir::Made(p)) => p,
            other => panic!("{other:?}"),
        }
    }

    /// A restored /var/log with the flag schg: on `FreeBSD` the restore goes on, with a
    /// warning on one line, which load shows (`Cmd::warns`).
    #[test]
    fn a_log_that_cant_be_copied_fails_no_freebsd_restore() {
        let e = "/t/var/log/bko-holt: Operation not permitted (os error 1)";
        assert_eq!(not_copied(e, "/t", "/t/var/log/bko-holt", "/r/log", false), (e.to_string(), 1));
        let (said, code) = not_copied(e, "/t", "/t/var/log/bko-holt", "/r/log", true);
        assert!(code == 0 && said.starts_with("warning: ") && !said.contains('\n'), "{said}");
        assert!(said.contains(e) && said.contains("copy /r/log from the rescue system before"), "{said}");
        assert!(said.contains("system's /var/log/bko-holt: ") && said.contains("a part of this one's"), "{said}");
    }

    fn read(p: impl AsRef<Path>) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn plain_var_log() {
        let (_d, r, l) = setup("logcopy-plain");
        std::fs::create_dir_all(format!("{r}/var/log")).unwrap();
        let got = made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        assert_eq!(got, PathBuf::from(format!("{r}/var/log/bko-holt")));
        assert_eq!(read(got.join("load.log")), read(l.join("load.log")));
        // Again (a second boot stage): replaced, not appended to.
        std::fs::write(l.join("load.log"), "second\n").unwrap();
        copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
        assert_eq!(read(got.join("load.log")), "second\n");
    }

    #[test]
    fn keeps_mode_and_times() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (_d, r, l) = setup("logcopy-mode");
        std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o700)).unwrap();
        let f = l.join("load.log");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(old)
                    .set_accessed(old),
            )
            .unwrap();
        let got = made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        let m = std::fs::metadata(got.join("load.log")).unwrap();
        assert_eq!(m.mode() & 0o7777, 0o600);
        assert_eq!(m.modified().unwrap(), old);
        // The directory: RUN_DIR/log's 0700, whatever the umask, and an
        // existing one (from an earlier restore) given it too.
        let dm = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
        assert_eq!(dm(&got), 0o700);
        std::fs::set_permissions(&got, std::fs::Permissions::from_mode(0o755)).unwrap();
        made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        assert_eq!(dm(&got), 0o700);
    }

    /// ROOT itself with a link on its way (an ostree stateroot that is a
    /// link to the host's /etc): refused, nothing made where it leads.
    #[test]
    fn root_through_a_link_is_refused() {
        let (d, r, l) = setup("logcopy-rootlink");
        let outside = d.path().join("host-etc");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(format!("{r}/ostree/deploy")).unwrap();
        symlink(&outside, format!("{r}/ostree/deploy/evil")).unwrap();
        let root = format!("{r}/ostree/deploy/evil");
        let e = copy(&l, &root, &format!("{root}/var/log/bko-holt")).unwrap_err();
        assert!(e.contains("symbolic link on its way"), "{e}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        // A relative link too, and one higher up.
        std::fs::remove_file(&root).unwrap();
        std::fs::create_dir_all(format!("{r}/elsewhere/var")).unwrap();
        symlink("../../elsewhere", &root).unwrap();
        assert!(copy(&l, &root, &format!("{root}/var/log/bko-holt")).is_err());
        std::fs::remove_file(&root).unwrap();
        std::fs::remove_dir(format!("{r}/ostree/deploy")).unwrap();
        symlink(&outside, format!("{r}/ostree/deploy")).unwrap();
        std::fs::create_dir(outside.join("evil")).unwrap();
        assert!(copy(&l, &root, &format!("{root}/var/log/bko-holt")).is_err());
        assert_eq!(std::fs::read_dir(outside.join("evil")).unwrap().count(), 0);
        // A ROOT that isn't there.
        assert!(
            copy(
                &l,
                &format!("{r}/nothing"),
                &format!("{r}/nothing/var/log/bko-holt")
            )
            .is_err()
        );
    }

    /// A /var/log that leads into ROOT/dev, /proc, /sys or /run, where the
    /// generic boot stage has the rescue host's own bound in: nothing made
    /// or copied there, and no error.
    #[test]
    fn host_binds_are_left_alone() {
        let (_d, r, l) = setup("logcopy-binds");
        for d in HOST_BINDS {
            std::fs::create_dir_all(format!("{r}/{d}/x")).unwrap();
        }
        std::fs::create_dir_all(format!("{r}/var")).unwrap();
        let dir = format!("{r}/var/log/bko-holt");
        for to in ["/run/x", "/dev", "../dev/x", "/sys/x", "/proc", "../run"] {
            let _ = std::fs::remove_file(format!("{r}/var/log"));
            symlink(to, format!("{r}/var/log")).unwrap();
            match copy(&l, &r, &dir) {
                Ok(Dir::HostBind(p)) => assert!(in_host_bind(Path::new(&r), &p), "{to}: {p:?}"),
                other => panic!("{to}: {other:?}"),
            }
            for d in HOST_BINDS {
                assert!(
                    !Path::new(&format!("{r}/{d}/bko-holt")).exists()
                        && !Path::new(&format!("{r}/{d}/x/bko-holt")).exists(),
                    "{to}"
                );
            }
        }
        // /var itself a link to /run, /var/log missing: nothing made.
        std::fs::remove_file(format!("{r}/var/log")).unwrap();
        std::fs::remove_dir(format!("{r}/var")).unwrap();
        symlink("/run", format!("{r}/var")).unwrap();
        assert!(matches!(copy(&l, &r, &dir), Ok(Dir::HostBind(_))));
        assert!(!Path::new(&format!("{r}/run/log")).exists());
        // A name that only starts like one is the restored system's.
        std::fs::remove_file(format!("{r}/var")).unwrap();
        std::fs::create_dir_all(format!("{r}/var")).unwrap();
        std::fs::create_dir_all(format!("{r}/runx")).unwrap();
        symlink("/runx", format!("{r}/var/log")).unwrap();
        assert_eq!(
            made(copy(&l, &r, &dir)),
            PathBuf::from(format!("{r}/runx/bko-holt"))
        );
    }

    /// An absolute /var/log -> /etc is the restored system's /etc, not the
    /// rescue host's.
    #[test]
    fn absolute_var_log_link_stays_in_the_target() {
        let (d, r, l) = setup("logcopy-abs");
        std::fs::create_dir_all(format!("{r}/var")).unwrap();
        std::fs::create_dir_all(format!("{r}/etc")).unwrap();
        // A stand-in for the host's /etc: the link names it, and the
        // restored tree has a directory by that name too.
        let host_etc = d.path().join("host-etc");
        std::fs::create_dir_all(&host_etc).unwrap();
        std::fs::create_dir_all(format!("{r}{}", host_etc.display())).unwrap();
        symlink(&host_etc, format!("{r}/var/log")).unwrap();
        let got = made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        let inside = PathBuf::from(format!("{r}{}/bko-holt", host_etc.display()));
        assert_eq!(got, inside);
        assert!(inside.join("load.log").is_file());
        assert_eq!(std::fs::read_dir(&host_etc).unwrap().count(), 0);
        // /etc itself, as the audit's case: ROOT/etc/bko-holt.
        std::fs::remove_file(format!("{r}/var/log")).unwrap();
        symlink("/etc", format!("{r}/var/log")).unwrap();
        let got = made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        assert_eq!(got, PathBuf::from(format!("{r}/etc/bko-holt")));
        assert!(got.join("load.log").is_file());
    }

    /// A relative /var/log -> ../persist/log (impermanence) is followed,
    /// with its missing directories made.
    #[test]
    fn relative_var_log_link_is_followed() {
        let (_d, r, l) = setup("logcopy-rel");
        std::fs::create_dir_all(format!("{r}/var")).unwrap();
        std::fs::create_dir_all(format!("{r}/persist")).unwrap();
        symlink("../persist/log", format!("{r}/var/log")).unwrap();
        // persist/log isn't there: the link leads nowhere, refused.
        let e = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap_err();
        assert!(e.contains("leads to no directory"), "{e}");
        std::fs::create_dir(format!("{r}/persist/log")).unwrap();
        let got = made(copy(&l, &r, &format!("{r}/var/log/bko-holt")));
        assert_eq!(got, PathBuf::from(format!("{r}/persist/log/bko-holt")));
        assert!(got.join("load.log").is_file());
        // A missing /var/log (and /var) is made.
        let (_d2, r2, l2) = setup("logcopy-missing");
        let got = made(copy(&l2, &r2, &format!("{r2}/var/log/bko-holt")));
        assert!(got.join("load.log").is_file());
    }

    /// A load.log planted as a link to a file outside: that file unchanged,
    /// the link replaced by the log.  So too a FIFO, a directory, a hard
    /// link, and a link at bko-holt itself.
    #[test]
    fn planted_entries_are_replaced() {
        use std::os::unix::fs::MetadataExt;
        let (d, r, l) = setup("logcopy-planted");
        let dir = format!("{r}/var/log/bko-holt");
        std::fs::create_dir_all(&dir).unwrap();
        let outside = d.path().join("authorized_keys");
        std::fs::write(&outside, "ssh-ed25519 AAAA host\n").unwrap();
        symlink(&outside, format!("{dir}/load.log")).unwrap();
        std::fs::write(format!("{dir}/older.log"), "kept\n").unwrap();
        copy(&l, &r, &dir).unwrap();
        assert_eq!(read(&outside), "ssh-ed25519 AAAA host\n");
        let m = std::fs::symlink_metadata(format!("{dir}/load.log")).unwrap();
        assert!(m.is_file());
        assert_eq!(read(format!("{dir}/load.log")), read(l.join("load.log")));
        assert_eq!(read(format!("{dir}/older.log")), "kept\n");
        // A hard link to a restored file: that file unchanged.
        std::fs::remove_file(format!("{dir}/load.log")).unwrap();
        std::fs::create_dir_all(format!("{r}/etc")).unwrap();
        std::fs::write(format!("{r}/etc/shadow"), "root:x:\n").unwrap();
        std::fs::hard_link(format!("{r}/etc/shadow"), format!("{dir}/load.log")).unwrap();
        copy(&l, &r, &dir).unwrap();
        assert_eq!(read(format!("{r}/etc/shadow")), "root:x:\n");
        assert_eq!(
            std::fs::metadata(format!("{r}/etc/shadow"))
                .unwrap()
                .nlink(),
            1
        );
        // A directory in the log's place.
        std::fs::remove_file(format!("{dir}/load.log")).unwrap();
        std::fs::create_dir_all(format!("{dir}/load.log/x")).unwrap();
        copy(&l, &r, &dir).unwrap();
        assert!(
            std::fs::symlink_metadata(format!("{dir}/load.log"))
                .unwrap()
                .is_file()
        );
        // bko-holt itself a link out: replaced by a directory.
        std::fs::remove_dir_all(&dir).unwrap();
        let out_dir = d.path().join("host-dir");
        std::fs::create_dir_all(&out_dir).unwrap();
        symlink(&out_dir, &dir).unwrap();
        copy(&l, &r, &dir).unwrap();
        assert!(std::fs::symlink_metadata(&dir).unwrap().is_dir());
        assert!(PathBuf::from(&dir).join("load.log").is_file());
        assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0);
    }

    #[test]
    fn refuses_what_isnt_under_root() {
        let (_d, r, l) = setup("logcopy-refuse");
        for dir in [
            "/var/log/bko-holt".to_string(),
            r.clone(),
            format!("{r}/var/../../x/bko-holt"),
            format!("{r}x/var/log/bko-holt"),
        ] {
            assert!(copy(&l, &r, &dir).is_err(), "{dir}");
        }
        // /var a regular file: no directory to make the log's in.
        std::fs::write(format!("{r}/var"), "").unwrap();
        let e = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap_err();
        assert!(e.contains("not a directory"), "{e}");
    }
}
