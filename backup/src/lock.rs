//! One run at a time: `flock /run/backotter/bko-backup.lock`
//! (docs/design/bko-backup.md, "Run sequence"); a second run exits 4.

use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub const LOCK_DIR: &str = "/run/backotter";
pub const LOCK_FILE: &str = "bko-backup.lock";

/// The lock, held while this lives (the kernel drops it when the process
/// ends, however it ends).
#[derive(Debug)]
pub struct Lock {
    _file: std::fs::File,
}

// SAFETY: flock(2) has this signature in every libc of the systems this
// builds for, and takes no pointer, so it is safe to call.
unsafe extern "C" {
    safe fn flock(fd: std::os::raw::c_int, op: std::os::raw::c_int) -> std::os::raw::c_int;
}
const LOCK_EX: std::os::raw::c_int = 2;
const LOCK_NB: std::os::raw::c_int = 4;

/// Takes the lock FILE in DIR (made, mode 0700, when it isn't there; its
/// parent must be).  None: another process holds it.
///
/// # Errors
///
/// DIR or FILE isn't the tool's own (a link, another user's, open to
/// others), or can't be made or opened.
pub fn take(dir: &Path, file: &str) -> Result<Option<Lock>, String> {
    let me = bko_holt::sys::euid();
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .and_then(|()| {
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                })
                .or_else(|e| {
                    // Another run made it first.
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
                .map_err(|e| format!("can't make {}: {e}", dir.display()))?;
        }
        Err(e) => return Err(format!("{}: {e}", dir.display())),
        Ok(_) => {}
    }
    let m = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.is_dir() || m.uid() != me || m.mode() & 0o022 != 0 {
        return Err(format!(
            "{} isn't a directory of user {me}'s that only it can write",
            dir.display()
        ));
    }
    let p = dir.join(file);
    if std::fs::symlink_metadata(&p).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{} isn't a plain file", p.display()));
    }
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    if flock(f.as_raw_fd(), LOCK_EX | LOCK_NB) == 0 {
        return Ok(Some(Lock { _file: f }));
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(format!("{}: {e}", p.display()))
    }
}

/// Whether FREE holds within 10 s: a program that another test is starting
/// has a copy of each open file, and so of a lock, until its exec.
#[cfg(test)]
pub fn soon(free: impl Fn() -> bool) -> bool {
    for _ in 0..1000 {
        if free() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holder() {
        let t = bko_holt::testutil::TempDir::new("bkob-lock");
        let d = t.path().join("backotter");
        let a = take(&d, LOCK_FILE).unwrap();
        assert!(a.is_some());
        let m = std::fs::metadata(&d).unwrap();
        assert_eq!(m.mode() & 0o7777, 0o700);
        // Another open file description: held.
        assert!(take(&d, LOCK_FILE).unwrap().is_none());
        drop(a);
        assert!(soon(|| take(&d, LOCK_FILE).unwrap().is_some()));
    }

    #[test]
    fn refusals() {
        let t = bko_holt::testutil::TempDir::new("bkob-lock-bad");
        let d = t.path().join("open");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(
            take(&d, LOCK_FILE)
                .unwrap_err()
                .contains("only it can write")
        );
        let l = t.path().join("link");
        std::os::unix::fs::symlink(t.path(), &l).unwrap();
        assert!(take(&l, LOCK_FILE).is_err());
        let ok = t.path().join("ok");
        std::fs::create_dir(&ok).unwrap();
        std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::create_dir(ok.join(LOCK_FILE)).unwrap();
        assert!(take(&ok, LOCK_FILE).unwrap_err().contains("plain file"));
    }
}
