//! The installed system's own view of itself, for a dump chrooted into what
//! `source open` mounted.  On most systems the opened tree is that view.  On
//! deepin 25 (`super::open`'s `deepin`) it isn't: `/usr`, `/etc` and `/opt`
//! are layers on two filesystems, and `/var`, `/home` and `/root` are
//! directories of the second.  The state file lists them (`state::View`), and
//! the dump mounts them here, read-only, before it reads anything: in a mount
//! namespace of its own, so that the tree the backup reads keeps what is on
//! disk, and nothing is left to unmount.  The mounts are made with mount(2)
//! itself: the opened root has no mount(8) until `/usr` is there.

use super::state::View;

/// Mounts VIEW over this process's root, in a mount namespace made for it.
/// An empty VIEW does nothing.
///
/// # Errors
///
/// Why the view can't be made: the dump then can't read the system.
#[cfg(target_os = "linux")]
pub fn enter(view: &[View]) -> Result<(), String> {
    // autorewritten
    use mnt::{MS_PRIVATE, MS_REC};
    if view.is_empty() {
        return Ok(());
    }
    mnt::unshare_mounts().map_err(|e| format!("no mount namespace of its own: {e}"))?;
    // Nothing made below shows anywhere else.
    mnt::mount(None, "/", None, MS_REC | MS_PRIVATE, None)
        .map_err(|e| format!("/ can't be made private: {e}"))?;
    view.iter().try_for_each(mount_one)
}

/// There is no opened source off Linux.
///
/// # Errors
///
/// None.
#[cfg(not(target_os = "linux"))]
pub fn enter(_view: &[View]) -> Result<(), String> {
    Ok(())
}

/// Mounts V where the installed system has it.
#[cfg(target_os = "linux")]
fn mount_one(v: &View) -> Result<(), String> {
    // autorewritten
    use mnt::{MS_BIND, MS_NODEV, MS_RDONLY, mount};
    let at = format!("/{}", v.at);
    // A link there would lead the mount elsewhere.
    if !std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{at} isn't a directory"));
    }
    match v.dirs.as_slice() {
        [] => Ok(()),
        // Read-only as what it is on: source open's mounts are.
        [one] => mount(Some(&format!("/{one}")), &at, None, MS_BIND, None),
        dirs => mount(
            Some("overlay"),
            &at,
            Some("overlay"),
            MS_RDONLY | MS_NODEV,
            Some(&overlay_options(dirs)),
        ),
    }
    .map_err(|e| format!("{at} from {}: {e}", v.dirs.join(" over ")))
}

/// A read-only overlay of DIRS, the upper first: lower layers alone.  A
/// directory renamed in an upper layer is followed to its old name, as in
/// the running system's overlay.
#[cfg(any(target_os = "linux", test))]
fn overlay_options(dirs: &[String]) -> String {
    let layers: Vec<String> = dirs.iter().map(|d| format!("/{d}")).collect();
    format!("lowerdir={},redirect_dir=follow", layers.join(":"))
}

/// mount(2) and unshare(2).
#[cfg(target_os = "linux")]
mod mnt {
    use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
    use std::io::Error;
    use std::ptr::null;

    // linux/mount.h and linux/sched.h.
    pub(super) const MS_RDONLY: c_ulong = 1;
    pub(super) const MS_NODEV: c_ulong = 4;
    pub(super) const MS_BIND: c_ulong = 4096;
    pub(super) const MS_REC: c_ulong = 16384;
    pub(super) const MS_PRIVATE: c_ulong = 1 << 18;
    const CLONE_NEWNS: c_int = 0x0002_0000;

    // SAFETY: unshare(2) and mount(2) have these signatures in every Linux
    // libc.  unshare takes one int and no pointer, so it is safe to call.
    unsafe extern "C" {
        safe fn unshare(flags: c_int) -> c_int;
        #[link_name = "mount"]
        fn mount_2(
            source: *const c_char,
            target: *const c_char,
            fstype: *const c_char,
            flags: c_ulong,
            data: *const c_void,
        ) -> c_int;
    }

    /// This thread (the only one when the dump starts) in a copy of its
    /// mount namespace.
    pub(super) fn unshare_mounts() -> Result<(), Error> {
        done(unshare(CLONE_NEWNS))
    }

    /// mount(2).  A text with a NUL in it is an error before the call.
    pub(super) fn mount(
        source: Option<&str>,
        target: &str,
        fstype: Option<&str>,
        flags: c_ulong,
        data: Option<&str>,
    ) -> Result<(), Error> {
        // autorewritten
        let c = |s: Option<&str>| s.map(CString::new).transpose().map_err(Error::other);
        let (source, target) = (c(source)?, c(Some(target))?);
        let (fstype, data) = (c(fstype)?, c(data)?);
        let ptr = |s: &Option<CString>| s.as_deref().map_or(null(), CStr::as_ptr);
        // SAFETY: each pointer is null, which mount(2) takes for a source,
        // type or data it doesn't need, or a NUL-terminated string that
        // lives to the end of this function.
        done(unsafe {
            mount_2(
                ptr(&source),
                ptr(&target),
                ptr(&fstype),
                flags,
                ptr(&data).cast(),
            )
        })
    }

    /// What a call that returned RC came to: where it isn't 0, errno says why.
    fn done(rc: c_int) -> Result<(), Error> {
        if rc == 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        assert_eq!(
            overlay_options(&["persistent/a/usr".into(), "ostree/b/usr".into()]),
            "lowerdir=/persistent/a/usr:/ostree/b/usr,redirect_dir=follow"
        );
        // Nothing to do, whoever runs it.
        assert_eq!(enter(&[]), Ok(()));
    }
}
