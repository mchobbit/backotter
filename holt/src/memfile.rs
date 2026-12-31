//! A file in RAM with no name, for what may not stand on a disk: the copy of
//! a LUKS header (`crate::lukscopy`), the repository's secrets after boot's
//! wipe of their files (`crate::load::reposecrets`).  Another program opens
//! it by its `path`, through /proc, and doesn't inherit it.

use std::fs::File;

/// The path another process opens F by: bko-holt's descriptor in /proc.
/// Only while F is open; after that the number may be another file's.
pub(crate) fn path(f: &File) -> String {
    use std::os::fd::AsRawFd;
    format!("/proc/{}/fd/{}", std::process::id(), f.as_raw_fd())
}

/// F, if its `path` is F, as another process will see it: a /proc of another
/// pid namespace, or none, has something else there, or nothing.
pub(crate) fn shown_in_proc(f: File) -> std::io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let id = |m: std::fs::Metadata| (m.dev(), m.ino());
    match (f.metadata().map(id), std::fs::metadata(path(&f)).map(id)) {
        (Ok(ours), Ok(there)) if ours == there => Ok(f),
        _ => Err(std::io::Error::other("/proc doesn't show this process")),
    }
}

/// A new empty file in RAM, mode 0600, not inherited.  NAME is only what
/// /proc says of it.
#[cfg(target_os = "linux")]
pub(crate) fn anonymous(name: &std::ffi::CStr) -> std::io::Result<File> {
    use std::os::fd::FromRawFd;
    use std::os::raw::{c_char, c_int, c_uint};
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: the declaration matches libc's memfd_create(2).
    unsafe extern "C" {
        fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    }
    const CLOEXEC: c_uint = 1;
    // Linux 6.3's, which vm.memfd_noexec=2 asks for; EINVAL before.
    const NOEXEC_SEAL: c_uint = 8;
    let fd = [CLOEXEC | NOEXEC_SEAL, CLOEXEC]
        .into_iter()
        // SAFETY: a valid NUL-terminated name.
        .map(|flags| unsafe { memfd_create(name.as_ptr(), flags) })
        .find(|&fd| fd >= 0)
        .ok_or_else(std::io::Error::last_os_error)?;
    // SAFETY: a descriptor just made, owned by nothing else.
    let f = unsafe { File::from_raw_fd(fd) };
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(f)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn anonymous(_name: &std::ffi::CStr) -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}
