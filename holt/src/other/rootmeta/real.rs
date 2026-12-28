//! FreeBSD's calls behind `Sys`.  The numbers and structs are those of
//! releng/14.3 and releng/15.0 (sys/sys/acl.h, extattr.h, fcntl.h, unistd.h,
//! stat.h; OpenZFS's include/sys/zfs_project.h), as rustic-bko uses them
//! for every other node (`rustic_core`'s osattrs/freebsd*.rs).  holt has no
//! libc crate.

use super::{ACL_MAX, AclEntry, AclKind, AclType, Project, Real, Space, Stat, Sys, Ts};
use std::ffi::CString;
use std::io;
use std::os::fd::AsRawFd;
use std::os::freebsd::fs::MetadataExt;
use std::os::raw::{c_char, c_int, c_long, c_ulong, c_void};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt, PermissionsExt};
use std::path::Path;

const AT_FDCWD: c_int = -100;
const AT_SYMLINK_NOFOLLOW: c_int = 0x200;
/// `O_NONBLOCK | O_NOFOLLOW | O_DIRECTORY`.
const DIR_ONLY: c_int = 0x4 | 0x100 | 0x2_0000;
const PC_ACL_EXTENDED: c_int = 59;
const PC_ACL_NFS4: c_int = 64;
const EINVAL: i32 = 22;

/// `struct acl_entry`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawEntry {
    tag: u32,
    id: u32,
    perm: u32,
    entry_type: u16,
    flags: u16,
}

/// `struct acl`: 4088 bytes.
#[repr(C)]
struct RawAcl {
    maxcnt: u32,
    cnt: u32,
    spare: [c_int; 4],
    entries: [RawEntry; ACL_MAX],
}

const _: () = assert!(size_of::<RawAcl>() == 4088);

impl RawAcl {
    /// With `ACL_MAX` as `acl_maxcnt`, which the kernel wants.
    fn new() -> Box<Self> {
        Box::new(Self {
            maxcnt: 254,
            cnt: 0,
            spare: [0; 4],
            entries: [RawEntry::default(); ACL_MAX],
        })
    }
}

/// `struct timespec`.
#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: c_long,
}

/// OpenZFS's `zfsxattr_t`: 28 bytes.
#[repr(C)]
#[derive(Default)]
struct ZfsXattr {
    xflags: u32,
    extsize: u32,
    nextents: u32,
    projid: u32,
    cowextsize: u32,
    pad: [u8; 8],
}

const _: () = assert!(size_of::<ZfsXattr>() == 28);

/// `ZFS_IOC_FSGETXATTR`, _IOR('X', 31, `zfsxattr_t`).
const ZFS_GET: c_ulong = 0x401c_581f;
/// `ZFS_IOC_FSSETXATTR`, _IOW('X', 32, `zfsxattr_t`).
const ZFS_SET: c_ulong = 0x801c_5820;
/// `ZFS_PROJINHERIT_FL`.
const PROJ_INHERIT: u32 = 0x2000_0000;

// SAFETY: FreeBSD's libc's prototypes: acl(3)'s system calls (exported by
// those names), pathconf(2), extattr(2), lchflags(2), utimensat(2) and
// ioctl(2); on a 64-bit architecture time_t is i64.
unsafe extern "C" {
    fn __acl_get_link(path: *const c_char, t: c_int, acl: *mut RawAcl) -> c_int;
    fn __acl_set_link(path: *const c_char, t: c_int, acl: *mut RawAcl) -> c_int;
    fn __acl_delete_link(path: *const c_char, t: c_int) -> c_int;
    fn lpathconf(path: *const c_char, name: c_int) -> c_long;
    fn extattr_list_link(path: *const c_char, ns: c_int, data: *mut c_void, n: usize) -> isize;
    fn extattr_get_link(
        path: *const c_char,
        ns: c_int,
        name: *const c_char,
        data: *mut c_void,
        n: usize,
    ) -> isize;
    fn extattr_set_link(
        path: *const c_char,
        ns: c_int,
        name: *const c_char,
        data: *const c_void,
        n: usize,
    ) -> isize;
    fn extattr_delete_link(path: *const c_char, ns: c_int, name: *const c_char) -> c_int;
    fn lchflags(path: *const c_char, flags: c_ulong) -> c_int;
    fn utimensat(fd: c_int, path: *const c_char, times: *const Timespec, flag: c_int) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

fn cstr(b: &[u8]) -> io::Result<CString> {
    CString::new(b).map_err(|_| io::Error::from_raw_os_error(EINVAL))
}

fn cpath(p: &Path) -> io::Result<CString> {
    cstr(p.as_os_str().as_bytes())
}

fn rc(r: c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// P opened read-only: a directory, not followed.
fn open_dir(p: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(DIR_ONLY)
        .open(p)
}

/// The list or value the call F gives, whose buffer may be too small, and
/// which says nothing of what it cut: read again while its size changes.
fn whole(f: impl Fn(*mut c_void, usize) -> isize) -> io::Result<Vec<u8>> {
    let call = |data, n| usize::try_from(f(data, n)).map_err(|_| io::Error::last_os_error());
    for _ in 0..4 {
        let size = call(std::ptr::null_mut(), 0)?;
        // One byte more than it says: a full buffer was cut.
        let mut buf = vec![0u8; size + 1];
        let got = call(buf.as_mut_ptr().cast(), buf.len())?;
        if got <= size {
            buf.truncate(got);
            return Ok(buf);
        }
    }
    Err(io::Error::other("its size changed at every read"))
}

fn conf(p: &Path, name: c_int) -> io::Result<bool> {
    let c = cpath(p)?;
    // SAFETY: c is NUL-ended.
    match unsafe { lpathconf(c.as_ptr(), name) } {
        -1 => {
            let e = io::Error::last_os_error();
            // A file system that doesn't know the name.
            if e.raw_os_error() == Some(EINVAL) {
                Ok(false)
            } else {
                Err(e)
            }
        }
        n => Ok(n == 1),
    }
}

fn project_ioctl(f: &std::fs::File, request: c_ulong, x: &mut ZfsXattr) -> io::Result<()> {
    // SAFETY: f is open for the call; both requests take a zfsxattr_t, x,
    // which outlives it.
    rc(unsafe { ioctl(f.as_raw_fd(), request, std::ptr::from_mut(x)) })
}

impl Sys for Real {
    fn stat(&mut self, p: &Path) -> io::Result<Stat> {
        let m = std::fs::symlink_metadata(p)?;
        let ts = |sec, nsec| Ts {
            sec,
            nsec: u32::try_from(nsec).unwrap_or(0),
        };
        Ok(Stat {
            mode: m.mode(),
            uid: m.uid(),
            gid: m.gid(),
            atime: ts(m.atime(), m.atime_nsec()),
            mtime: ts(m.mtime(), m.mtime_nsec()),
            ctime: ts(m.ctime(), m.ctime_nsec()),
            btime: ts(m.st_birthtime(), m.st_birthtime_nsec()),
            flags: m.st_flags(),
        })
    }

    fn acl_kind(&mut self, p: &Path) -> io::Result<AclKind> {
        Ok(if conf(p, PC_ACL_NFS4)? {
            AclKind::Nfs4
        } else if conf(p, PC_ACL_EXTENDED)? {
            AclKind::Posix
        } else {
            AclKind::None
        })
    }

    fn acl(&mut self, p: &Path, t: AclType) -> io::Result<Vec<AclEntry>> {
        let c = cpath(p)?;
        let mut raw = RawAcl::new();
        // SAFETY: c is NUL-ended; raw is a writable struct acl with maxcnt set.
        rc(unsafe { __acl_get_link(c.as_ptr(), t as c_int, &raw mut *raw) })?;
        let n = usize::try_from(raw.cnt).unwrap_or(usize::MAX);
        let used = raw
            .entries
            .get(..n)
            .ok_or_else(|| io::Error::other(format!("an ACL with {n} entries")))?;
        Ok(used
            .iter()
            .map(|e| AclEntry {
                tag: e.tag,
                id: e.id,
                perm: e.perm,
                entry_type: e.entry_type,
                flags: e.flags,
            })
            .collect())
    }

    fn set_acl(&mut self, p: &Path, t: AclType, acl: &[AclEntry]) -> io::Result<()> {
        let c = cpath(p)?;
        let mut raw = RawAcl::new();
        if acl.len() > ACL_MAX {
            return Err(io::Error::from_raw_os_error(EINVAL));
        }
        raw.cnt = u32::try_from(acl.len()).map_err(io::Error::other)?;
        for (r, e) in raw.entries.iter_mut().zip(acl) {
            *r = RawEntry {
                tag: e.tag,
                id: e.id,
                perm: e.perm,
                entry_type: e.entry_type,
                flags: e.flags,
            };
        }
        // SAFETY: c is NUL-ended; raw is a struct acl with maxcnt set and cnt
        // entries filled in.
        rc(unsafe { __acl_set_link(c.as_ptr(), t as c_int, &raw mut *raw) })
    }

    fn remove_default_acl(&mut self, p: &Path) -> io::Result<()> {
        let c = cpath(p)?;
        // SAFETY: c is NUL-ended.
        rc(unsafe { __acl_delete_link(c.as_ptr(), AclType::Default as c_int) })
    }

    fn xattr_names(&mut self, p: &Path, s: Space) -> io::Result<Vec<Vec<u8>>> {
        let c = cpath(p)?;
        // SAFETY: c is NUL-ended; data is null, or writable for n bytes.
        let list = whole(|data, n| unsafe { extattr_list_link(c.as_ptr(), s as c_int, data, n) })?;
        super::list_names(&list).ok_or_else(|| io::Error::other("the list of names is cut short"))
    }

    fn xattr(&mut self, p: &Path, s: Space, name: &[u8]) -> io::Result<Vec<u8>> {
        let (c, n) = (cpath(p)?, cstr(name)?);
        // SAFETY: c and n are NUL-ended; data is null, or writable for len
        // bytes.
        whole(|data, len| unsafe {
            extattr_get_link(c.as_ptr(), s as c_int, n.as_ptr(), data, len)
        })
    }

    fn set_xattr(&mut self, p: &Path, s: Space, name: &[u8], value: &[u8]) -> io::Result<()> {
        let (c, n) = (cpath(p)?, cstr(name)?);
        // SAFETY: c and n are NUL-ended; value is readable for its length.
        let set = unsafe {
            extattr_set_link(
                c.as_ptr(),
                s as c_int,
                n.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
            )
        };
        // (How many bytes it took: `apply` reads the value back.)
        usize::try_from(set)
            .map(|_| ())
            .map_err(|_| io::Error::last_os_error())
    }

    fn remove_xattr(&mut self, p: &Path, s: Space, name: &[u8]) -> io::Result<()> {
        let (c, n) = (cpath(p)?, cstr(name)?);
        // SAFETY: c and n are NUL-ended.
        rc(unsafe { extattr_delete_link(c.as_ptr(), s as c_int, n.as_ptr()) })
    }

    fn project(&mut self, p: &Path) -> io::Result<Project> {
        let mut x = ZfsXattr::default();
        project_ioctl(&open_dir(p)?, ZFS_GET, &mut x)?;
        Ok(Project {
            id: x.projid,
            inherit: x.xflags & PROJ_INHERIT != 0,
        })
    }

    fn set_project(&mut self, p: &Path, j: Project) -> io::Result<()> {
        let f = open_dir(p)?;
        let mut x = ZfsXattr::default();
        project_ioctl(&f, ZFS_GET, &mut x)?;
        x.projid = j.id;
        x.xflags = x.xflags & !PROJ_INHERIT | if j.inherit { PROJ_INHERIT } else { 0 };
        project_ioctl(&f, ZFS_SET, &mut x)
    }

    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
        std::os::unix::fs::lchown(p, Some(uid), Some(gid))
    }

    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
        // Through the directory opened unfollowed.
        open_dir(p)?.set_permissions(std::fs::Permissions::from_mode(mode))
    }

    fn set_times(&mut self, p: &Path, atime: Ts, mtime: Ts) -> io::Result<()> {
        let c = cpath(p)?;
        let times = [atime, mtime].map(|t| Timespec {
            sec: t.sec,
            nsec: c_long::from(t.nsec),
        });
        // SAFETY: c is NUL-ended; times are two timespecs, which the call
        // only reads.
        rc(unsafe { utimensat(AT_FDCWD, c.as_ptr(), times.as_ptr(), AT_SYMLINK_NOFOLLOW) })
    }

    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
        let c = cpath(p)?;
        // SAFETY: c is NUL-ended.
        rc(unsafe { lchflags(c.as_ptr(), c_ulong::from(flags)) })
    }
}
