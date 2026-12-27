//! The store's files as they are written: so that a power cut leaves the old
//! file or the new one, never a part of either, on a file system that
//! promises no more than UFS2 without soft updates and without a journal
//! (docs/design/freebsd-stick-backup.md, section 2).
//!
//! A file: its bytes into `NAME.new`, that file synced, renamed over NAME,
//! the folder synced.  A new folder: made, itself and the folder it is in
//! synced.  A file removed: the folder synced.  What a power cut can leave
//! is a `NAME.new`, which the next write of NAME removes.
//!
//! These are the store's own files, so no symbolic link is followed at the
//! name itself: a link there is replaced by a write, and refused by a read.
//! The folders on the way to it are the caller's to check, each with `is_dir`.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The steps taken, in order, for the test that they are the ones above.
#[cfg(test)]
pub(super) mod steps {
    use std::cell::RefCell;
    use std::path::Path;

    thread_local!(static STEPS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

    pub(super) fn note(what: &str, p: &Path) {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        STEPS.with_borrow_mut(|s| s.push(format!("{what} {name}")));
    }

    /// This thread's steps since the last call.
    pub(in super::super) fn take() -> Vec<String> {
        STEPS.with_borrow_mut(std::mem::take)
    }
}

fn note(what: &str, p: &Path) {
    #[cfg(test)]
    steps::note(what, p);
    #[cfg(not(test))]
    let _ = (what, p);
}

/// "can't VERB PATH: ERROR".
fn cant(verb: &str, p: &Path, e: &std::io::Error) -> String {
    format!("can't {verb} {}: {e}", p.display())
}

fn parent(p: &Path) -> Result<&Path, String> {
    match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => Ok(d),
        _ => Err(format!("{} names nothing in a folder", p.display())),
    }
}

/// The folder at P synced: the names in it are on the disk.
pub(super) fn sync_dir(p: &Path) -> Result<(), String> {
    note("sync-dir", p);
    File::open(p)
        .and_then(|d| d.sync_all())
        .map_err(|e| cant("sync", p, &e))
}

/// Whether a folder is at P: false when nothing is.
///
/// # Errors
///
/// Something else is there, a symbolic link to a folder too.
pub(super) fn is_dir(p: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(m) if m.file_type().is_symlink() => Err(format!("{} is a symbolic link", p.display())),
        Ok(_) => Err(format!("{} isn't a folder", p.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(cant("read", p, &e)),
    }
}

/// The folder P (0755, less the umask), made when it isn't there.
pub(super) fn make_dir(p: &Path) -> Result<(), String> {
    if is_dir(p)? {
        return Ok(());
    }
    DirBuilder::new()
        .mode(0o755)
        .create(p)
        .map_err(|e| cant("make", p, &e))?;
    note("mkdir", p);
    sync_dir(p)?;
    sync_dir(parent(p)?)
}

/// BYTES as the file P (MODE, less the umask), as the module's head says.
/// The old file is as it was when this fails.
pub(super) fn write(p: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let mut tmp = p.as_os_str().to_os_string();
    tmp.push(".new");
    let tmp = PathBuf::from(tmp);
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(cant("remove", &tmp, &e)),
        _ => {}
    }
    let done = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(bytes)?;
        note("write", &tmp);
        f.sync_all()?;
        note("sync", &tmp);
        std::fs::rename(&tmp, p)?;
        note("rename-to", p);
        Ok(())
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(cant("write", p, &e));
    }
    sync_dir(parent(p)?)
}

/// The file P removed, if it is there.
pub(super) fn remove(p: &Path) -> Result<(), String> {
    match std::fs::remove_file(p) {
        Ok(()) => {
            note("remove", p);
            sync_dir(parent(p)?)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(cant("remove", p, &e)),
    }
}

/// Whether a plain file is at P: false when nothing is.
///
/// # Errors
///
/// Something else is there, a symbolic link to a file too.
pub(super) fn is_file(p: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(m) if m.file_type().is_symlink() => Err(format!("{} is a symbolic link", p.display())),
        Ok(_) => Err(format!("{} isn't a plain file", p.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(cant("read", p, &e)),
    }
}

/// The plain file P, open to read; None when nothing is there.
fn open(p: &Path) -> Result<Option<File>, String> {
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(crate::sys::nofollow_nonblock().unwrap_or(0))
        .open(p)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(cant("read", p, &e)),
    };
    if !f.metadata().map_err(|e| cant("read", p, &e))?.is_file() {
        return Err(format!("{} isn't a plain file", p.display()));
    }
    Ok(Some(f))
}

/// The first MAX bytes of the plain file P; None when nothing is there.
///
/// # Errors
///
/// It is something else (a link too), or can't be read.
pub(super) fn read_start(p: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    let Some(f) = open(p)? else { return Ok(None) };
    let mut b = Vec::new();
    f.take(max)
        .read_to_end(&mut b)
        .map_err(|e| cant("read", p, &e))?;
    Ok(Some(b))
}

/// The plain file P, whole; None when nothing is there.
///
/// # Errors
///
/// `read_start`'s, or it is over MAX bytes.
pub(super) fn read(p: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    match read_start(p, max.saturating_add(1))? {
        Some(b) if b.len() as u64 > max => Err(format!("{} is over {max} bytes", p.display())),
        b => Ok(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn a_file_is_synced_before_its_name_and_the_folder_after() {
        let t = TempDir::new("bkstore-files");
        let p = t.path().join("a.txt");
        steps::take();
        write(&p, b"one", 0o644).unwrap();
        let dir = t.path().file_name().unwrap().to_string_lossy();
        assert_eq!(
            steps::take(),
            [
                "write a.txt.new",
                "sync a.txt.new",
                "rename-to a.txt",
                &format!("sync-dir {dir}"),
            ]
        );
        remove(&p).unwrap();
        assert_eq!(steps::take(), ["remove a.txt", &format!("sync-dir {dir}")]);
        remove(&p).unwrap();
        assert!(steps::take().is_empty(), "nothing to remove");
        make_dir(&t.path().join("d")).unwrap();
        assert_eq!(
            steps::take(),
            ["mkdir d", "sync-dir d", &format!("sync-dir {dir}")]
        );
        make_dir(&t.path().join("d")).unwrap();
        assert!(steps::take().is_empty(), "it is there");
    }

    #[test]
    fn what_a_power_cut_left_is_no_hindrance() {
        let t = TempDir::new("bkstore-left");
        let p = t.path().join("a.txt");
        write(&p, b"one", 0o644).unwrap();
        std::fs::write(t.path().join("a.txt.new"), b"half of a longer file").unwrap();
        assert_eq!(
            read(&p, 100).unwrap().unwrap(),
            b"one",
            "the old one stands"
        );
        write(&p, b"two", 0o644).unwrap();
        assert_eq!(read(&p, 100).unwrap().unwrap(), b"two");
        assert!(!t.path().join("a.txt.new").exists());
    }

    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let t = TempDir::new("bkstore-links");
        let (target, p) = (t.path().join("target"), t.path().join("a.txt"));
        std::fs::write(&target, b"keep").unwrap();
        symlink(&target, &p).unwrap();
        symlink(&target, t.path().join("a.txt.new")).unwrap();
        assert!(read(&p, 100).is_err() && read_start(&p, 100).is_err());
        assert!(is_file(&p).unwrap_err().contains("symbolic link"));
        write(&p, b"mine", 0o644).unwrap();
        assert!(is_file(&p).unwrap() && !is_file(&t.path().join("none")).unwrap());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        assert_eq!(read(&p, 100).unwrap().unwrap(), b"mine");
        std::fs::create_dir(t.path().join("real")).unwrap();
        symlink(t.path().join("real"), t.path().join("d")).unwrap();
        assert!(
            make_dir(&t.path().join("d"))
                .unwrap_err()
                .contains("symbolic link")
        );
        assert!(make_dir(&target).unwrap_err().contains("isn't a folder"));
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file() {
        let t = TempDir::new("bkstore-fail");
        // A folder at the name: the rename fails.
        let p = t.path().join("a.txt");
        std::fs::create_dir_all(p.join("full")).unwrap();
        assert!(write(&p, b"x", 0o644).unwrap_err().contains("can't write"));
        assert!(p.join("full").is_dir());
        assert!(!t.path().join("a.txt.new").exists());
        assert!(read(&p, 10).unwrap_err().contains("isn't a plain file"));
        std::fs::write(t.path().join("b"), b"12345").unwrap();
        assert!(
            read(&t.path().join("b"), 4)
                .unwrap_err()
                .contains("over 4 bytes")
        );
        assert_eq!(
            read_start(&t.path().join("b"), 4).unwrap().unwrap(),
            b"1234"
        );
        assert_eq!(read(&t.path().join("none"), 4).unwrap(), None);
    }
}
