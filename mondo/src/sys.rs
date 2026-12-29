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
    use super::testing::assert_linear;
    use super::*;
    use crate::target::testing::Tmp;
    use std::cell::RefCell;
    use std::fs;
    use std::io::ErrorKind::{AlreadyExists, NotFound};
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, symlink};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    const FIFO: u32 = 0o010_000;
    const SOCKET: u32 = 0o140_000;
    const BLOCK: u32 = 0o060_000;
    const EAGAIN: i32 = 11;

    /// A directory of the test's own, and it opened.
    fn tmp(name: &str) -> (Tmp, File) {
        let t = Tmp::new(&format!("sys-{name}"));
        let top = File::open(&t.0).unwrap();
        (t, top)
    }

    fn raw<T>(r: io::Result<T>) -> Option<i32> {
        r.err().and_then(|e| e.raw_os_error())
    }

    fn time(sec: i64, nsec: u32) -> Time {
        Time { sec, nsec }
    }

    // What the kernel says to a call, set by the test: a filter (seccomp)
    // on one thread, which nothing else in the process notices.  It shows
    // a call's exact arguments, and errors no file system gives at will.

    const ON_ARM64: bool = cfg!(target_arch = "aarch64");
    const fn nr(x86_64: c_long, arm64: c_long) -> c_long {
        if ON_ARM64 { arm64 } else { x86_64 }
    }
    const NR_IOCTL: c_long = nr(16, 29);
    const NR_GETEUID: c_long = nr(107, 175);
    const NR_FSTATFS: c_long = nr(138, 44);
    const NR_LSETXATTR: c_long = nr(189, 6);
    const NR_LGETXATTR: c_long = nr(192, 9);
    const NR_LLISTXATTR: c_long = nr(195, 12);
    const NR_LREMOVEXATTR: c_long = nr(198, 15);
    const NR_CLOCK_GETTIME: c_long = nr(228, 113);
    const NR_OPENAT: c_long = nr(257, 56);
    const NR_MKDIRAT: c_long = nr(258, 34);
    const NR_MKNODAT: c_long = nr(259, 33);
    const NR_FCHOWNAT: c_long = nr(260, 54);
    const NR_UNLINKAT: c_long = nr(263, 35);
    const NR_RENAMEAT: c_long = nr(264, 38);
    const NR_LINKAT: c_long = nr(265, 37);
    const NR_SYMLINKAT: c_long = nr(266, 36);
    const NR_FCHMODAT: c_long = nr(268, 53);
    const NR_UTIMENSAT: c_long = nr(280, 88);
    const NR_FALLOCATE: c_long = nr(285, 47);
    const NR_SYNCFS: c_long = nr(306, 267);
    const NR_CLOSE_RANGE: c_long = 436;

    /// musl adds it to every open; no argument below has this bit.
    const O_LARGEFILE: c_int = if ON_ARM64 { 0o400_000 } else { 0o100_000 };

    /// The call with this number, if the arguments at these places are these
    /// (their low 32 bits), isn't made and gives this error; 0 is success.
    type Rule<'a> = (c_long, &'a [(u32, c_int)], i32);

    /// `struct sock_filter` and `struct sock_fprog` (`linux/filter.h`).
    #[repr(C)]
    struct Op {
        code: u16,
        if_true: u8,
        if_false: u8,
        k: u32,
    }
    #[repr(C)]
    struct Program {
        len: u16,
        ops: *const Op,
    }

    unsafe extern "C" {
        fn prctl(what: c_int, ...) -> c_int;
        fn fstatvfs(fd: c_int, out: *mut [u64; 32]) -> c_int;
    }

    /// This thread gets the rule, for good.
    fn install((number, args, error): Rule<'_>) -> io::Result<()> {
        // autorewritten
        const LOAD: u16 = 0x20;
        const AND: u16 = 0x54;
        const SKIP_IF_EQUAL: u16 = 0x15;
        const RETURN: u16 = 0x06;
        const ALLOW: u32 = 0x7fff_0000;
        const ERRNO: u32 = 0x0005_0000;
        const PR_SET_SECCOMP: c_int = 22;
        const PR_SET_NO_NEW_PRIVS: c_int = 38;
        const SECCOMP_MODE_FILTER: c_long = 2;

        let op = |code, if_true, k| Op {
            code,
            if_true,
            if_false: 0,
            k,
        };
        // `struct seccomp_data`: the number is at 0, the arguments from 16.
        let number = (0, c_int::try_from(number).unwrap());
        let args = args.iter().map(|&(place, want)| (16 + 8 * place, want));
        let mut ops = Vec::new();
        for (offset, want) in std::iter::once(number).chain(args) {
            ops.push(op(LOAD, 0, offset));
            ops.push(op(AND, 0, !O_LARGEFILE.cast_unsigned()));
            ops.push(op(SKIP_IF_EQUAL, 1, want.cast_unsigned()));
            ops.push(op(RETURN, 0, ALLOW));
        }
        ops.push(op(RETURN, 0, ERRNO | error.cast_unsigned()));
        let program = Program {
            len: ops.len().try_into().unwrap(),
            ops: ops.as_ptr(),
        };
        let (yes, no): (c_long, c_long) = (1, 0);
        // SAFETY: it takes numbers alone.
        done(unsafe { prctl(PR_SET_NO_NEW_PRIVS, yes, no, no, no) })?;
        // SAFETY: PROGRAM is a struct sock_fprog with the true number of
        // OPS; the kernel copies both before the call returns.
        done(unsafe { prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, from_ref(&program)) })
    }

    /// What WORK gives on a thread with these rules.  `None`, and said aloud,
    /// where a thread can't have any.
    fn under<T: Send>(rules: &[Rule<'_>], work: impl FnOnce() -> T + Send) -> Option<T> {
        let ruled = || match rules.iter().try_for_each(|&rule| install(rule)) {
            Ok(()) => Some(work()),
            Err(e) => {
                eprintln!("skipped: no seccomp filter here: {e}");
                None
            }
        };
        std::thread::scope(|s| s.spawn(ruled).join()).unwrap()
    }

    /// CALL makes the system call with these arguments, and hands on its
    /// error as it is.
    #[track_caller]
    fn assert_asks<T: Send>(
        number: c_long,
        args: &[(u32, c_int)],
        call: impl FnOnce() -> io::Result<T> + Send,
    ) {
        if let Some(e) = under(&[(number, args, EDQUOT)], || raw(call())) {
            assert_eq!(e, Some(EDQUOT), "call {number} with {args:?}");
        }
    }

    #[test]
    fn each_call_has_its_exact_arguments_and_its_error_comes_back() {
        // autorewritten
        let (_t, top) = tmp("arguments");
        create_file(&top, b"f").unwrap();
        let (d, f) = (&top, b"f");
        let fd = top.as_raw_fd();
        let now = time(1, 2);

        let new = O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC;
        let made = [(0, fd), (2, new), (3, 0o600)];
        assert_asks(NR_OPENAT, &made, || create_file(d, b"x"));
        let read = O_NOFOLLOW | O_NONBLOCK | O_NOCTTY | O_CLOEXEC;
        let read = [(0, fd), (2, read | O_NOATIME)];
        assert_asks(NR_OPENAT, &read, || open_read(d, f));
        let itself = [(0, fd), (2, O_PATH | O_NOFOLLOW | O_CLOEXEC)];
        assert_asks(NR_OPENAT, &itself, || open_path(d, f));
        let real = [(0, fd), (2, O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)];
        assert_asks(NR_OPENAT, &real, || reopen_dir(d));
        // By plain numbers, here and for `renameat2`, to test the constants too.
        let how_size = [(0, fd), (3, 24)];
        assert_asks(437, &how_size, || open_dir_beneath(d, b"x"));

        assert_asks(NR_MKDIRAT, &[(0, fd), (2, 0o700)], || make_dir(d, b"x"));
        let device = [(0, fd), (2, 0o067_640), (3, 0x1231_0345)];
        assert_asks(NR_MKNODAT, &device, || {
            make_node(d, b"x", BLOCK | 0o7640, 259, 0x12345)
        });
        assert_asks(NR_SYMLINKAT, &[(1, fd)], || make_symlink(d, b"x", b"f"));
        let link = [(0, fd), (2, fd), (4, 0)];
        assert_asks(NR_LINKAT, &link, || make_link(d, f, d, b"x"));
        assert_asks(NR_UNLINKAT, &[(0, fd), (2, 0)], || remove(d, f, false));
        assert_asks(NR_UNLINKAT, &[(0, fd), (2, 0x200)], || remove(d, f, true));
        assert_asks(NR_RENAMEAT, &[(0, fd), (2, fd)], || rename(d, f, b"x"));
        let no_replace = [(0, fd), (2, fd), (4, 1)];
        assert_asks(nr(316, 276), &no_replace, || rename_new(d, f, b"x"));

        let owner = [(0, fd), (2, 7), (3, 8), (4, 0x100)];
        assert_asks(NR_FCHOWNAT, &owner, || chown(d, f, 7, 8));
        let mode = [(0, fd), (2, 0o4751)];
        assert_asks(NR_FCHMODAT, &mode, || chmod(d, f, 0o4751));
        let link_itself = [(0, fd), (3, 0x100)];
        assert_asks(NR_UTIMENSAT, &link_itself, || set_times(d, f, now, now));
        let create_or_replace = [(3, 3), (4, 0)];
        assert_asks(NR_LSETXATTR, &create_or_replace, || {
            set_xattr(d, f, b"user.a", b"123")
        });
        // Null and 0; a real buffer's address ends in 32 zero bits only by a rare chance.
        let only_length = [(2, 0), (3, 0)];
        assert_asks(NR_LGETXATTR, &only_length, || get_xattr(d, f, b"user.a"));
        let only_length = [(1, 0), (2, 0)];
        assert_asks(NR_LLISTXATTR, &only_length, || list_xattrs(d, f));
        assert_asks(NR_LREMOVEXATTR, &[], || remove_xattr(d, f, b"user.a"));

        assert_asks(NR_FSTATFS, &[(0, fd)], || free(d));
        assert_asks(NR_FSTATFS, &[(0, fd)], || free_bytes(d));
        assert_asks(NR_FSTATFS, &[(0, fd)], || fs_type(d));
        assert_asks(NR_FSTATFS, &[(0, fd)], || block_size(d));
        let keep_size_and_punch = [(0, fd), (1, 3), (2, 4096), (3, 8192)];
        assert_asks(NR_FALLOCATE, &keep_size_and_punch, || {
            punch_hole(d, 4096, 8192)
        });
        assert_asks(NR_SYNCFS, &[(0, fd)], || sync_fs(d));
        // TCFLSH of standard input.  It gives no error, but errno has it.
        assert_asks(NR_IOCTL, &[(0, 0), (1, 0x540b), (2, 0)], || {
            forget_input();
            Err::<(), _>(io::Error::last_os_error())
        });
    }

    #[test]
    fn a_name_with_a_way_out_reaches_no_call() {
        // autorewritten
        let (_t, top) = tmp("component");
        let d = &top;
        let now = time(1, 2);
        let check = || {
            for bad in [&b"../x"[..], b"..", b"/etc/x", b"x/", b"a\0b"] {
                let refused = [
                    raw(open_path(d, bad)),
                    raw(open_read(d, bad)),
                    raw(create_file(d, bad)),
                    raw(make_dir(d, bad)),
                    // The name is looked at before the number.
                    raw(make_node(d, bad, FIFO, 4096, 0)),
                    raw(make_symlink(d, bad, b"x")),
                    raw(make_link(d, bad, d, b"x")),
                    raw(make_link(d, b"x", d, bad)),
                    raw(remove(d, bad, false)),
                    raw(rename(d, bad, b"x")),
                    raw(rename(d, b"x", bad)),
                    raw(rename_new(d, bad, b"x")),
                    raw(rename_new(d, b"x", bad)),
                    raw(read_symlink(d, bad)),
                    raw(chown(d, bad, 0, 0)),
                    raw(chmod(d, bad, 0)),
                    raw(set_times(d, bad, now, now)),
                    raw(set_xattr(d, bad, b"user.a", b"")),
                    raw(get_xattr(d, bad, b"user.a")),
                    raw(list_xattrs(d, bad)),
                    raw(remove_xattr(d, bad, b"user.a")),
                ];
                assert_eq!(refused, [Some(EINVAL); 21], "{bad:?}");
            }
            let others = [
                raw(make_symlink(d, b"x", b"a\0b")),
                raw(set_xattr(d, b"x", b"a\0b", b"")),
                raw(get_xattr(d, b"x", b"a\0b")),
                raw(remove_xattr(d, b"x", b"a\0b")),
                raw(punch_hole(d, 1 << 63, 1)),
                raw(punch_hole(d, 0, 1 << 63)),
            ];
            assert_eq!(others, [Some(EINVAL); 6]);
        };
        // Whatever reaches the kernel gets another error from it.  So a fault
        // shows, and does no harm: some of these calls would change "..".
        let nothing_reached = [
            NR_OPENAT,
            NR_MKDIRAT,
            NR_MKNODAT,
            NR_SYMLINKAT,
            NR_LINKAT,
            NR_UNLINKAT,
            NR_RENAMEAT,
            NR_RENAMEAT2,
            NR_FCHOWNAT,
            NR_FCHMODAT,
            NR_UTIMENSAT,
            NR_LSETXATTR,
            NR_LGETXATTR,
            NR_LLISTXATTR,
            NR_LREMOVEXATTR,
            NR_FALLOCATE,
        ]
        .map(|call| (call, &[][..], EIO));
        if under(&nothing_reached, check).is_none() {
            check();
        }
        // These only look like one.
        open_path(d, b".").unwrap();
        make_dir(d, b"..x").unwrap();
    }

    /// The flags F was opened with; of what `openat` alone looks at (`O_CREAT`,
    /// `O_EXCL`, `O_NOCTTY`) the kernel keeps nothing.
    fn flags(f: &File) -> c_int {
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).unwrap();
        let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).unwrap();
        c_int::from_str_radix(flags.trim(), 8).unwrap() & !O_LARGEFILE
    }

    #[test]
    fn the_top_is_a_directory_and_not_opened_for_real() {
        let (t, _top) = tmp("top");
        symlink(".", t.0.join("l")).unwrap();
        // The user named it, so a link is as good.
        let top = open_top(&t.0.join("l")).unwrap();
        // On musl std drops the O_PATH.
        let dropped = if cfg!(target_env = "musl") { O_PATH } else { 0 };
        let want = O_PATH | O_DIRECTORY | O_CLOEXEC;
        assert_eq!(flags(&top) | dropped, want);
    }

    type WayIn = fn(&File, &[u8]) -> io::Result<File>;

    /// Both ways in, and the choice between them; without `openat2`, and said
    /// aloud, where the kernel or a filter doesn't have it.
    fn ways_in(top: &File) -> Vec<WayIn> {
        let mut ways: Vec<WayIn> = vec![open_dir_walk, open_dir_beneath];
        match raw(open_dir_openat2(top, b"")) {
            Some(ENOSYS | EPERM) => eprintln!("skipped: no openat2 here"),
            _ => ways.push(open_dir_openat2),
        }
        ways
    }

    #[test]
    fn neither_way_in_follows_a_link_or_leaves_the_tree() {
        // autorewritten
        let (t, top) = tmp("beneath");
        fs::create_dir_all(t.0.join("a/b")).unwrap();
        fs::write(t.0.join("a/f"), b"x").unwrap();
        symlink("a", t.0.join("in")).unwrap();
        symlink("/", t.0.join("out")).unwrap();
        symlink("b", t.0.join("a/last")).unwrap();
        let root = open_top(Path::new("/")).unwrap();
        let itself = O_PATH | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC;
        for open in ways_in(&top) {
            assert_eq!(flags(&open(&top, b"a").unwrap()), itself);
            // A mount on the way is no obstacle.
            assert_eq!(fs_type(&open(&root, b"proc").unwrap()).unwrap(), 0x9fa0);
            for good in ["", "a", "a/b", "a//b/"] {
                let got = open(&top, good.as_bytes()).unwrap().metadata().unwrap();
                let want = t.0.join(good).metadata().unwrap();
                assert_eq!((got.dev(), got.ino()), (want.dev(), want.ino()), "{good}");
            }
            let err = |path: &[u8]| raw(open(&top, path));
            for path in [&b"in"[..], b"in/b", b"out", b"out/etc", b"a/last"] {
                assert!(matches!(err(path), Some(ELOOP | ENOTDIR)), "{path:?}");
            }
            for file in [&b"a/f"[..], b"a/f/x"] {
                assert_eq!(err(file), Some(ENOTDIR), "{file:?}");
            }
            assert_eq!(open(&top, b"no/b").unwrap_err().kind(), NotFound);
            // EAGAIN: `openat2` isn't sure where a ".." leads while anything on
            // the machine is renamed.
            for out in [&b".."[..], b"a/../.."] {
                let refused = matches!(err(out), Some(EXDEV | EINVAL | EAGAIN));
                assert!(refused, "{out:?}");
            }
            assert_eq!(err(b"a\0b"), Some(EINVAL));
        }
    }

    #[test]
    fn a_kernel_without_openat2_gets_the_walk() {
        // autorewritten
        let (t, top) = tmp("walk");
        fs::create_dir_all(t.0.join("a/b")).unwrap();
        let ino = || open_dir_beneath(&top, b"a/b").map(|f| f.metadata().unwrap().ino());
        let want = t.0.join("a/b").metadata().unwrap().ino();
        for unknown in [ENOSYS, EPERM] {
            if let Some(got) = under(&[(NR_OPENAT2, &[], unknown)], ino) {
                assert_eq!(got.unwrap(), want);
            }
        }
        // Any other error is the answer.
        for error in [EIO, EXDEV, ELOOP, EINVAL] {
            if let Some(got) = under(&[(NR_OPENAT2, &[], error)], ino) {
                assert_eq!(raw(got), Some(error));
            }
        }
    }

    #[test]
    fn only_a_regular_file_is_opened_to_read() {
        // autorewritten
        let (t, top) = tmp("read");
        fs::write(t.0.join("f"), b"x").unwrap();
        symlink("f", t.0.join("l")).unwrap();
        make_node(&top, b"p", FIFO | 0o600, 0, 0).unwrap();
        // Older than its mtime, or `relatime` would leave it anyway.
        set_times(&top, b"f", time(5, 6), time(7, 8)).unwrap();
        let mut text = String::new();
        let mut f = open_read(&top, b"f").unwrap();
        f.read_to_string(&mut text).unwrap();
        let got = f.metadata().unwrap();
        assert_eq!((&text[..], got.atime(), got.atime_nsec()), ("x", 5, 6));
        assert_eq!(open_read(&top, b"no").unwrap_err().kind(), NotFound);

        let refused = || {
            for bad in [&b"l"[..], b"p", b""] {
                let e = open_read(&top, bad).unwrap_err();
                assert_eq!(e.to_string(), "not a regular file", "{bad:?}");
            }
        };
        refused();
        // Opening them for real isn't even tried: here that has another error.
        let read = O_NOFOLLOW | O_NONBLOCK | O_NOCTTY | O_CLOEXEC;
        let tried = [(2, read | O_NOATIME)];
        under(&[(NR_OPENAT, &tried, EIO)], refused);
    }

    #[test]
    fn a_name_that_changes_hands_gives_a_regular_file_or_none() {
        // autorewritten
        let (_t, top) = tmp("swap");
        make_dir(&top, b"dir").unwrap();
        create_file(&top, b"name").unwrap();
        let swap = || {
            for _ in 0..1000 {
                rename(&top, b"name", b"file").unwrap();
                rename(&top, b"dir", b"name").unwrap();
                rename(&top, b"name", b"dir").unwrap();
                rename(&top, b"file", b"name").unwrap();
            }
        };
        std::thread::scope(|s| {
            let swapping = s.spawn(swap);
            while !swapping.is_finished() {
                if let Ok(f) = open_read(&top, b"name") {
                    assert!(f.metadata().unwrap().is_file());
                }
            }
        });
    }

    #[test]
    fn another_owners_file_is_read_all_the_same() {
        // autorewritten
        let (t, top) = tmp("noatime");
        fs::write(t.0.join("f"), b"x").unwrap();
        let plain = O_NOFOLLOW | O_NONBLOCK | O_NOCTTY | O_CLOEXEC;
        let (first, second) = ([(2, plain | O_NOATIME)], [(2, plain)]);
        let open = || open_read(&top, b"f");
        if let Some(f) = under(&[(NR_OPENAT, &first, EPERM)], open) {
            assert_eq!(flags(&f.unwrap()), plain & !O_NOCTTY);
        }
        let neither = [(NR_OPENAT, &first[..], EPERM), (NR_OPENAT, &second, EIO)];
        if let Some(f) = under(&neither, open) {
            assert_eq!(raw(f), Some(EIO));
        }
        // Only for EPERM is there a second try.
        if let Some(f) = under(&[(NR_OPENAT, &first, EDQUOT)], open) {
            assert_eq!(raw(f), Some(EDQUOT));
        }
        // Root's, unless root asks.
        open_read(&File::open("/proc").unwrap(), b"version").unwrap();
    }

    #[test]
    fn what_is_new_is_private_and_takes_no_ones_place() {
        // autorewritten
        let (t, top) = tmp("new");
        let mut f = create_file(&top, b"f").unwrap();
        f.write_all(b"mine").unwrap();
        make_dir(&top, b"d").unwrap();
        make_node(&top, b"p", FIFO | 0o600, 0, 0).unwrap();
        make_node(&top, b"s", SOCKET | 0o500, 0, 0).unwrap();
        make_symlink(&top, b"l", b"no\xffwhere/..").unwrap();

        let meta = |name: &str| t.0.join(name).symlink_metadata().unwrap();
        // All for the owner alone, so no usual umask takes a bit away.
        for (name, mode) in [("f", 0o600), ("d", 0o700), ("p", 0o600), ("s", 0o500)] {
            assert_eq!(meta(name).mode() & 0o7777, mode, "{name}");
        }
        assert!(meta("f").is_file() && meta("d").is_dir());
        assert!(meta("p").file_type().is_fifo() && meta("s").file_type().is_socket());
        assert_eq!(read_symlink(&top, b"l").unwrap(), b"no\xffwhere/..");
        assert_eq!(raw(read_symlink(&top, b"f")), Some(EINVAL));
        assert_eq!(read_symlink(&top, b"no").unwrap_err().kind(), NotFound);

        for name in [&b"f"[..], b"d", b"p", b"l"] {
            let taken = [
                create_file(&top, name).err(),
                make_dir(&top, name).err(),
                make_node(&top, name, FIFO | 0o600, 0, 0).err(),
                make_symlink(&top, name, b"x").err(),
                make_link(&top, b"f", &top, name).err(),
            ];
            for e in taken {
                assert_eq!(e.unwrap().kind(), AlreadyExists, "{name:?}");
            }
        }
        assert_eq!(fs::read(t.0.join("f")).unwrap(), b"mine");
    }

    #[test]
    fn a_device_number_the_kernel_would_cut_is_refused() {
        // autorewritten
        assert_eq!(device(8, 1), Some(0x801));
        assert_eq!(device(259, 0x12345), Some(0x1231_0345));
        assert_eq!(device(4095, 0xf_ffff), Some(0xffff_ffff));
        assert_eq!((device(4096, 0), device(0, 1 << 20)), (None, None));
        for (major, minor) in [(0, 0), (8, 1), (1, 0x100), (259, 0x12345), (4095, 0xf_ffff)] {
            let rdev = device(major, minor).unwrap();
            assert_eq!(device_numbers(rdev), (major, minor));
        }
        assert_eq!(device_numbers(u64::MAX), (0xfff, 0xf_ffff));
        let null = fs::metadata("/dev/null").unwrap().rdev();
        assert_eq!((device_numbers(null), device(1, 3)), ((1, 3), Some(null)));

        let (t, top) = tmp("device");
        let e = make_node(&top, b"x", BLOCK | 0o600, 4096, 7).unwrap_err();
        assert_eq!(e.to_string(), "no such device number: 4096:7");
        assert!(t.0.join("x").symlink_metadata().is_err());
    }

    #[test]
    fn a_link_is_another_name_of_the_same_object() {
        // autorewritten
        let (t, top) = tmp("link");
        fs::create_dir(t.0.join("d")).unwrap();
        let d = open_dir_beneath(&top, b"d").unwrap(); // O_PATH
        create_file(&top, b"f").unwrap();
        symlink("f", t.0.join("l")).unwrap();
        let ino = |name: &str| t.0.join(name).symlink_metadata().unwrap().ino();
        make_link(&top, b"f", &d, b"f2").unwrap();
        make_link(&top, b"l", &d, b"l2").unwrap();
        assert_eq!((ino("d/f2"), ino("d/l2")), (ino("f"), ino("l")));

        LINKS_MAX.set(Some((3, EPERM))); // what FAT says
        make_link(&d, b"f2", &d, b"f3").unwrap();
        assert_eq!(raw(make_link(&d, b"f2", &d, b"f4")), Some(EPERM));
        LINKS_MAX.set(None);
        make_link(&d, b"f2", &d, b"f4").unwrap();

        // D is still the same directory when another name leads to it.
        fs::rename(t.0.join("d"), t.0.join("moved")).unwrap();
        assert_eq!(read_symlink(&d, b"l2").unwrap(), b"f");
    }

    #[test]
    fn only_what_was_named_is_removed() {
        // autorewritten
        let (t, top) = tmp("remove");
        fs::create_dir_all(t.0.join("d/e")).unwrap();
        symlink("d", t.0.join("l")).unwrap();
        assert_eq!(raw(remove(&top, b"l", true)), Some(ENOTDIR));
        assert_eq!(raw(remove(&top, b"d", true)), Some(ENOTEMPTY));
        assert!(remove(&top, b"d", false).is_err());
        remove(&top, b"l", false).unwrap();
        fs::remove_dir(t.0.join("d/e")).unwrap();
        remove(&top, b"d", true).unwrap();
        assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
    }

    #[test]
    fn a_new_name_takes_no_ones_place_on_an_old_kernel_either() {
        // autorewritten
        let (t, top) = tmp("rename");
        let put = |name: &str| fs::write(t.0.join(name), name).unwrap();
        let text = |name: &str| fs::read_to_string(t.0.join(name)).ok();
        let some = |s: &str| Some(s.to_string());
        put("a");
        rename(&top, b"a", b"b").unwrap();
        assert_eq!((text("a"), text("b")), (None, some("a")));

        let check = || {
            put("old");
            put("taken");
            let e = rename_new(&top, b"old", b"taken").unwrap_err();
            assert_eq!(e.kind(), AlreadyExists);
            assert_eq!((text("old"), text("taken")), (some("old"), some("taken")));
            rename_new(&top, b"old", b"new").unwrap();
            assert_eq!((text("old"), text("new")), (None, some("old")));
            remove(&top, b"new", false).unwrap();
        };
        check();
        for unknown in [ENOSYS, EPERM, EINVAL] {
            under(&[(NR_RENAMEAT2, &[], unknown)], check);
        }

        put("old");
        let rename = || rename_new(&top, b"old", b"new");
        // Any other error is the answer, and then nothing is linked.
        if let Some(r) = under(&[(NR_RENAMEAT2, &[], EBUSY)], rename) {
            assert_eq!((raw(r), text("new")), (Some(EBUSY), None));
        }
        // The old name stays if it can't go; the new one is there, so it's done.
        let stuck = [(NR_RENAMEAT2, &[][..], ENOSYS), (NR_UNLINKAT, &[], EIO)];
        if let Some(r) = under(&stuck, rename) {
            r.unwrap();
            assert_eq!((text("old"), text("new")), (some("old"), some("old")));
        }
    }

    #[test]
    fn owner_mode_and_times_are_those_of_the_name_itself() {
        // autorewritten
        let (t, top) = tmp("meta");
        symlink("nowhere", t.0.join("l")).unwrap();
        create_file(&top, b"f").unwrap();
        let meta = |name: &str| t.0.join(name).symlink_metadata().unwrap();
        // Following the link, these two would find nothing.
        let mine = meta("l");
        chown(&top, b"l", mine.uid(), mine.gid()).unwrap();
        // The nanoseconds stay, also before 1970.
        let (a, m) = (time(-2, 500_000_000), time(1_700_000_000, 123_456_789));
        for name in ["l", "f", ""] {
            set_times(&top, name.as_bytes(), a, m).unwrap();
            let got = meta(name);
            assert_eq!((got.atime(), got.atime_nsec()), (a.sec, 500_000_000));
            assert_eq!((got.mtime(), got.mtime_nsec()), (m.sec, 123_456_789));
        }
        set_times(&top, b"f", time(0, 0), time(-1, 999_999_999)).unwrap();
        // The last two are UTIME_NOW and UTIME_OMIT: refused, and nothing changes.
        for nsec in [1_000_000_000, 0x3fff_ffff, 0x3fff_fffe] {
            for (a, m) in [(time(0, nsec), m), (a, time(0, nsec))] {
                assert_eq!(raw(set_times(&top, b"f", a, m)), Some(EINVAL));
            }
        }
        let got = meta("f");
        assert_eq!((got.atime(), got.atime_nsec()), (0, 0));
        assert_eq!((got.mtime(), got.mtime_nsec()), (-1, 999_999_999));

        for (name, mode) in [("f", 0o4751), ("f", 0), ("", 0o1777), ("", 0o700)] {
            chmod(&top, name.as_bytes(), mode).unwrap();
            assert_eq!(meta(name).mode() & 0o7777, mode, "{name}");
        }
        assert_eq!(chmod(&top, b"l", 0o600).unwrap_err().kind(), NotFound);
    }

    #[test]
    fn an_attribute_comes_back_as_it_was_set() {
        // autorewritten
        let (t, top) = tmp("xattr");
        fs::write(t.0.join("f"), b"x").unwrap();
        symlink("f", t.0.join("l")).unwrap();
        let dir = open_dir_beneath(&top, b"").unwrap(); // O_PATH
        if let Err(e) = set_xattr(&dir, b"f", b"user.a", b"old, and longer") {
            assert_eq!(e.raw_os_error(), Some(EOPNOTSUPP));
            eprintln!("skipped: {} takes no user attributes", t.0.display());
            return;
        }
        let get = |name: &[u8], attr: &[u8]| get_xattr(&dir, name, attr).unwrap();
        let names = |name: &[u8]| {
            let mut names = list_xattrs(&dir, name).unwrap();
            names.retain(|n| n.starts_with(b"user."));
            names.sort();
            names
        };
        let long = [7; 3000];
        for value in [&b"v\0w"[..], b"", &long] {
            set_xattr(&dir, b"f", b"user.a", value).unwrap();
            assert_eq!(get(b"f", b"user.a").as_deref(), Some(value));
        }
        set_xattr(&dir, b"f", b"user.empty", b"").unwrap();
        set_xattr(&dir, b"", b"user.dir", b"d").unwrap();
        assert_eq!(get(b"", b"user.dir").as_deref(), Some(&b"d"[..]));
        assert_eq!(names(b""), [b"user.dir"]);
        assert_eq!(names(b"f"), [&b"user.a"[..], b"user.empty"]);

        // The link has none, and none can be set through it.
        assert!(set_xattr(&dir, b"l", b"user.a", b"").is_err());
        assert!(names(b"l").is_empty());

        remove_xattr(&dir, b"f", b"user.a").unwrap();
        assert_eq!(get(b"f", b"user.a"), None);
        assert_eq!(names(b"f"), [b"user.empty"]);
        let gone = raw(remove_xattr(&dir, b"f", b"user.a"));
        assert_eq!(gone, Some(ENODATA));
    }

    #[test]
    fn an_attribute_that_changes_meanwhile_is_read_whole() {
        // autorewritten
        let (t, top) = tmp("changes");
        create_file(&top, b"f").unwrap();
        let (short, long) = (vec![1; 10], vec![2; 1000]);
        let set = |value: &[u8]| set_xattr(&top, b"f", b"user.a", value);
        if let Err(e) = set(&long) {
            assert_eq!(e.raw_os_error(), Some(EOPNOTSUPP));
            eprintln!("skipped: {} takes no user attributes", t.0.display());
            return;
        }
        // It grows twice a round, which is within the tries of one read.
        for _ in 0..200 {
            std::thread::scope(|s| {
                let changes = s.spawn(|| {
                    for value in [&short, &long, &short, &long] {
                        set(value).unwrap();
                    }
                });
                while !changes.is_finished() {
                    let got = get_xattr(&top, b"f", b"user.a").unwrap().unwrap();
                    assert!(got == short || got == long, "{got:?}");
                }
            });
        }
    }

    #[test]
    fn no_attributes_is_an_answer_and_an_error_is_not() {
        // autorewritten
        let (t, top) = tmp("noxattr");
        fs::write(t.0.join("f"), b"x").unwrap();
        let ask = || {
            let value = get_xattr(&top, b"f", b"user.a");
            (value, list_xattrs(&top, b"f"))
        };
        let both = |error| {
            let rules = [
                (NR_LGETXATTR, &[][..], error),
                (NR_LLISTXATTR, &[][..], error),
            ];
            under(&rules, ask)
        };
        for none in [ENODATA, EOPNOTSUPP] {
            if let Some((value, names)) = both(none) {
                assert_eq!((value.unwrap(), names.unwrap()), (None, Vec::new()));
            }
        }
        // ERANGE: whatever the length, it's longer by then.  That has an end.
        for error in [EPERM, EIO, ERANGE] {
            if let Some((value, names)) = both(error) {
                assert_eq!((raw(value), raw(names)), (Some(error), Some(error)));
            }
        }
    }

    #[test]
    fn statfs_is_read_in_the_kernels_layout() {
        // autorewritten
        let proc = File::open("/proc").unwrap();
        assert_eq!(fs_type(&proc).unwrap(), 0x9fa0);
        // Whether the C library's `struct statvfs`, another layout, says the same.
        let agree = |f: &File| {
            let mut c = [0; 32];
            // SAFETY: C is larger than the 112 bytes the call fills, and
            // outlives it.
            done(unsafe { fstatvfs(f.as_raw_fd(), from_mut(&mut c)) }).unwrap();
            let [block, _, blocks, bfree, _, files, ffree, ..] = c;
            let s = statfs(f).unwrap();
            let or_max = |total, free| if total == 0 { u64::MAX } else { free };
            let want = Free {
                bytes: or_max(blocks, bfree.saturating_mul(block)),
                block,
                files: or_max(files, ffree),
            };
            // `rest` is the number, the longest name, the size of a fragment ...
            [s.bsize, s.rest[2], s.blocks, s.bfree, s.bavail] == c[..5]
                && [s.files, s.ffree] == c[5..7]
                && s.rest[1] == c[10]
                && block_size(f).unwrap() == block
                && (free(f).unwrap(), free_bytes(f).unwrap()) == (want, want.bytes)
        };
        let (t, _top) = tmp("statfs");
        // The second, where there is one, may have more blocks free than it gives
        // (a reserve), and has no inodes.
        for place in [&t.0, Path::new("/sys/firmware/efi/efivars")] {
            let Ok(f) = File::open(place) else { continue };
            // Others write there too, so not each time; a large copy takes a while.
            let agrees = (0..1000).any(|n| {
                std::thread::sleep(std::time::Duration::from_millis(n / 100));
                agree(&f)
            });
            assert!(agrees, "{}", place.display());
        }
    }

    #[test]
    fn what_a_file_system_doesnt_say_is_no_limit() {
        // autorewritten
        let unsaid = Free {
            bytes: u64::MAX,
            block: 4096,
            files: u64::MAX,
        };
        assert_eq!(Free::default(), unsaid);
        // /proc has neither blocks nor inodes to give.
        let proc = File::open("/proc").unwrap();
        let block = block_size(&proc).unwrap();
        assert_eq!(free(&proc).unwrap(), Free { block, ..unsaid });
        assert_eq!(free_bytes(&proc).unwrap(), u64::MAX);
        // One that says nothing at all: the call succeeds and fills in nothing.
        let ask = || (free(&proc).unwrap(), block_size(&proc).unwrap());
        if let Some(got) = under(&[(NR_FSTATFS, &[], 0)], ask) {
            assert_eq!(got, (Free { block: 1, ..unsaid }, 0));
        }
    }

    #[test]
    fn a_hole_reads_as_zeros_and_the_file_stays_as_long() {
        // autorewritten
        const PIECE: u64 = 128 << 10; // whole blocks, also of ZFS as it comes
        let (t, top) = tmp("hole");
        let path = t.0.join("f");
        fs::write(&path, vec![1; 4 << 17]).unwrap();
        let f = OpenOptions::new().write(true).open(&path).unwrap();
        assert_eq!(data_bytes(&f).unwrap(), 4 * PIECE);
        // One in the middle, and one that goes on past the end.
        for (at, len) in [(PIECE, PIECE), (3 * PIECE, 9 * PIECE)] {
            if let Err(e) = punch_hole(&f, at, len) {
                assert_eq!(e.raw_os_error(), Some(EOPNOTSUPP));
                eprintln!("skipped: {} has no holes", t.0.display());
                return;
            }
        }
        let holes_are_0 = |at| u8::from(at / PIECE % 2 == 0);
        let want: Vec<u8> = (0..4 * PIECE).map(holes_are_0).collect();
        assert!(fs::read(&path).unwrap() == want);
        assert_eq!(data_bytes(&f).unwrap(), 2 * PIECE);
        // It's for writing: a descriptor to read has no right to it.
        let read = open_read(&top, b"f").unwrap();
        assert!(punch_hole(&read, 0, PIECE).is_err());
        assert_eq!(data_bytes(&read).unwrap(), 2 * PIECE);
    }

    #[test]
    fn a_file_system_is_synced_through_a_real_descriptor() {
        // /proc has nothing to write out; a disk that others use can take long.
        let path = open_path(&File::open("/proc").unwrap(), b"").unwrap();
        sync_fs(&reopen_dir(&path).unwrap()).unwrap();
        // O_PATH can't be synced: what `reopen_dir` is for.
        assert!(sync_fs(&path).is_err());
    }

    #[test]
    fn root_is_who_owns_what_we_make() {
        let (t, _top) = tmp("root");
        assert_eq!(is_root(), t.0.metadata().unwrap().uid() == 0);
        // "Success" is 0, which is root's number.
        if let Some(root) = under(&[(NR_GETEUID, &[], 0)], is_root) {
            assert!(root);
        }
    }

    #[test]
    fn no_descriptor_is_left_open() {
        // autorewritten
        let (t, _top) = tmp("leak");
        let work = || {
            const CLOSE_RANGE_UNSHARE: c_long = 2;
            let (first, last): (c_long, c_long) = (3, c_int::MAX.into());
            // SAFETY: this thread gets a table of descriptors of its own, in
            // which it has none yet; the other threads keep theirs.
            let r = unsafe { syscall(NR_CLOSE_RANGE, first, last, CLOSE_RANGE_UNSHARE) };
            if r != 0 {
                eprintln!("skipped: no close_range: {}", io::Error::last_os_error());
                return;
            }
            let open_now = || fs::read_dir("/proc/thread-self/fd").unwrap().count();
            let top = open_top(&t.0).unwrap();
            let before = open_now();
            make_dir(&top, b"d").unwrap();
            make_node(&top, b"p", FIFO | 0o600, 0, 0).unwrap();
            create_file(&top, b"f").unwrap();
            for open in ways_in(&top) {
                open(&top, b"d").unwrap();
                assert!(open(&top, b"d/no").is_err());
                assert!(open(&top, b"p/x").is_err());
            }
            open_read(&top, b"f").unwrap();
            assert!(open_read(&top, b"p").is_err());
            assert!(open_read(&top, b"no").is_err());
            reopen_dir(&top).unwrap();
            make_link(&top, b"f", &top, b"g").unwrap();
            free(&top).unwrap();
            assert_eq!(open_now(), before);
        };
        std::thread::scope(|s| s.spawn(work).join()).unwrap();
    }

    #[test]
    fn what_is_never_linear_fails_at_the_third_try() {
        // autorewritten
        // A clock that stands still: neither way is the cheaper one, however
        // busy the machine is.
        let stopped = [(NR_CLOCK_GETTIME, &[(0, 3)][..], 0)];
        let measured = || {
            let sizes = RefCell::new(Vec::new());
            let measure = || assert_linear(10, 2, &|n| sizes.borrow_mut().push(n));
            let failed = catch_unwind(AssertUnwindSafe(measure)).is_err();
            (failed, sizes.into_inner())
        };
        if let Some(got) = under(&stopped, measured) {
            assert_eq!(got, (true, [10, 5, 5].repeat(3)));
        }
    }
}
