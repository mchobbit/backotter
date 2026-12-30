//! One run at a time (docs/design/bko-backup.md, "Run sequence"): a run holds
//! an flock(2) on `/run/backotter/bko-backup.lock`, and a second one exits 4.
//! The file stays when the run ends: that it is there says nothing.

use std::fs::{self, DirBuilder, File, Permissions, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub const LOCK_DIR: &str = "/run/backotter";
pub const LOCK_FILE: &str = "bko-backup.lock";

/// The lock, held while this lives (the kernel drops it when the process
/// ends, however it ends).
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

/// Takes the lock FILE in DIR, each made when it isn't there (DIR with mode
/// 0700; its parent must be there).  None: it is held already.
///
/// # Errors
///
/// DIR isn't a directory of this user's that only it can write, FILE isn't
/// a plain file (a link is neither), or one of them can't be made, opened
/// or locked.
pub fn take(dir: &Path, file: &str) -> Result<Option<Lock>, String> {
    // autorewritten
    let me = bko_holt::sys::euid();
    match fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            make_dir(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
        }
        Err(e) => return Err(failed_at(dir)(e)),
    }
    // Looked at again, whoever made it.
    let found = fs::symlink_metadata(dir).map_err(failed_at(dir))?;
    if !found.is_dir() || found.uid() != me || found.mode() & 0o022 != 0 {
        return Err(format!(
            "{} isn't a directory of user {me}'s that only it can write",
            dir.display()
        ));
    }

    let path = dir.join(file);
    if fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file()) {
        return Err(format!("{} isn't a plain file", path.display()));
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(failed_at(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(failed_at(&path)(e)),
    }
}

/// Makes DIR, unless another run makes it first.  Its mode is set again:
/// mkdir(2)'s loses the umask's bits and gains a parent's set-group-ID bit.
fn make_dir(dir: &Path) -> io::Result<()> {
    let made = DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .and_then(|()| fs::set_permissions(dir, Permissions::from_mode(0o700)));
    match made {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        made => made,
    }
}

/// An error's text, PATH before it.
fn failed_at(path: &Path) -> impl FnOnce(io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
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
