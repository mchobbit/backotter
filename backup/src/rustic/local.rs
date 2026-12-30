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
    use bko_holt::testutil::TempDir;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A machine's folder with a repository of one pack.
    struct Machine {
        dir: TempDir,
        id: String,
        pack: PathBuf,
        drive: LocalDrive,
    }

    impl Machine {
        fn new() -> Self {
            // autorewritten
            let dir = TempDir::new("bkob-local");
            // Longer than is read at a time, and no multiple of it.
            let bytes = vec![7u8; (1 << 20) + 300_000];
            let id = bko_holt::bytes::sha256_hex(&bytes);
            let repo = dir.path().join("repo");
            let pack = repo.join("data").join(&id[..2]).join(&id);
            fs::create_dir_all(pack.parent().unwrap()).unwrap();
            fs::write(&pack, bytes).unwrap();
            fs::write(repo.join("config"), b"{}").unwrap();
            let drive = LocalDrive::new(repo);
            Machine {
                dir,
                id,
                pack,
                drive,
            }
        }

        fn at(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn read(&self) -> PackRead {
            self.drive.read_pack(&self.id)
        }

        /// The names in the machine's folder.
        fn names(&self) -> Vec<String> {
            let rd = fs::read_dir(self.dir.path()).unwrap();
            let mut v: Vec<_> = rd
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            v.sort();
            v
        }
    }

    /// The system's text for error N.
    fn os(n: u32) -> String {
        Error::from_raw_os_error(n.cast_signed()).to_string()
    }

    fn unsure(why: impl Into<String>) -> PackRead {
        PackRead::Unsure(why.into())
    }

    /// What F gives while P has the mode M, for a user the mode stops: None
    /// for root.
    fn with_mode<T>(p: &Path, m: u32, f: impl FnOnce() -> T) -> Option<T> {
        if bko_holt::sys::euid() == 0 {
            return None;
        }
        let was = fs::metadata(p).unwrap().permissions();
        fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        fs::set_permissions(p, was).unwrap();
        Some(r.unwrap())
    }

    #[test]
    fn a_pack_read_again() {
        // autorewritten
        let m = Machine::new();
        assert_eq!(m.read(), PackRead::Whole);
        // No right to it, or to its folder: not the drive's word.
        for p in [&m.pack, m.pack.parent().unwrap()] {
            if let Some(r) = with_mode(p, 0o000, || m.read()) {
                assert_eq!(r, unsure(os(13)));
            }
        }
        let whole = fs::read(&m.pack).unwrap();
        let mut b = whole.clone();
        *b.last_mut().unwrap() ^= 1;
        // One bit other, cut short, empty.
        for wrong in [&b[..], &whole[..1000], &[]] {
            fs::write(&m.pack, wrong).unwrap();
            assert_eq!(m.read(), PackRead::Wrong, "{}", wrong.len());
        }
        fs::remove_file(&m.pack).unwrap();
        assert_eq!(m.read(), PackRead::Gone);
        // A link, to the whole pack or to nothing, and a folder.
        let elsewhere = m.at("elsewhere");
        symlink(&elsewhere, &m.pack).unwrap();
        assert_eq!(m.read(), unsure("not a plain file"));
        fs::write(&elsewhere, &whole).unwrap();
        assert_eq!(m.read(), unsure("not a plain file"));
        fs::remove_file(&m.pack).unwrap();
        fs::create_dir(&m.pack).unwrap();
        assert_eq!(m.read(), unsure("not a plain file"));
        // Its folder gone, and a file in that one's place.
        let xx = m.pack.parent().unwrap();
        fs::remove_dir_all(xx).unwrap();
        assert_eq!(m.read(), PackRead::Gone);
        fs::write(xx, b"").unwrap();
        assert_eq!(m.read(), unsure(os(20)));
    }

    #[test]
    fn only_a_whole_id_is_looked_for() {
        let m = Machine::new();
        let upper = m.id.to_uppercase();
        for id in ["", &m.id[..8], &m.id[1..], &upper, "../../config"] {
            let why = format!("{id:?} isn't a whole pack ID");
            assert_eq!(m.drive.read_pack(id), unsure(why));
        }
    }

    #[test]
    fn whose_word_an_error_is() {
        // EIO, ENODATA, EBADMSG, EILSEQ, EUCLEAN, EREMOTEIO, and no other.
        let lost: Vec<i32> = (0..200)
            .filter(|n| is_loss(&Error::from_raw_os_error(*n)))
            .collect();
        assert_eq!(lost, [5, 61, 74, 84, 117, 121]);
        assert!(!is_loss(&Error::other(os(5))));
    }

    #[test]
    fn a_drive_that_answers() {
        // autorewritten
        let m = Machine::new();
        let probe = m.at(PROBE);
        m.drive.answers().unwrap();
        assert_eq!(m.names(), ["repo"], "nothing left");
        // What a stopped check left, a link too, is removed, not written to.
        fs::write(&probe, b"left").unwrap();
        m.drive.answers().unwrap();
        assert_eq!(m.names(), ["repo"]);
        symlink(m.at("repo/config"), &probe).unwrap();
        m.drive.answers().unwrap();
        assert_eq!(m.names(), ["repo"]);
        assert_eq!(fs::read(m.at("repo/config")).unwrap(), b"{}");
    }

    #[test]
    fn a_drive_that_takes_no_write() {
        // autorewritten
        let m = Machine::new();
        let failed = |n| Err(format!("a write to it failed: {}", os(n)));
        // As a drive gone read-only, but for root.
        if let Some(r) = with_mode(m.dir.path(), 0o500, || m.drive.answers()) {
            assert_eq!(r, failed(13));
        }
        // What is in the way can't be removed (EISDIR; EPERM elsewhere).
        fs::create_dir(m.at(PROBE)).unwrap();
        let n = if cfg!(target_os = "linux") { 21 } else { 1 };
        assert_eq!(m.drive.answers(), failed(n));
        // Not in the way of a link to the repository: the probe is beside
        // the link.
        fs::create_dir(m.at("links")).unwrap();
        symlink("../repo", m.at("links/repo")).unwrap();
        let link = LocalDrive::new(m.at("links/repo"));
        assert_eq!(link.answers(), Ok(()));
        let none = LocalDrive::new(m.at("none/repo"));
        assert_eq!(none.answers(), failed(2));
    }

    #[test]
    fn a_drive_that_gives_no_config() {
        // autorewritten
        let m = Machine::new();
        let config = m.at("repo/config");
        let failed = |n| Err(format!("a read from it failed: {}", os(n)));
        fs::remove_file(&config).unwrap();
        assert_eq!(m.drive.answers(), failed(2));
        // One that opens, but can't be read.
        fs::create_dir(&config).unwrap();
        assert_eq!(m.drive.answers(), failed(21));
        assert_eq!(m.names(), ["repo"]);
    }

    #[test]
    fn a_repository_that_is_not_there() {
        let m = Machine::new();
        m.drive.fresh().unwrap();
        assert_eq!(LocalDrive::new(m.at("none")).fresh(), Err(os(2)));
    }

    /// `posix_fadvise` gives its error, and leaves errno alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pipe_has_no_pages() {
        let (r, _w) = std::io::pipe().unwrap();
        let e = drop_pages(&File::from(std::os::fd::OwnedFd::from(r))).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(29), "{e}");
    }

    /// How many pages of P are in memory.
    #[cfg(target_os = "linux")]
    fn in_memory(p: &Path) -> usize {
        // autoreviewed: original kept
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

    /// A folder removed at the end, after a panic too.
    #[cfg(target_os = "linux")]
    struct Folder(PathBuf);

    #[cfg(target_os = "linux")]
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What was written through memory is on the drive, and no longer in
    /// memory.  In the test program's folder: the temporary one is often
    /// in memory itself, where nothing can be dropped.
    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_is_left_in_memory() {
        // autorewritten
        let exe = std::env::current_exe().unwrap();
        let dir = exe.with_file_name(format!("bkob-fresh-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dir = Folder(dir);
        let bytes = vec![7u8; 2 << 20];
        let files = ["repo/config", "repo/index/i", "repo/data/ab/p"].map(|n| dir.0.join(n));
        for f in &files {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, &bytes).unwrap();
        }
        let before = files.each_ref().map(|f| in_memory(f));
        LocalDrive::new(dir.0.join("repo")).fresh().unwrap();
        let after = files.each_ref().map(|f| in_memory(f));
        assert!(files.iter().all(|f| fs::read(f).unwrap() == bytes));
        let stat = std::process::Command::new("stat")
            .args(["-f", "-c", "%T"])
            .arg(&dir.0)
            .output();
        let kind = stat.map_or_else(
            |e| e.to_string(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        );
        if ["ext2/ext3", "xfs", "btrfs", "f2fs"].contains(&kind.as_str()) {
            assert!(before.iter().all(|n| *n > 0), "{before:?}");
            assert_eq!(after, [0, 0, 0], "{kind}");
        } else {
            eprintln!("{} is on {kind}: not tested", dir.0.display());
        }
    }

    /// Drives that fail: a thread some of whose system calls a filter
    /// answers (seccomp(2)), which needs no right.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod faults {
        use super::*;
        use std::os::raw::{c_int, c_ulong};

        /// A system call's number on x86-64, and on arm64.
        type Call = (u32, u32);
        const READ: Call = (0, 63);
        const WRITE: Call = (1, 64);
        const LSEEK: Call = (8, 62);
        const FSYNC: Call = (74, 82);
        /// unlink(2); arm64 has only unlinkat(2).
        const UNLINK: Call = (87, 35);
        const FADVISE: Call = (221, 223);
        const SYNCFS: Call = (306, 267);

        /// What F gives in a thread where every one of the CALLS fails with
        /// its errno, or, that being 0, does nothing and gives 0.
        fn failing<T: Send>(calls: &[(Call, u32)], f: impl FnOnce() -> T + Send) -> T {
            // autorewritten
            std::thread::scope(|s| {
                let t = s.spawn(|| {
                    for (call, errno) in calls {
                        filter(*call, *errno).unwrap();
                    }
                    f()
                });
                t.join().unwrap()
            })
        }

        /// Whether a thread may filter its calls here: some containers, old
        /// kernels and qemu-user refuse it.
        fn can_fail() -> bool {
            let tried = std::thread::spawn(|| filter(LSEEK, 0)).join().unwrap();
            let Err(e) = tried else { return true };
            // EPERM, EACCES, EINVAL, ENOSYS.
            assert!(matches!(e.raw_os_error(), Some(1 | 13 | 22 | 38)), "{e}");
            eprintln!("no filter of system calls here ({e}): not tested");
            false
        }

        /// This thread's CALLs answered with ERRNO from now on.
        fn filter(call: Call, errno: u32) -> std::io::Result<()> {
            // autorewritten
            /// `struct sock_filter`: code, the jumps if true and if false,
            /// and the operand.
            #[repr(C)]
            struct Op(u16, u8, u8, u32);
            /// `struct sock_fprog`.
            #[repr(C)]
            struct Program(u16, *const Op);
            // SAFETY: as sys/prctl.h declares it.
            unsafe extern "C" {
                fn prctl(op: c_int, ...) -> c_int;
            }
            const NO_NEW_PRIVS: c_int = 38;
            const SECCOMP: c_int = 22;
            const MODE_FILTER: c_ulong = 2;
            let (x86, arm) = call;
            let nr = if cfg!(target_arch = "x86_64") {
                x86
            } else {
                arm
            };
            let ops = [
                // The call's number; is it NR?  Then ERRNO, else allowed.
                Op(0x20, 0, 0, 0),
                Op(0x15, 0, 1, nr),
                Op(0x06, 0, 0, 0x0005_0000 | errno),
                Op(0x06, 0, 0, 0x7fff_0000),
            ];
            let program = Program(4, ops.as_ptr());
            let (on, none): (c_ulong, c_ulong) = (1, 0);
            // SAFETY: this option takes four integers and no pointer.
            if unsafe { prctl(NO_NEW_PRIVS, on, none, none, none) } != 0 {
                return Err(Error::last_os_error());
            }
            // SAFETY: a program of four operations, all alive; the kernel
            // copies them.
            if unsafe { prctl(SECCOMP, MODE_FILTER, &raw const program) } != 0 {
                return Err(Error::last_os_error());
            }
            Ok(())
        }

        /// The pack is read from the drive, and an error on the way, too, is
        /// the drive's word or isn't.
        #[test]
        fn a_pack_that_cannot_be_read() {
            // autorewritten
            if !can_fail() {
                return;
            }
            let m = Machine::new();
            for call in [FADVISE, READ] {
                for n in [5, 61, 74, 84, 117, 121] {
                    let r = failing(&[(call, n)], || m.read());
                    assert_eq!(r, PackRead::Lost(os(n)));
                }
                // No memory, no such device.
                for n in [12, 19] {
                    let r = failing(&[(call, n)], || m.read());
                    assert_eq!(r, unsure(os(n)));
                }
            }
            // Dropped from memory before it is read.
            let r = failing(&[(READ, 5), (FADVISE, 12)], || m.read());
            assert_eq!(r, unsure(os(12)));
        }

        /// What `fresh` gives of the repository P when no file's pages can
        /// be dropped: EIO, unless it comes to no file.
        fn dropping(p: &Path) -> Result<(), String> {
            let calls = [(SYNCFS, 0), (FADVISE, 5)];
            failing(&calls, || LocalDrive::new(p).fresh())
        }

        #[test]
        fn a_drive_that_cannot_be_made_fresh() {
            // autorewritten
            if !can_fail() {
                return;
            }
            let m = Machine::new();
            let repo = m.at("repo");
            assert_eq!(dropping(&repo), Err(os(5)));
            // Synced before anything is dropped.
            let calls = [(SYNCFS, 28), (FADVISE, 5)];
            assert_eq!(failing(&calls, || m.drive.fresh()), Err(os(28)));
            // The pack alone, three folders down.
            fs::remove_file(m.at("repo/config")).unwrap();
            assert_eq!(dropping(&repo), Err(os(5)));
            // What can't be opened is left, and no error.
            for p in [&m.pack, m.pack.parent().unwrap()] {
                if let Some(r) = with_mode(p, 0o000, || dropping(&repo)) {
                    assert_eq!(r, Ok(()));
                }
            }
            // Links aren't followed, to a file or to a folder.
            fs::rename(m.at("repo/data"), m.at("data")).unwrap();
            symlink(m.at("data"), m.at("repo/data")).unwrap();
            fs::write(m.at("config"), b"{}").unwrap();
            symlink(m.at("config"), m.at("repo/config")).unwrap();
            assert_eq!(dropping(&repo), Ok(()));
            // But the repository itself may be one.
            fs::write(m.at("repo/key"), b"").unwrap();
            symlink("repo", m.at("link")).unwrap();
            assert_eq!(dropping(&m.at("link")), Err(os(5)));
        }

        /// The files after one that is left are dropped all the same.  Which
        /// of two names a folder gives first is the file system's choice, so
        /// each of them is once the one that is left.
        #[test]
        fn what_is_left_stops_nothing() {
            // autorewritten
            if !can_fail() {
                return;
            }
            let m = Machine::new();
            let files = m.at("files");
            fs::create_dir(&files).unwrap();
            for name in ["a", "b"] {
                fs::write(files.join(name), b"").unwrap();
            }
            for left in ["a", "b"] {
                if let Some(r) = with_mode(&files.join(left), 0o000, || dropping(&files)) {
                    assert_eq!(r, Err(os(5)), "{left} can't be opened");
                }
                let dir = m.at(&format!("link-{left}"));
                fs::create_dir(&dir).unwrap();
                for name in ["a", "b"] {
                    if name == left {
                        symlink("nothing", dir.join(name)).unwrap();
                    } else {
                        fs::write(dir.join(name), b"").unwrap();
                    }
                }
                assert_eq!(dropping(&dir), Err(os(5)), "{left} is a link");
            }
        }

        /// Whatever the drive makes of the probe, nothing of it stays.
        #[test]
        fn a_probe_that_goes_wrong() {
            // autorewritten
            if !can_fail() {
                return;
            }
            let m = Machine::new();
            let answers = |calls: &[(Call, u32)]| {
                let r = failing(calls, || m.drive.answers());
                assert_eq!(m.names(), ["repo"]);
                r
            };
            let failed = |why: &str| Err(format!("a write to it failed: {why}"));
            for call in [FSYNC, FADVISE, LSEEK, READ] {
                assert_eq!(answers(&[(call, 5)]), failed(&os(5)));
            }
            // Too large for the user's limit, or gone read-only.
            for n in [27, 30] {
                assert_eq!(answers(&[(FSYNC, n)]), failed(&os(n)));
            }
            // Nothing of it is taken.
            let r = answers(&[(WRITE, 0)]);
            assert_eq!(r, failed("failed to write whole buffer"));
            // Synced before it is dropped from memory.
            let r = answers(&[(FSYNC, 5), (FADVISE, 28)]);
            assert_eq!(r, failed(&os(5)));
            // Not rewound, it gives nothing back.
            let other = "it gave back other bytes than it was just given";
            assert_eq!(answers(&[(LSEEK, 0)]), Err(other.into()));
            // Full, or the user's quota is (ENOSPC, EDQUOT): it answers,
            for n in [28, 122] {
                assert_eq!(answers(&[(FSYNC, n)]), Ok(()));
            }
            // if it gives the config, which is asked of it, not of memory.
            let unread = |n| Err(format!("a read from it failed: {}", os(n)));
            assert_eq!(answers(&[(FADVISE, 28)]), unread(28));
            fs::remove_file(m.at("repo/config")).unwrap();
            assert_eq!(answers(&[(FSYNC, 28)]), unread(2));
        }

        /// The probe itself, kept by a removal that finds nothing (ENOENT).
        #[test]
        fn what_the_probe_is() {
            // autorewritten
            if !can_fail() {
                return;
            }
            let m = Machine::new();
            let probe = m.at("bko-backup-probe");
            let kept = || failing(&[(UNLINK, 2)], || m.drive.answers());
            let [one, two] = [(), ()].map(|()| {
                kept().unwrap();
                let md = fs::symlink_metadata(&probe).unwrap();
                assert_eq!((md.len(), md.permissions().mode()), (4096, 0o100_600));
                let bytes = fs::read(&probe).unwrap();
                fs::remove_file(&probe).unwrap();
                bytes
            });
            assert!(one != two, "bytes an earlier probe wrote");
            assert!(!one.contains(&0), "not filled");
            // It is a new file: one that came in between isn't written to.
            symlink(m.at("repo/config"), &probe).unwrap();
            assert_eq!(kept(), Err(format!("a write to it failed: {}", os(17))));
            assert_eq!(fs::read(m.at("repo/config")).unwrap(), b"{}");
        }
    }
}
