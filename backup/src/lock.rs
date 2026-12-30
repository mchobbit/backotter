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
    use super::{LOCK_DIR, LOCK_FILE, soon, take};
    use bko_holt::sys::euid;
    use bko_holt::testutil::TempDir;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// What the system says of a file that isn't there.
    const MISSING: &str = "No such file or directory (os error 2)";

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    /// The new directory NAME in T, of mode MODE whatever the umask.
    fn made(t: &TempDir, name: &str, mode: u32) -> PathBuf {
        let dir = t.path().join(name);
        fs::create_dir(&dir).unwrap();
        set_mode(&dir, mode);
        dir
    }

    /// `take` fails on FILE in DIR, saying WANT.
    #[track_caller]
    fn refused(dir: &Path, file: &str, want: &str) {
        assert_eq!(take(dir, file).unwrap_err(), want);
    }

    /// DIR is refused as not the user's own, and nothing is made in it.
    #[track_caller]
    fn not_ours(dir: &Path) {
        let shown = dir.display();
        let me = euid();
        let want = format!("{shown} isn't a directory of user {me}'s that only it can write");
        refused(dir, LOCK_FILE, &want);
        assert!(!dir.join(LOCK_FILE).exists(), "{shown}");
    }

    /// The lock that every version of the tool must agree on.
    #[test]
    fn the_lock_s_place() {
        assert_eq!((LOCK_DIR, LOCK_FILE), ("/run/backotter", "bko-backup.lock"));
    }

    /// One holder at a time for each file, whose text and mode stay, as the
    /// directory's mode does (a sticky one is accepted).
    #[test]
    fn one_holder() {
        // autorewritten
        let t = TempDir::new("bkob-lock");
        let dir = made(&t, "backotter", 0o1755);
        let file = dir.join(LOCK_FILE);
        fs::write(&file, "kept").unwrap();
        set_mode(&file, 0o644);

        let held = take(&dir, LOCK_FILE).unwrap().expect("a free lock");
        assert!(take(&dir, LOCK_FILE).unwrap().is_none());
        assert!(take(&dir, "release.lock").unwrap().is_some());
        // A program started meanwhile doesn't keep the lock.
        let mut cat = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        drop(held);
        assert!(soon(|| take(&dir, LOCK_FILE).unwrap().is_some()));
        cat.wait().unwrap(); // closes its input first, so it ends

        assert_eq!(fs::read_to_string(&file).unwrap(), "kept");
        assert_eq!((mode(&dir), mode(&file)), (0o1755, 0o644));
    }

    /// A directory that `take` makes has mode 0700 whatever the umask, and
    /// a file 0600 less the umask.  The umask is the whole process's, so
    /// this test runs itself again, under each, to take the lock.
    #[test]
    fn modes() {
        // autorewritten
        const DIR: &str = "BKOB_TEST_LOCK_DIR";
        if let Some(dir) = std::env::var_os(DIR) {
            assert!(take(Path::new(&dir), LOCK_FILE).unwrap().is_some());
            return;
        }
        let (_, module) = module_path!().split_once("::").unwrap();
        let t = TempDir::new("bkob-lock-modes");
        for (umask, file_mode) in [("0", 0o600), ("0777", 0)] {
            let dir = t.path().join(umask);
            let again = Command::new("/bin/sh")
                .args(["-c", r#"umask "$1" && exec "$2" --exact "$3""#, "sh", umask])
                .arg(std::env::current_exe().unwrap())
                .arg(format!("{module}::modes"))
                .env(DIR, &dir)
                .output()
                .unwrap();
            assert!(again.status.success(), "umask {umask}: {again:?}");
            assert_eq!(mode(&dir), 0o700, "umask {umask}");
            assert_eq!(mode(&dir.join(LOCK_FILE)), file_mode, "umask {umask}");
        }
    }

    #[test]
    fn directories_not_its_own() {
        // autorewritten
        let t = TempDir::new("bkob-lock-dir");
        for mode in [0o720, 0o702] {
            not_ours(&made(&t, &format!("{mode:o}"), mode));
        }
        let good = made(&t, "good", 0o700);
        let link = t.path().join("link");
        symlink(&good, &link).unwrap();
        not_ours(&link);
        let file = t.path().join("file");
        fs::write(&file, "").unwrap();
        set_mode(&file, 0o600);
        not_ours(&file);

        // Only root can give a directory away; root owns `/`.
        if chown(&good, Some(euid() + 1), None).is_ok() {
            not_ours(&good);
        } else if euid() != 0 {
            not_ours(Path::new("/"));
        } else {
            eprintln!("root can't chown here: another user's directory not tested");
        }
    }

    #[test]
    fn directories_that_cannot_be_made() {
        // autorewritten
        let t = TempDir::new("bkob-lock-make");
        let parent = t.path().join("missing");
        let dir = parent.join("backotter");
        let want = format!("can't make {}: {MISSING}", dir.display());
        refused(&dir, LOCK_FILE, &want);
        assert!(!parent.exists());

        let file = t.path().join("file");
        fs::write(&file, "").unwrap();
        let dir = file.join("backotter");
        let want = format!("{}: Not a directory (os error 20)", dir.display());
        refused(&dir, LOCK_FILE, &want);
    }

    /// Another run makes the directory between the look and the mkdir: the
    /// mkdir's failure is passed over and the directory looked at again.  A
    /// link to nothing, with a slash after it, stands for that: Linux won't
    /// make a directory there, since the name is taken, yet finds none, so
    /// it is the second look that fails.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_directory_made_meanwhile() {
        let t = TempDir::new("bkob-lock-race");
        symlink("nowhere", t.path().join("link")).unwrap();
        let dir = t.path().join("link/");
        refused(&dir, LOCK_FILE, &format!("{}: {MISSING}", dir.display()));
    }

    #[test]
    fn files_it_cannot_lock() {
        // autorewritten
        let t = TempDir::new("bkob-lock-file");
        let dir = made(&t, "backotter", 0o700);
        let at = |name: &str| dir.join(name).display().to_string();

        made(&t, "backotter/folder", 0o700);
        fs::write(dir.join("plain"), "").unwrap();
        symlink("plain", dir.join("link")).unwrap();
        symlink("nowhere", dir.join("dangling")).unwrap();
        for name in ["folder", "link", "dangling"] {
            refused(&dir, name, &format!("{} isn't a plain file", at(name)));
        }
        assert!(!dir.join("nowhere").exists());

        refused(&dir, "no/lock", &format!("{}: {MISSING}", at("no/lock")));

        if euid() == 0 {
            eprintln!("root opens every file: one it may not open not tested");
            return;
        }
        for mode in [0o200, 0o400] {
            set_mode(&dir.join("plain"), mode);
            let want = format!("{}: Permission denied (os error 13)", at("plain"));
            refused(&dir, "plain", &want);
        }
    }
}
