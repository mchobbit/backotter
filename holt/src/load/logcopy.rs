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
//! DIR itself is bko-holt's own: anything there but a directory (a link
//! included) is replaced by a new one.  In it, each file of the log
//! replaces whatever has its name (a link, a FIFO, a directory, a file
//! with other hard links), so nothing is written through: a new file, with
//! the log's mode and times, as `cp -a` gave them.  DIR's other entries,
//! and the restored files anywhere else, are left as they are.  It prints
//! where the log went; the first failure is an error (exit status 1).

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use std::path::{Component, Path, PathBuf};

/// The directory DIR (an absolute path under ROOT, without `.` or `..`)
/// as a chroot at ROOT would find it, each missing directory on the way
/// made; DIR itself made anew when it's anything but a directory.
fn log_dir(root: &str, dir: &str) -> Result<PathBuf, String> {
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
        match resolve_in_target(root, &next)? {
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
    match std::fs::symlink_metadata(&d) {
        Ok(m) if m.is_dir() => return Ok(d),
        Ok(_) => std::fs::remove_file(&d).map_err(|e| format!("{}: {e}", d.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", d.display())),
    }
    std::fs::create_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    Ok(d)
}

/// Each regular file in SRC (load's log directory) copied into DIR under
/// ROOT (`log_dir`), replacing whatever has its name there: a new file,
/// with the source's mode and times.  Ok with the directory it went to.
fn copy(src: &Path, root: &str, dir: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let d = log_dir(root, dir)?;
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
    Ok(d)
}

/// `bko-holt log-copy ROOT DIR`.
pub fn main(args: &[String]) -> u8 {
    let [root, dir] = args else {
        eprintln!("usage: bko-holt log-copy ROOT DIR");
        return 2;
    };
    let src = format!("{RUN_DIR}/log");
    match copy(Path::new(&src), root, dir) {
        Ok(d) => {
            println!("log-copy: {src} into {}", d.display());
            0
        }
        Err(e) => {
            eprintln!("bko-holt log-copy: {e}");
            1
        }
    }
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
        std::fs::write(l.join("load.log"), "==== bko-holt load\nmkfs\n").unwrap();
        let r = r.to_str().unwrap().to_string();
        (d, r, l)
    }

    fn read(p: impl AsRef<Path>) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn plain_var_log() {
        let (_d, r, l) = setup("logcopy-plain");
        std::fs::create_dir_all(format!("{r}/var/log")).unwrap();
        let got = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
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
        let got = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
        let m = std::fs::metadata(got.join("load.log")).unwrap();
        assert_eq!(m.mode() & 0o7777, 0o600);
        assert_eq!(m.modified().unwrap(), old);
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
        let got = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
        let inside = PathBuf::from(format!("{r}{}/bko-holt", host_etc.display()));
        assert_eq!(got, inside);
        assert!(inside.join("load.log").is_file());
        assert_eq!(std::fs::read_dir(&host_etc).unwrap().count(), 0);
        // /etc itself, as the audit's case: ROOT/etc/bko-holt.
        std::fs::remove_file(format!("{r}/var/log")).unwrap();
        symlink("/etc", format!("{r}/var/log")).unwrap();
        let got = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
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
        let got = copy(&l, &r, &format!("{r}/var/log/bko-holt")).unwrap();
        assert_eq!(got, PathBuf::from(format!("{r}/persist/log/bko-holt")));
        assert!(got.join("load.log").is_file());
        // A missing /var/log (and /var) is made.
        let (_d2, r2, l2) = setup("logcopy-missing");
        let got = copy(&l2, &r2, &format!("{r2}/var/log/bko-holt")).unwrap();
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
