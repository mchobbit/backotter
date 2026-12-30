//! The drive under a local repository, as a check needs it (docs/design/
//! bko-backup.md, Run step 11): a pack rustic-bko couldn't read, or didn't
//! find, read once more by this tool itself, and the drive asked whether it
//! still answers, before any pack counts as damaged.  A drive that was
//! unplugged, went read-only or stopped answering fails every read too,
//! which says nothing about the packs on it.

use super::parse;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};

/// What reading a pack once more gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackRead {
    /// All of it, and its SHA-256 is its ID: nothing is wrong with it.
    Whole,
    /// All of it, and its SHA-256 isn't its ID.
    Wrong,
    /// There is no such file.
    Gone,
    /// The drive, or the file system on it, can't give it: why.
    Lost(String),
    /// It couldn't be read for a reason that says nothing about the pack
    /// (no right to read it, no memory): why.
    Unsure(String),
}

/// The drive a local repository is on (tests give fakes).
pub trait Drive {
    /// Everything written to it is on it, and none of the repository's
    /// files is left in memory: what is read next is the drive's, not what
    /// an earlier step wrote or read.
    ///
    /// # Errors
    ///
    /// It couldn't be written (`syncfs`).
    fn fresh(&self) -> Result<(), String>;
    /// The pack ID (a whole ID), read whole from the drive once more.
    fn read_pack(&self, id: &str) -> PackRead;
    /// The drive still takes a write and gives it back.
    ///
    /// # Errors
    ///
    /// Why it doesn't.
    fn answers(&self) -> Result<(), String>;
}

/// The file `LocalDrive::answers` writes and removes, beside `repo/` in the
/// machine's folder.
pub const PROBE: &str = "bko-backup-probe";
/// Its length: more than a file system keeps in the inode, so it takes
/// blocks of its own.
const PROBE_LEN: usize = 4096;

/// The drive itself, by the repository's folder on it.
#[derive(Debug)]
pub struct LocalDrive {
    repo: PathBuf,
}

impl LocalDrive {
    pub fn new(repo: impl Into<PathBuf>) -> Self {
        LocalDrive { repo: repo.into() }
    }
}

impl Drive for LocalDrive {
    fn fresh(&self) -> Result<(), String> {
        // Synced first: only pages already on the drive can be dropped.
        File::open(&self.repo)
            .and_then(|d| sync_fs(&d))
            .and_then(|()| drop_under(&self.repo))
            .map_err(|e| e.to_string())
    }

    fn read_pack(&self, id: &str) -> PackRead {
        // autorewritten
        if !parse::is_id(id) {
            return PackRead::Unsure(format!("{id:?} isn't a whole pack ID"));
        }
        let pack = self.repo.join("data").join(&id[..2]).join(id);
        match sha256_on_drive(&pack) {
            Ok(sum) if sum == id => PackRead::Whole,
            Ok(_) => PackRead::Wrong,
            Err(e) if e.kind() == ErrorKind::NotFound => PackRead::Gone,
            Err(e) if is_loss(&e) => PackRead::Lost(e.to_string()),
            Err(e) => PackRead::Unsure(e.to_string()),
        }
    }

    fn answers(&self) -> Result<(), String> {
        takes_a_write(&self.repo.with_file_name(PROBE))?;
        gives_a_read(&self.repo.join("config")).map_err(|e| format!("a read from it failed: {e}"))
    }
}

/// `drop_pages` of every file under DIR; symbolic links aren't followed.  A
/// file or folder that can't be opened is left: the check that reads it
/// next meets the same error.
fn drop_under(dir: &Path) -> std::io::Result<()> {
    // autorewritten
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            drop_under(&e.path())?;
        } else if kind.is_file()
            && let Ok(f) = File::open(e.path())
        {
            drop_pages(&f)?;
        }
    }
    Ok(())
}

/// The file system F is on written to its drive.
#[cfg(target_os = "linux")]
fn sync_fs(f: &File) -> std::io::Result<()> {
    // autorewritten
    use std::os::fd::AsRawFd;
    use std::os::raw::c_int;
    // SAFETY: syncfs(2) takes an integer and no pointer.
    unsafe extern "C" {
        safe fn syncfs(fd: c_int) -> c_int;
    }
    match syncfs(f.as_raw_fd()) {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
fn sync_fs(f: &File) -> std::io::Result<()> {
    f.sync_all()
}

/// The pages the system holds in memory of F dropped, those already
/// written to the drive, so that the next read of them asks the drive.
#[cfg(target_os = "linux")]
fn drop_pages(f: &File) -> std::io::Result<()> {
    // autoreviewed: original kept
    use std::os::fd::AsRawFd;
    use std::os::raw::c_int;
    const POSIX_FADV_DONTNEED: c_int = 4;
    // SAFETY: posix_fadvise(2) takes integers and no pointer.
    unsafe extern "C" {
        safe fn posix_fadvise(fd: c_int, offset: i64, len: i64, advice: c_int) -> c_int;
    }
    // From 0 to the end (length 0).  Its result is the error's number, not
    // errno.
    match posix_fadvise(f.as_raw_fd(), 0, 0, POSIX_FADV_DONTNEED) {
        0 => Ok(()),
        e => Err(Error::from_raw_os_error(e)),
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::unnecessary_wraps, reason = "Linux's")]
fn drop_pages(_: &File) -> std::io::Result<()> {
    Ok(())
}

/// The SHA-256 of the plain file P (no symlink), its bytes the drive's and
/// not those in memory.
fn sha256_on_drive(p: &Path) -> std::io::Result<String> {
    if !std::fs::symlink_metadata(p)?.is_file() {
        return Err(Error::other("not a plain file"));
    }
    drop_pages(&File::open(p)?)?;
    bko_holt::bytes::sha256_file(p)
}

/// Whether E is the drive's own word, or its file system's, that it can't
/// give a file: a read error (`EIO`, or the block layer's for a bad medium
/// `ENODATA`, a failing target `EREMOTEIO` and a failed protection check
/// `EILSEQ`), or a damaged inode or block list (`EUCLEAN`, `EBADMSG`).
/// Linux's numbers.
fn is_loss(e: &Error) -> bool {
    // autorewritten
    const EIO: i32 = 5;
    const ENODATA: i32 = 61;
    const EBADMSG: i32 = 74;
    const EILSEQ: i32 = 84;
    const EUCLEAN: i32 = 117;
    const EREMOTEIO: i32 = 121;
    matches!(
        e.raw_os_error(),
        Some(EIO | ENODATA | EBADMSG | EILSEQ | EUCLEAN | EREMOTEIO)
    )
}

/// The drive takes the new file P and gives its bytes back; P is removed
/// again, however that went.  The error: why it doesn't.
fn takes_a_write(p: &Path) -> Result<(), String> {
    // autorewritten
    // Bytes no earlier probe wrote.
    let stamp = format!(
        "{:?} {}\n",
        std::time::SystemTime::now(),
        std::process::id()
    );
    let bytes: Vec<u8> = stamp.bytes().cycle().take(PROBE_LEN).collect();
    let back = written_and_read(p, &bytes);
    let _ = std::fs::remove_file(p);
    match back {
        Ok(b) if b == bytes => Ok(()),
        Ok(_) => Err("it gave back other bytes than it was just given".into()),
        // A full drive takes no new file, but it answers.
        Err(e) if matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => Ok(()),
        Err(e) => Err(format!("a write to it failed: {e}")),
    }
}

/// BYTES written as the new file P, synced, and read back from the drive.
fn written_and_read(p: &Path, bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt;
    // One a stopped check left.
    if let Err(e) = std::fs::remove_file(p)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(e);
    }
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop_pages(&f)?;
    f.rewind()?;
    let mut back = Vec::new();
    f.read_to_end(&mut back)?;
    Ok(back)
}

/// The file P read to its end from the drive, only to see that it can be.
fn gives_a_read(p: &Path) -> std::io::Result<()> {
    let mut f = File::open(p)?;
    drop_pages(&f)?;
    f.read_to_end(&mut Vec::new())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path, m: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    }

    /// A machine's folder with a repository of one pack: the folder, the
    /// pack's ID and its file.
    fn machine(t: &bko_holt::testutil::TempDir) -> (PathBuf, String, PathBuf) {
        let m = t.path().join("m");
        let bytes = vec![7u8; 300_000];
        let id = bko_holt::bytes::sha256_hex(&bytes);
        let xx = m.join("repo/data").join(&id[..2]);
        std::fs::create_dir_all(&xx).unwrap();
        std::fs::write(m.join("repo/config"), b"{}").unwrap();
        std::fs::write(xx.join(&id), bytes).unwrap();
        let p = xx.join(&id);
        (m, id, p)
    }

    #[test]
    fn a_pack_read_again() {
        let t = bko_holt::testutil::TempDir::new("bkob-local");
        let (dir, id, pack) = machine(&t);
        let d = LocalDrive::new(dir.join("repo"));
        assert_eq!(d.read_pack(&id), PackRead::Whole);
        // No right to read it (root has it): not the drive's word.
        if bko_holt::sys::euid() != 0 {
            mode(&pack, 0o000);
            let r = d.read_pack(&id);
            assert!(
                matches!(&r, PackRead::Unsure(e) if e.contains("denied")),
                "{r:?}"
            );
            mode(&pack, 0o600);
        }
        let mut b = std::fs::read(&pack).unwrap();
        b[100_000] ^= 1;
        std::fs::write(&pack, &b).unwrap();
        assert_eq!(d.read_pack(&id), PackRead::Wrong);
        // Cut short.
        std::fs::write(&pack, &b[..1000]).unwrap();
        assert_eq!(d.read_pack(&id), PackRead::Wrong);
        std::fs::remove_file(&pack).unwrap();
        assert_eq!(d.read_pack(&id), PackRead::Gone);
        std::fs::create_dir(&pack).unwrap();
        assert!(matches!(d.read_pack(&id), PackRead::Unsure(_)));
        assert!(matches!(d.read_pack(&id[..8]), PackRead::Unsure(_)));
        assert!(matches!(d.read_pack("../../config"), PackRead::Unsure(_)));
    }

    /// How many pages of P are in memory.
    #[cfg(target_os = "linux")]
    fn in_memory(p: &Path) -> usize {
        use std::os::fd::AsRawFd;
        use std::os::raw::{c_int, c_void};
        // SAFETY: as mman.h declares them on 64-bit Linux.
        unsafe extern "C" {
            fn mmap(
                at: *mut c_void,
                n: usize,
                p: c_int,
                f: c_int,
                fd: c_int,
                o: i64,
            ) -> *mut c_void;
            fn mincore(at: *mut c_void, n: usize, vec: *mut u8) -> c_int;
            fn munmap(at: *mut c_void, n: usize) -> c_int;
        }
        let f = File::open(p).unwrap();
        let n = usize::try_from(f.metadata().unwrap().len()).unwrap();
        // One byte a page, no page smaller than 4 KiB.
        let mut pages = vec![0u8; n.div_ceil(4096)];
        // SAFETY: a new shared read-only mapping of an open file, its
        // address the kernel's choice; PROT_READ and MAP_SHARED are 1.
        let at = unsafe { mmap(std::ptr::null_mut(), n, 1, 1, f.as_raw_fd(), 0) };
        assert_ne!(at.addr(), usize::MAX, "mmap: {}", Error::last_os_error());
        // SAFETY: the mapping just made, and a vector of a byte a page.
        assert_eq!(unsafe { mincore(at, n, pages.as_mut_ptr()) }, 0);
        // SAFETY: the mapping just made, used no more.
        assert_eq!(unsafe { munmap(at, n) }, 0);
        pages.iter().filter(|b| **b & 1 == 1).count()
    }

    /// What was written through memory is on the drive, and no longer in
    /// memory.  In the test program's folder: the temporary one is often
    /// in memory itself, where nothing can be dropped.
    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_is_left_in_memory() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.with_file_name(format!("bkob-fresh-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let stat = std::process::Command::new("stat")
            .args(["-f", "-c", "%T"])
            .arg(&dir)
            .output();
        let kind = stat.map_or_else(
            |e| e.to_string(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        );
        let files = ["repo/config", "repo/index/i", "repo/data/ab/p"].map(|n| dir.join(n));
        for f in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, vec![7u8; 1 << 20]).unwrap();
        }
        let before: Vec<usize> = files.iter().map(|f| in_memory(f)).collect();
        let fresh = LocalDrive::new(dir.join("repo")).fresh();
        let after: Vec<usize> = files.iter().map(|f| in_memory(f)).collect();
        let whole = files
            .iter()
            .all(|f| std::fs::read(f).unwrap() == vec![7u8; 1 << 20]);
        std::fs::remove_dir_all(&dir).unwrap();
        fresh.unwrap();
        assert!(whole);
        if ["ext2/ext3", "xfs", "btrfs", "f2fs"].contains(&kind.as_str()) {
            assert!(before.iter().all(|n| *n > 0), "{before:?}");
            assert_eq!(after, [0, 0, 0], "{kind}");
        } else {
            eprintln!("{} is on {kind}: not tested", dir.display());
        }
        assert!(LocalDrive::new(dir.join("repo")).fresh().is_err());
    }

    #[test]
    fn whose_word_an_error_is() {
        let e = |n: i32| is_loss(&Error::from_raw_os_error(n));
        // A bad sector; ext4's and XFS's damaged extent list and checksum.
        assert!(e(5) && e(61) && e(117) && e(74));
        // Not there, no memory, no right, no such device, read-only.
        for n in [2, 12, 13, 19, 30] {
            assert!(!e(n), "{n}");
        }
        assert!(!is_loss(&Error::other("x")));
    }

    #[test]
    fn a_drive_that_answers() {
        let t = bko_holt::testutil::TempDir::new("bkob-local");
        let (m, ..) = machine(&t);
        let d = LocalDrive::new(m.join("repo"));
        let names = || {
            let mut v: Vec<_> = std::fs::read_dir(&m)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            v.sort();
            v
        };
        let before = names();
        d.answers().unwrap();
        assert_eq!(names(), before, "nothing left");
        // A probe a stopped check left: written anew, and removed.
        std::fs::write(m.join(PROBE), b"left").unwrap();
        d.answers().unwrap();
        assert_eq!(names(), before);
        // It takes no write (as a drive gone read-only; root may write
        // here all the same).
        if bko_holt::sys::euid() != 0 {
            mode(&m, 0o500);
            let e = d.answers().unwrap_err();
            mode(&m, 0o700);
            assert!(e.starts_with("a write to it failed: "), "{e}");
        }
        // Nor gives the repository's config.
        std::fs::remove_file(m.join("repo/config")).unwrap();
        let e = d.answers().unwrap_err();
        assert!(e.starts_with("a read from it failed: "), "{e}");
        assert!(
            LocalDrive::new(t.path().join("none/repo"))
                .answers()
                .is_err()
        );
    }
}
