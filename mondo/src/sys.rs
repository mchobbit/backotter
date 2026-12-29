//! The system calls std has no safe form of, and the opens that can't leave
//! the target.  All of the crate's `unsafe` is here.  Linux, 64-bit.
//!
//! The flags and layouts are those of the kernel's own headers
//! (`asm/fcntl.h`, `linux/openat2.h`, `asm/statfs.h`, `linux/fcntl.h`,
//! `asm-generic/errno*.h`) for x86-64 and arm64.  Another machine's can
//! differ without a word, so it doesn't compile there.

use crate::entry::Time;
use std::ffi::{CString, OsStr, c_char, c_int, c_long, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::ptr::{from_mut, from_ref, null_mut};

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
compile_error!("bko-mondo is for 64-bit Linux on x86-64 or arm64: see sys.rs");

/// Else it's x86-64.  Three of the numbers below differ between the two.
const ARM64: bool = cfg!(target_arch = "aarch64");

const O_WRONLY: c_int = 0o1;
const O_CREAT: c_int = 0o100;
const O_EXCL: c_int = 0o200;
const O_NOCTTY: c_int = 0o400;
const O_NONBLOCK: c_int = 0o4_000;
const O_DIRECTORY: c_int = if ARM64 { 0o40_000 } else { 0o200_000 };
const O_NOFOLLOW: c_int = if ARM64 { 0o100_000 } else { 0o400_000 };
const O_NOATIME: c_int = 0o1_000_000;
const O_CLOEXEC: c_int = 0o2_000_000;
const O_PATH: c_int = 0o10_000_000;

const AT_SYMLINK_NOFOLLOW: c_int = 0x100;
const AT_REMOVEDIR: c_int = 0x200;

/// The same number on every machine, as each call since 5.1.
const NR_OPENAT2: c_long = 437;
/// Older than that rule.
const NR_RENAMEAT2: c_long = if ARM64 { 276 } else { 316 };
const RENAME_NOREPLACE: c_long = 1;
const TCIFLUSH: c_int = 0;
const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_NO_SYMLINKS: u64 = 0x04;
const RESOLVE_BENEATH: u64 = 0x08;

pub const EPERM: i32 = 1;
pub const EIO: i32 = 5;
pub const EBUSY: i32 = 16;
pub const EEXIST: i32 = 17;
pub const EXDEV: i32 = 18;
pub const ENOTDIR: i32 = 20;
pub const EINVAL: i32 = 22;
pub const ENOSPC: i32 = 28;
pub const EROFS: i32 = 30;
pub const EMLINK: i32 = 31;
const ERANGE: i32 = 34;
pub const ENOSYS: i32 = 38;
pub const ENOTEMPTY: i32 = 39;
pub const ELOOP: i32 = 40;
const ENODATA: i32 = 61;
pub const EOPNOTSUPP: i32 = 95;
pub const EDQUOT: i32 = 122;

/// `fs_type`'s answers for the file systems without owners and modes.
pub const MSDOS_SUPER_MAGIC: u64 = 0x4d44;
pub const EXFAT_SUPER_MAGIC: u64 = 0x2011_bab0;

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

/// 120 bytes, all of them words of 64 bits (`f_fsid` is two of 32).
#[repr(C)]
#[derive(Default)]
struct Statfs {
    kind: u64,
    bsize: u64,
    blocks: u64,
    bfree: u64,
    bavail: u64,
    files: u64,
    ffree: u64,
    rest: [u64; 8],
}

const _: () = assert!(size_of::<OpenHow>() == 24);
const _: () = assert!(size_of::<Timespec>() == 16);
const _: () = assert!(size_of::<Statfs>() == 120);

// `safe` are the calls that take numbers alone: they reach none of our memory.
unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn openat(dir: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
    fn mkdirat(dir: c_int, path: *const c_char, mode: u32) -> c_int;
    fn mknodat(dir: c_int, path: *const c_char, mode: u32, dev: u64) -> c_int;
    fn symlinkat(target: *const c_char, dir: c_int, path: *const c_char) -> c_int;
    fn linkat(
        to_dir: c_int,
        to: *const c_char,
        dir: c_int,
        path: *const c_char,
        flags: c_int,
    ) -> c_int;
    fn unlinkat(dir: c_int, path: *const c_char, flags: c_int) -> c_int;
    fn renameat(dir: c_int, from: *const c_char, to_dir: c_int, to: *const c_char) -> c_int;
    fn fchownat(dir: c_int, path: *const c_char, uid: u32, gid: u32, flags: c_int) -> c_int;
    fn fchmodat(dir: c_int, path: *const c_char, mode: u32, flags: c_int) -> c_int;
    fn utimensat(dir: c_int, path: *const c_char, times: *const Timespec, flags: c_int) -> c_int;
    fn lsetxattr(
        path: *const c_char,
        attr: *const c_char,
        value: *const c_void,
        len: usize,
        flags: c_int,
    ) -> c_int;
    fn lgetxattr(path: *const c_char, attr: *const c_char, value: *mut c_void, len: usize)
    -> isize;
    fn llistxattr(path: *const c_char, list: *mut c_char, len: usize) -> isize;
    fn lremovexattr(path: *const c_char, attr: *const c_char) -> c_int;
    fn fstatfs(fd: c_int, out: *mut Statfs) -> c_int;
    safe fn fallocate(fd: c_int, mode: c_int, at: i64, len: i64) -> c_int;
    #[cfg(test)]
    safe fn lseek(fd: c_int, to: i64, how: c_int) -> i64;
    safe fn syncfs(fd: c_int) -> c_int;
    safe fn tcflush(fd: c_int, queue: c_int) -> c_int;
    safe fn geteuid() -> u32;
}

fn invalid() -> io::Error {
    io::Error::from_raw_os_error(EINVAL)
}

fn c(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| invalid())
}

/// The last component of a path; the directory itself where it's empty.
/// Anything that could name something outside the directory is refused
/// here too, whatever the caller has checked.
fn component(name: &[u8]) -> io::Result<CString> {
    if name == b".." || name.contains(&b'/') {
        return Err(invalid());
    }
    c(if name.is_empty() { b"." } else { name })
}

/// What a call that returns 0 or -1 has done.
fn done(r: c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The descriptor a call has just given, or its error.
fn own(fd: c_int) -> io::Result<File> {
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: FD is open: every caller passes what an open has just returned,
    // and keeps no copy, so nothing else closes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// NAME in DIR.  MODE is a new file's.
fn open_at(dir: &File, name: &[u8], flags: c_int, mode: u32) -> io::Result<File> {
    let name = component(name)?;
    // SAFETY: NAME ends in a NUL and outlives the call; the mode is there
    // for O_CREAT and not looked at otherwise.
    own(unsafe { openat(dir.as_raw_fd(), name.as_ptr(), flags | O_CLOEXEC, mode) })
}

/// The directory PATH, which the user named, for `open_dir_beneath`.  Not
/// opened for real: in its place could be a device.  (On musl std drops the
/// `O_PATH`, and `O_DIRECTORY` alone keeps devices out.)
///
/// # Errors
///
/// It isn't there, or isn't a directory.
pub fn open_top(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_DIRECTORY)
        .open(path)
}

/// How both ways below open a directory: not for real, and not through a link.
const DIR_ITSELF: c_int = O_PATH | O_DIRECTORY | O_NOFOLLOW;

/// The directory REL below TOP, as an `O_PATH` descriptor.  No component is
/// followed as a symbolic link; a mount on the way is crossed.  `openat2`
/// where the kernel has it (5.6), else one `openat` with `O_NOFOLLOW` a
/// component.
///
/// # Errors
///
/// A component is missing, a link (`ELOOP` or `ENOTDIR`: that differs by
/// where it is and by the way taken), or not a directory.
pub fn open_dir_beneath(top: &File, rel: &[u8]) -> io::Result<File> {
    match open_dir_openat2(top, rel) {
        // EPERM: an old seccomp filter's answer to a call it doesn't know.
        Err(e) if matches!(e.raw_os_error(), Some(ENOSYS | EPERM)) => open_dir_walk(top, rel),
        r => r,
    }
}

fn open_dir_openat2(top: &File, rel: &[u8]) -> io::Result<File> {
    // autorewritten
    let path = c(if rel.is_empty() { b"." } else { rel })?;
    let how = OpenHow {
        flags: (DIR_ITSELF | O_CLOEXEC).unsigned_abs().into(),
        mode: 0,
        resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
    };
    // SAFETY: PATH ends in a NUL, HOW is the kernel's struct open_how and
    // its size is given; both outlive the call.  Every argument is 64 bits
    // wide, as `syscall` takes them.
    let fd = unsafe {
        syscall(
            NR_OPENAT2,
            c_long::from(top.as_raw_fd()),
            path.as_ptr(),
            from_ref(&how),
            size_of::<OpenHow>(),
        )
    };
    own(c_int::try_from(fd).map_err(|_| invalid())?)
}

fn open_dir_walk(top: &File, rel: &[u8]) -> io::Result<File> {
    let mut dir = open_at(top, b"", DIR_ITSELF, 0)?;
    for name in rel.split(|&b| b == b'/').filter(|n| !n.is_empty()) {
        dir = open_at(&dir, name, DIR_ITSELF, 0)?; // `component` refuses ".."
    }
    Ok(dir)
}

/// The object NAME in DIR itself, `O_PATH | O_NOFOLLOW`: for its metadata
/// (`File::metadata` works on it), never its data.
///
/// # Errors
///
/// It isn't there.
pub fn open_path(dir: &File, name: &[u8]) -> io::Result<File> {
    open_at(dir, name, O_PATH | O_NOFOLLOW, 0)
}

/// DIR, an `O_PATH` descriptor, opened for real: `syncfs` needs that.
///
/// # Errors
///
/// What the file system gives.
pub fn reopen_dir(dir: &File) -> io::Result<File> {
    open_at(dir, b"", O_DIRECTORY | O_NOFOLLOW, 0)
}

/// The regular file NAME in DIR, to read; not a link, not blocking.
///
/// # Errors
///
/// It isn't there, or isn't a regular file.
pub fn open_read(dir: &File, name: &[u8]) -> io::Result<File> {
    // autorewritten
    // Looked at first: opening a device can do something to it.
    only_regular(open_path(dir, name)?)?;
    let flags = O_NOFOLLOW | O_NONBLOCK | O_NOCTTY;
    // Reading would give a restored file another atime than the backup's.
    let file = match open_at(dir, name, flags | O_NOATIME, 0) {
        // Only its owner and root may ask for that.
        Err(e) if e.raw_os_error() == Some(EPERM) => open_at(dir, name, flags, 0),
        r => r,
    }?;
    // And again: something else can have the name by now.
    only_regular(file)
}

fn only_regular(file: File) -> io::Result<File> {
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("not a regular file"))
    }
}

/// A new file, 0600, `O_EXCL | O_NOFOLLOW`.
///
/// # Errors
///
/// `AlreadyExists`, or what the file system gives.
pub fn create_file(dir: &File, name: &[u8]) -> io::Result<File> {
    open_at(dir, name, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
}

/// A new directory, 0700.
///
/// # Errors
///
/// As `create_file`.
pub fn make_dir(dir: &File, name: &[u8]) -> io::Result<()> {
    let name = component(name)?;
    // SAFETY: NAME ends in a NUL and outlives the call.
    done(unsafe { mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) })
}

/// A new device, FIFO or socket: MODE has the type and the permission bits.
///
/// # Errors
///
/// As `create_file`; `PermissionDenied` for a device without the right.
pub fn make_node(dir: &File, name: &[u8], mode: u32, major: u32, minor: u32) -> io::Result<()> {
    let name = component(name)?;
    let dev = device(major, minor)
        .ok_or_else(|| io::Error::other(format!("no such device number: {major}:{minor}")))?;
    // SAFETY: NAME ends in a NUL and outlives the call.
    done(unsafe { mknodat(dir.as_raw_fd(), name.as_ptr(), mode, dev) })
}

/// The C library's form of a device number.  `None` for one the kernel
/// can't hold (12 and 20 bits): it would be cut to another device's.
fn device(major: u32, minor: u32) -> Option<u64> {
    if major > 0xfff || minor > 0xf_ffff {
        return None;
    }
    let (major, minor) = (u64::from(major), u64::from(minor));
    Some((major << 8) | (minor & 0xff) | ((minor & 0xf_ff00) << 12))
}

/// The major and minor number in RDEV, as `stat` gives it: `device`'s other
/// way.
pub fn device_numbers(rdev: u64) -> (u32, u32) {
    let major = (rdev >> 8) & 0xfff;
    let minor = (rdev & 0xff) | ((rdev >> 12) & 0xf_ff00);
    // Never the MAX: they are 12 and 20 bits.
    let short = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    (short(major), short(minor))
}

/// A new symbolic link to TARGET, which needn't be there.
///
/// # Errors
///
/// As `create_file`.
pub fn make_symlink(dir: &File, name: &[u8], target: &[u8]) -> io::Result<()> {
    let (name, target) = (component(name)?, c(target)?);
    // SAFETY: both end in a NUL and outlive the call.
    done(unsafe { symlinkat(target.as_ptr(), dir.as_raw_fd(), name.as_ptr()) })
}

/// The target of the symbolic link NAME in DIR.
///
/// # Errors
///
/// It isn't one, or what the file system gives.
pub fn read_symlink(dir: &File, name: &[u8]) -> io::Result<Vec<u8>> {
    let path = by_number(dir, name)?;
    let target = std::fs::read_link(OsStr::from_bytes(path.as_bytes()))?;
    Ok(target.into_os_string().into_vec())
}

#[cfg(test)]
thread_local! {
    /// The most names a file can have, and the error past it: the tests'
    /// tmpfs takes any number, and FAT, which takes one, can't be mounted.
    pub(crate) static LINKS_MAX: std::cell::Cell<Option<(u64, i32)>> =
        const { std::cell::Cell::new(None) };
}

/// NAME in DIR as another name of TO in `TO_DIR`; TO isn't followed.
///
/// # Errors
///
/// As `create_file`.
pub fn make_link(to_dir: &File, to: &[u8], dir: &File, name: &[u8]) -> io::Result<()> {
    // autorewritten
    #[cfg(test)]
    if let Some((most, e)) = LINKS_MAX.get() {
        use std::os::unix::fs::MetadataExt as _;
        if open_path(to_dir, to)?.metadata()?.nlink() >= most {
            return Err(io::Error::from_raw_os_error(e));
        }
    }
    let (to, name) = (component(to)?, component(name)?);
    let (to_dir, dir) = (to_dir.as_raw_fd(), dir.as_raw_fd());
    // SAFETY: both names end in a NUL and outlive the call.
    done(unsafe { linkat(to_dir, to.as_ptr(), dir, name.as_ptr(), 0) })
}

/// Removes NAME: a directory (`IS_DIR`) only when empty.
///
/// # Errors
///
/// What the file system gives.
pub fn remove(dir: &File, name: &[u8], is_dir: bool) -> io::Result<()> {
    let name = component(name)?;
    let flags = if is_dir { AT_REMOVEDIR } else { 0 };
    // SAFETY: NAME ends in a NUL and outlives the call.
    done(unsafe { unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) })
}

/// NAME in DIR gets the name TO there, which must be free.
///
/// # Errors
///
/// What the file system gives.
pub fn rename(dir: &File, name: &[u8], to: &[u8]) -> io::Result<()> {
    let (name, to) = (component(name)?, component(to)?);
    let dir = dir.as_raw_fd();
    // SAFETY: both names end in a NUL and outlive the call.
    done(unsafe { renameat(dir, name.as_ptr(), dir, to.as_ptr()) })
}

/// As `rename`, and it is an error if something has the name TO.
///
/// # Errors
///
/// `AlreadyExists`, or what the file system gives.
pub fn rename_new(dir: &File, name: &[u8], to: &[u8]) -> io::Result<()> {
    // autorewritten
    match rename_noreplace(dir, name, to) {
        // The kernel or the file system doesn't have it.  A link isn't made
        // over another name either.
        Err(e) if matches!(e.raw_os_error(), Some(ENOSYS | EPERM | EINVAL)) => {
            make_link(dir, name, dir, to)?;
            // Under its name it is there; the other one is only untidy.
            let _ = remove(dir, name, false);
            Ok(())
        }
        r => r,
    }
}

fn rename_noreplace(dir: &File, name: &[u8], to: &[u8]) -> io::Result<()> {
    // autorewritten
    let (name, to) = (component(name)?, component(to)?);
    let dir = c_long::from(dir.as_raw_fd());
    // SAFETY: both names end in a NUL and outlive the call.  Every argument
    // is 64 bits wide, as `syscall` takes them.
    let r = unsafe {
        syscall(
            NR_RENAMEAT2,
            dir,
            name.as_ptr(),
            dir,
            to.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    done(c_int::try_from(r).map_err(|_| invalid())?)
}

/// Drops what was typed on standard input and not read yet.
pub fn forget_input() {
    // Not a terminal: then nothing was typed.
    let _ = tcflush(0, TCIFLUSH);
}

/// The owner of NAME itself.  An empty NAME is DIR (as in the calls below).
///
/// # Errors
///
/// What the file system gives.
pub fn chown(dir: &File, name: &[u8], uid: u32, gid: u32) -> io::Result<()> {
    let name = component(name)?;
    let dir = dir.as_raw_fd();
    // SAFETY: NAME ends in a NUL and outlives the call.
    done(unsafe { fchownat(dir, name.as_ptr(), uid, gid, AT_SYMLINK_NOFOLLOW) })
}

/// The mode of NAME, which the caller knows isn't a symbolic link.
///
/// # Errors
///
/// What the file system gives.
pub fn chmod(dir: &File, name: &[u8], mode: u32) -> io::Result<()> {
    let name = component(name)?;
    // SAFETY: NAME ends in a NUL and outlives the call.
    done(unsafe { fchmodat(dir.as_raw_fd(), name.as_ptr(), mode, 0) })
}

/// The times of NAME itself.
///
/// # Errors
///
/// What the file system gives.
pub fn set_times(dir: &File, name: &[u8], atime: Time, mtime: Time) -> io::Result<()> {
    // autorewritten
    let name = component(name)?;
    let times = [atime, mtime];
    // Two numbers past the last nanosecond mean "now" and "leave it".
    if times.iter().any(|t| t.nsec >= 1_000_000_000) {
        return Err(invalid());
    }
    let times = times.map(|t| Timespec {
        sec: t.sec,
        nsec: t.nsec.into(),
    });
    let dir = dir.as_raw_fd();
    // SAFETY: NAME ends in a NUL, TIMES is the two structs the call reads;
    // both outlive it.
    done(unsafe { utimensat(dir, name.as_ptr(), times.as_ptr(), AT_SYMLINK_NOFOLLOW) })
}

/// NAME in DIR for the calls that take only a path: DIR by its number, so
/// nothing on the way is looked up again.
fn by_number(dir: &File, name: &[u8]) -> io::Result<CString> {
    let dir = format!("/proc/self/fd/{}/", dir.as_raw_fd());
    let name = component(name)?;
    c(&[dir.as_bytes(), name.as_bytes()].concat())
}

/// NAME's attribute ATTR gets this value, whether or not it had one.
///
/// # Errors
///
/// What the file system gives.
pub fn set_xattr(dir: &File, name: &[u8], attr: &[u8], value: &[u8]) -> io::Result<()> {
    let (path, attr) = (by_number(dir, name)?, c(attr)?);
    let (data, len) = (value.as_ptr().cast(), value.len());
    // SAFETY: both strings end in a NUL, VALUE has LEN bytes, and all of
    // them outlive the call.
    done(unsafe { lsetxattr(path.as_ptr(), attr.as_ptr(), data, len, 0) })
}

/// The value of NAME's attribute ATTR; `None` where it isn't there, or the
/// file system has no room for any.
///
/// # Errors
///
/// What the file system gives.
pub fn get_xattr(dir: &File, name: &[u8], attr: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let (path, attr) = (by_number(dir, name)?, c(attr)?);
    read_whole(|buf| {
        let (out, len) = room_in(buf);
        // SAFETY: both strings end in a NUL, OUT has room for LEN bytes, and
        // all of them outlive the call.
        unsafe { lgetxattr(path.as_ptr(), attr.as_ptr(), out, len) }
    })
}

/// The names of an object's attributes; none where the file system has no
/// room for any.
///
/// # Errors
///
/// What the file system gives.
pub fn list_xattrs(dir: &File, name: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    // autorewritten
    let path = by_number(dir, name)?;
    let list = read_whole(|buf| {
        let (out, len) = room_in(buf);
        // SAFETY: PATH ends in a NUL, OUT has room for LEN bytes, and both
        // outlive the call.
        unsafe { llistxattr(path.as_ptr(), out.cast(), len) }
    })?;
    let list = list.unwrap_or_default();
    let names = list.split(|&b| b == 0).filter(|n| !n.is_empty());
    Ok(names.map(<[u8]>::to_vec).collect())
}

/// BUF as the two calls above take it: null for an empty one, which asks for
/// the length alone.
fn room_in(buf: &mut [u8]) -> (*mut c_void, usize) {
    if buf.is_empty() {
        (null_mut(), 0)
    } else {
        (buf.as_mut_ptr().cast(), buf.len())
    }
}

/// All that CALL has to give; `None` where there's nothing to ask for.  CALL
/// writes into the buffer it's handed, and returns how much there is, or -1.
fn read_whole(call: impl Fn(&mut [u8]) -> isize) -> io::Result<Option<Vec<u8>>> {
    // autorewritten
    let mut buf = Vec::new();
    // The length first, then the value: longer by then only if something
    // else writes it, so a few tries do.
    for _ in 0..8 {
        match usize::try_from(call(&mut buf)) {
            Ok(n) if n <= buf.len() => {
                buf.truncate(n);
                return Ok(Some(buf));
            }
            Ok(n) => buf = vec![0; n], // the kernel's own limit is 64 KiB
            Err(_) => {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(ENODATA | EOPNOTSUPP) => return Ok(None),
                    Some(ERANGE) => buf.clear(), // longer now: its length again
                    _ => return Err(e),
                }
            }
        }
    }
    Err(io::Error::from_raw_os_error(ERANGE))
}

/// Takes the attribute ATTR from NAME.
///
/// # Errors
///
/// What the file system gives; `ENODATA` if it isn't there.
pub fn remove_xattr(dir: &File, name: &[u8], attr: &[u8]) -> io::Result<()> {
    let (path, attr) = (by_number(dir, name)?, c(attr)?);
    // SAFETY: both strings end in a NUL and outlive the call.
    done(unsafe { lremovexattr(path.as_ptr(), attr.as_ptr()) })
}

fn statfs(f: &File) -> io::Result<Statfs> {
    let mut s = Statfs::default();
    // SAFETY: S is a whole struct statfs of this machine and outlives the
    // call.
    done(unsafe { fstatfs(f.as_raw_fd(), from_mut(&mut s)) })?;
    Ok(s)
}

/// `statfs`'s type number.
///
/// # Errors
///
/// What the file system gives.
pub fn fs_type(f: &File) -> io::Result<u64> {
    Ok(statfs(f)?.kind)
}

/// How large the blocks of F's file system are, or what it says instead.
///
/// # Errors
///
/// What the file system gives.
pub fn block_size(f: &File) -> io::Result<u64> {
    Ok(statfs(f)?.bsize)
}

/// What is free on a file system; `u64::MAX` where it doesn't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Free {
    pub bytes: u64,
    /// No file takes less, but for the smallest where the file system keeps those
    /// elsewhere.
    pub block: u64,
    /// Inodes.
    pub files: u64,
}

impl Default for Free {
    fn default() -> Self {
        Self {
            bytes: u64::MAX,
            block: 4096,
            files: u64::MAX,
        }
    }
}

/// What is free on F's file system.
///
/// # Errors
///
/// What the file system gives.
pub fn free(f: &File) -> io::Result<Free> {
    // autorewritten
    let s = statfs(f)?;
    let block = s.bsize.max(1);
    // One without a limit, as a tmpfs with `size=0`, says that it has no blocks at all.
    // btrfs and FAT say so of their inodes.
    let or_no_limit = |free: u64, total: u64| if total == 0 { u64::MAX } else { free };
    Ok(Free {
        bytes: or_no_limit(s.bfree.saturating_mul(block), s.blocks),
        block,
        files: or_no_limit(s.ffree, s.files),
    })
}

/// The bytes free on F's file system.
///
/// # Errors
///
/// What the file system gives.
pub fn free_bytes(f: &File) -> io::Result<u64> {
    Ok(free(f)?.bytes)
}

/// Makes LEN bytes of F at AT a hole.  They read as zeros after it, whatever was there;
/// F stays as long as it is.
///
/// # Errors
///
/// `EOPNOTSUPP`: a file system without holes, as FAT.
pub fn punch_hole(f: &File, at: u64, len: u64) -> io::Result<()> {
    // `linux/falloc.h`.  The kernel takes the second only with the first.
    const FALLOC_FL_KEEP_SIZE: c_int = 1;
    const FALLOC_FL_PUNCH_HOLE: c_int = 2;
    let signed = |n: u64| i64::try_from(n).map_err(|_| invalid());
    let mode = FALLOC_FL_KEEP_SIZE | FALLOC_FL_PUNCH_HOLE;
    done(fallocate(f.as_raw_fd(), mode, signed(at)?, signed(len)?))
}

/// How much of F isn't a hole.
///
/// # Errors
///
/// It can't be asked.
#[cfg(test)]
pub fn data_bytes(f: &File) -> io::Result<u64> {
    // autorewritten
    // `linux/fs.h`.
    const SEEK_DATA: c_int = 3;
    const SEEK_HOLE: c_int = 4;
    const ENXIO: i32 = 6;
    let next = |what: c_int, from: i64| match lseek(f.as_raw_fd(), from, what) {
        -1 => Err(io::Error::last_os_error()),
        at => Ok(at),
    };
    let (mut hole, mut total) = (0, 0);
    loop {
        let data = match next(SEEK_DATA, hole) {
            // Only a hole from there on, or the end.
            Err(e) if e.raw_os_error() == Some(ENXIO) => return Ok(total),
            r => r?,
        };
        hole = next(SEEK_HOLE, data)?;
        total += (hole - data).unsigned_abs();
    }
}

/// Writes out everything F's file system holds.  From Linux 5.8 on it also
/// gives the write errors since F was opened, so F has to be opened before
/// the first write.
///
/// # Errors
///
/// Something didn't reach the disk.
pub fn sync_fs(f: &File) -> io::Result<()> {
    done(syncfs(f.as_raw_fd()))
}

/// Whether this runs as root (user namespaces' root too).
pub fn is_root() -> bool {
    geteuid() == 0
}

#[cfg(test)]
pub(crate) mod testing {
    //! What a test of the work's amount measures with.

    use super::{Timespec, c_int};
    use std::time::Duration;

    /// `linux/time.h`.
    const CLOCK_THREAD_CPUTIME_ID: c_int = 3;

    unsafe extern "C" {
        safe fn clock_gettime(clock: c_int, out: &mut Timespec) -> c_int;
    }

    /// The CPU time this thread has had: other programs' isn't in it.
    fn cpu() -> Duration {
        let mut t = Timespec { sec: 0, nsec: 0 };
        assert_eq!(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut t), 0);
        Duration::new(t.sec.try_into().unwrap(), t.nsec.try_into().unwrap())
    }

    /// WORK on N things at once costs about what it does on N things in
    /// PARTS equal parts.  If it grows with the square of their number, it
    /// costs up to PARTS times as much.  A machine with much else to do slows
    /// both down, so no limit in seconds would do; what slows only one of
    /// them down is gone at the next try.
    pub(crate) fn assert_linear(n: usize, parts: usize, work: &dyn Fn(usize)) {
        // autorewritten
        const LIMIT: u32 = 20;
        let cost = |times: usize, n: usize| {
            let before = cpu();
            for _ in 0..times {
                work(n);
            }
            cpu().checked_sub(before).unwrap()
        };
        let mut tries = Vec::new();
        for _ in 0..3 {
            let (whole, split) = (cost(1, n), cost(parts, n / parts));
            if whole < split * LIMIT {
                return;
            }
            tries.push((whole, split));
        }
        panic!("{n} at once, and in {parts} parts: {tries:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::testing::Tmp;
    use std::os::unix::fs::MetadataExt as _;
    use std::os::unix::fs::symlink;

    #[test]
    fn neither_way_in_follows_a_link_or_leaves_the_tree() {
        let t = Tmp::new("beneath");
        std::fs::create_dir_all(t.0.join("a/b")).unwrap();
        std::fs::write(t.0.join("a/f"), b"x").unwrap();
        symlink("a", t.0.join("in")).unwrap();
        symlink("/", t.0.join("out")).unwrap();
        let top = File::open(&t.0).unwrap();
        for open in [open_dir_openat2, open_dir_walk, open_dir_beneath] {
            let ino = |p: &[u8]| open(&top, p).unwrap().metadata().unwrap().ino();
            let want = |p: &str| t.0.join(p).metadata().unwrap().ino();
            assert_eq!(ino(b""), want(""));
            assert_eq!(ino(b"a/b"), want("a/b"));
            let err = |p: &[u8]| open(&top, p).unwrap_err().raw_os_error();
            for link in [&b"in"[..], b"in/b", b"out", b"out/etc", b"a/f"] {
                assert!(
                    matches!(err(link), Some(ELOOP | ENOTDIR)),
                    "{:?} {:?}",
                    link,
                    err(link)
                );
            }
            assert_eq!(err(b"no/b"), Some(2));
            assert!(open(&top, b"..").is_err());
            assert!(open(&top, b"a/../..").is_err());
        }
    }

    #[test]
    fn a_name_with_a_way_out_reaches_no_call() {
        let t = Tmp::new("component");
        let top = File::open(&t.0).unwrap();
        for bad in [&b"../x"[..], b"..", b"/etc/x", b"a\0b"] {
            let r = [
                create_file(&top, bad).err(),
                make_dir(&top, bad).err(),
                remove(&top, bad, false).err(),
                chown(&top, bad, 0, 0).err(),
                chmod(&top, bad, 0).err(),
                set_xattr(&top, bad, b"user.a", b"").err(),
            ];
            for e in r {
                assert_eq!(e.unwrap().raw_os_error(), Some(EINVAL));
            }
        }
    }

    #[test]
    fn only_a_regular_file_is_opened_to_read() {
        let t = Tmp::new("read");
        std::fs::write(t.0.join("f"), b"x").unwrap();
        symlink("f", t.0.join("l")).unwrap();
        let top = File::open(&t.0).unwrap();
        make_node(&top, b"p", 0o010_600, 0, 0).unwrap();
        // Older than its mtime, or `relatime` would leave it anyway.
        let (a, m) = (Time { sec: 5, nsec: 6 }, Time { sec: 7, nsec: 8 });
        set_times(&top, b"f", a, m).unwrap();
        let mut text = String::new();
        let mut f = open_read(&top, b"f").unwrap();
        io::Read::read_to_string(&mut f, &mut text).unwrap();
        let got = f.metadata().unwrap();
        assert_eq!((&text[..], got.atime(), got.atime_nsec()), ("x", 5, 6));
        for bad in [&b"l"[..], b"p", b""] {
            assert!(open_read(&top, bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            open_read(&top, b"no").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_device_number_the_kernel_would_cut_is_refused() {
        assert_eq!(device(8, 1), Some(0x801));
        assert_eq!(device(259, 0x12345), Some(0x1231_0345));
        assert_eq!(device(4095, 0xf_ffff), Some(0xffff_ffff));
        assert_eq!((device(4096, 0), device(0, 1 << 20)), (None, None));
        for (major, minor) in [(8, 1), (259, 0x12345), (4095, 0xf_ffff)] {
            let rdev = device(major, minor).unwrap();
            assert_eq!(device_numbers(rdev), (major, minor));
        }
    }

    #[test]
    fn times_keep_their_nanoseconds_also_before_1970() {
        let t = Tmp::new("times");
        symlink("nowhere", t.0.join("l")).unwrap();
        let top = File::open(&t.0).unwrap();
        let (a, m) = (
            Time {
                sec: -2,
                nsec: 500_000_000,
            },
            Time {
                sec: 1_700_000_000,
                nsec: 123_456_789,
            },
        );
        set_times(&top, b"l", a, m).unwrap();
        let got = open_path(&top, b"l").unwrap().metadata().unwrap();
        assert_eq!((got.atime(), got.atime_nsec()), (-2, 500_000_000));
        assert_eq!(
            (got.mtime(), got.mtime_nsec()),
            (1_700_000_000, 123_456_789)
        );
        // UTIME_NOW and UTIME_OMIT.
        for nsec in [0x3fff_ffff, 0x3fff_fffe] {
            assert!(set_times(&top, b"l", a, Time { sec: 0, nsec }).is_err());
        }
    }

    #[test]
    fn an_attribute_comes_back_as_it_was_set() {
        let t = Tmp::new("xattr");
        std::fs::write(t.0.join("f"), b"x").unwrap();
        let top = File::open(&t.0).unwrap();
        let dir = open_dir_beneath(&top, b"").unwrap(); // O_PATH
        if let Err(e) = set_xattr(&dir, b"f", b"user.a", b"v\0w") {
            assert_eq!(e.raw_os_error(), Some(EOPNOTSUPP));
            eprintln!("skipped: {} takes no user attributes", t.0.display());
            return;
        }
        let get = |n: &[u8], a: &[u8]| get_xattr(&dir, n, a).unwrap();
        assert_eq!(get(b"f", b"user.a").as_deref(), Some(&b"v\0w"[..]));
        set_xattr(&dir, b"f", b"user.empty", b"").unwrap();
        assert_eq!(get(b"f", b"user.empty").as_deref(), Some(&b""[..]));
        set_xattr(&dir, b"", b"user.dir", b"d").unwrap();
        assert_eq!(get(b"", b"user.dir").as_deref(), Some(&b"d"[..]));
        let mut names = list_xattrs(&dir, b"f").unwrap();
        names.retain(|n| n.starts_with(b"user."));
        names.sort();
        assert_eq!(names, [&b"user.a"[..], b"user.empty"]);
        remove_xattr(&dir, b"f", b"user.a").unwrap();
        assert_eq!(get(b"f", b"user.a"), None);
    }

    #[test]
    fn statfs_is_read_in_the_kernels_layout() {
        let proc = File::open("/proc").unwrap();
        assert_eq!(fs_type(&proc).unwrap(), 0x9fa0);
        let t = Tmp::new("statfs");
        let top = File::open(&t.0).unwrap();
        assert!(free_bytes(&top).unwrap() > 0);
        sync_fs(&reopen_dir(&open_path(&top, b"").unwrap()).unwrap()).unwrap();
        // O_PATH can't be synced: what `reopen_dir` is for.
        assert!(sync_fs(&open_path(&top, b"").unwrap()).is_err());
    }
}
