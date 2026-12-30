//! `snapshot_root`: the root directory's own metadata, which a snapshot of
//! `/` taken with `--as-path /` has no node for; bko-holt load's restore
//! stage puts it back (load/rootmeta.rs reads it).  A port of bko-store's
//! `root_meta`: the same keys, in the same order, the same values
//! (`tests/bko_store.rs` compares them on one directory).  Taken from the
//! live `/` before any snapshot is made (docs/design/bko-backup.md,
//! "Consistency model"); tree/build.rs takes that of each directory it
//! stages, too.
//!
//! Read-only: an lstat, the extended attributes, two ioctls, each on a
//! read-only descriptor; nothing moves the directory's atime.

use bko_holt::json::Value;
use std::path::Path;

/// The schema of `snapshot_root` written.
pub const SCHEMA: u64 = bko_holt::load::rootmeta::SCHEMA;

/// Whether N is an extended attribute's name system.json can carry
/// (bko-store's rule): 1 to 255 printable ASCII characters, a namespace's
/// dot in it, not first.
pub fn name_ok(n: &str) -> bool {
    n.len() <= 255
        && n.bytes().all(|b| matches!(b, b' '..=b'~'))
        && n.find('.').is_some_and(|dot| dot > 0)
}

/// Directory PATH's own metadata as the layout's `snapshot_root` carries
/// it: `schema`, `mode` (the permission bits), `uid`, `gid`, `atime_ns`,
/// `mtime_ns`, `ctime_ns` (recorded only: nothing sets it), `xattrs`
/// (each `{"name", "hex"}`, in the order the kernel lists them), `flags`
/// (the inode flags rustic-bko keeps) and `projid`, each of the last two
/// null where PATH's file system has none.
///
/// # Errors
///
/// PATH isn't a directory, an attribute's name or a time can't be carried,
/// or a read failed.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub fn root_meta(path: &Path) -> Result<Value, String> {
    // autorewritten
    use bko_holt::json::Obj;
    use bko_holt::load::rootmeta::{INODE_FLAGS, Real, Sys as _};
    use std::os::unix::fs::MetadataExt;

    let p = path.display();
    let m = path.symlink_metadata().map_err(|e| format!("{p}: {e}"))?;
    if !m.is_dir() {
        return Err(format!("{p} isn't a directory"));
    }
    let xattrs = xattrs(path)?;
    let flags = Real
        .flags(path)
        .map_err(|e| format!("{p}: its inode flags can't be read: {e}"))?;
    let projid = Real
        .projid(path)
        .map_err(|e| format!("{p}: its project ID can't be read: {e}"))?;
    let ns = |what, s, n| {
        time_ns(s, n)
            .ok_or_else(|| format!("{p}: its {what} is outside what snapshot_root can carry"))
    };
    Ok(Obj::new()
        .set("schema", SCHEMA)
        .set("mode", m.mode() & 0o7777)
        .set("uid", m.uid())
        .set("gid", m.gid())
        .set("atime_ns", ns("atime", m.atime(), m.atime_nsec())?)
        .set("mtime_ns", ns("mtime", m.mtime(), m.mtime_nsec())?)
        .set("ctime_ns", ns("ctime", m.ctime(), m.ctime_nsec())?)
        .set("xattrs", xattrs)
        .set("flags", flags.map(|f| f & INODE_FLAGS))
        .set("projid", projid)
        .build())
}

/// `root_meta`'s `xattrs`: every extended attribute of PATH, its value read
/// as soon as its name is found good.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn xattrs(path: &Path) -> Result<Vec<Value>, String> {
    // autorewritten
    use bko_holt::json::Obj;
    use bko_holt::load::rootmeta::{Real, Sys as _};
    const EOPNOTSUPP: i32 = 95;

    let p = path.display();
    let names = match Real.xattr_names(path) {
        Ok(names) => names,
        // A file system that keeps none.
        Err(e) if e.raw_os_error() == Some(EOPNOTSUPP) => return Ok(Vec::new()),
        Err(e) => return Err(format!("{p}: its extended attributes can't be listed: {e}")),
    };
    let carried = |n: String| {
        if !name_ok(&n) {
            return Err(format!(
                "{p}'s extended attribute {n:?} has a name system.json can't carry"
            ));
        }
        let value =
            sys::lgetxattr(path, &n).map_err(|e| format!("{p}: extended attribute {n}: {e}"))?;
        Ok(Obj::new().set("name", n).set("hex", hex(&value)).build())
    };
    names.into_iter().map(carried).collect()
}

/// A time as nanoseconds since the epoch, or None past what an i64 holds
/// (before 1677 or after 2262): never a wrapped, wrong time.
#[cfg_attr(
    not(all(target_os = "linux", target_pointer_width = "64")),
    allow(dead_code)
)]
fn time_ns(sec: i64, nsec: i64) -> Option<i64> {
    sec.checked_mul(1_000_000_000)?.checked_add(nsec)
}

/// Off 64-bit Linux there is no live root to read.
///
/// # Errors
///
/// Always.
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub fn root_meta(path: &Path) -> Result<Value, String> {
    Err(format!(
        "{}: snapshot_root is read on 64-bit Linux only",
        path.display()
    ))
}

/// B in hex, two lowercase digits a byte.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn hex(b: &[u8]) -> String {
    let digit = |d: u8| char::from(b"0123456789abcdef"[usize::from(d)]);
    b.iter()
        .flat_map(|x| [digit(x >> 4), digit(x & 0xf)])
        .collect()
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod sys {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::io::Error;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    const ERANGE: i32 = 34;

    /// Extended attribute NAME of PATH, not followed.
    pub(super) fn lgetxattr(path: &Path, name: &str) -> Result<Vec<u8>, Error> {
        // autorewritten
        let path = CString::new(path.as_os_str().as_bytes()).map_err(Error::other)?;
        let name = CString::new(name).map_err(Error::other)?;
        loop {
            let size = read(&path, &name, &mut [])?;
            if size == 0 {
                return Ok(Vec::new());
            }
            let mut value = vec![0; size];
            match read(&path, &name, &mut value) {
                Ok(len) if len <= size => {
                    value.truncate(len);
                    return Ok(value);
                }
                // More than the buffer: a size answer, not a value; ask again.
                Ok(_) => {}
                // It grew in between; ask again.
                Err(e) if e.raw_os_error() == Some(ERANGE) => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// One lgetxattr(2): the value is put in BUF, and its length returned;
    /// an empty BUF only asks the length.
    fn read(path: &CStr, name: &CStr, buf: &mut [u8]) -> Result<usize, Error> {
        // autorewritten
        // SAFETY: lgetxattr(2) has this signature in every Linux libc
        // (glibc, musl).
        unsafe extern "C" {
            fn lgetxattr(
                path: *const c_char,
                name: *const c_char,
                value: *mut c_void,
                size: usize,
            ) -> isize;
        }
        let value = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        // SAFETY: path and name are NUL-terminated and live for the call;
        // value is writable for buf's length, or null with size 0.
        let len = unsafe { lgetxattr(path.as_ptr(), name.as_ptr(), value, buf.len()) };
        usize::try_from(len).map_err(|_| Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_never_wrap() {
        assert_eq!(time_ns(1, 5), Some(1_000_000_005));
        assert_eq!(time_ns(-1, 5), Some(-999_999_995));
        assert_eq!(time_ns(i64::MAX / 1_000_000_000 + 1, 0), None);
        assert_eq!(time_ns(i64::MIN / 1_000_000_000 - 1, 0), None);
        assert_eq!(time_ns(i64::MAX / 1_000_000_000, 999_999_999), None);
    }

    #[test]
    fn names() {
        assert!(name_ok("security.selinux") && name_ok("user.x"));
        for bad in ["", "nodot", ".user.x", "user.\u{e9}", "user.\n"] {
            assert!(!name_ok(bad), "{bad:?}");
        }
        assert!(!name_ok(&format!("user.{}", "x".repeat(251))));
        assert!(name_ok(&format!("user.{}", "x".repeat(250))));
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_directory() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("bko-rootmeta-{}", std::process::id()));
        let _ = std::fs::remove_dir(&d);
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o751)).unwrap();
        let v = root_meta(&d).unwrap();
        assert_eq!(v.get_u64("schema"), Some(1));
        assert_eq!(v.get_u64("mode"), Some(0o751));
        assert!(
            v.get("atime_ns")
                .and_then(Value::as_i64)
                .is_some_and(|t| t > 0)
        );
        let keys: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "schema", "mode", "uid", "gid", "atime_ns", "mtime_ns", "ctime_ns", "xattrs",
                "flags", "projid"
            ]
        );
        // What load reads of it takes it.
        let lay = bko_holt::json::Obj::new()
            .set(bko_holt::load::rootmeta::KEY, v)
            .build();
        let m = bko_holt::load::rootmeta::RootMeta::of_layout(&lay)
            .unwrap()
            .unwrap();
        assert_eq!(m.mode, 0o751);
        let f = d.join("f");
        std::fs::write(&f, b"").unwrap();
        assert!(root_meta(&f).unwrap_err().contains("isn't a directory"));
        std::fs::remove_file(&f).unwrap();
        std::fs::remove_dir(&d).unwrap();
    }
}
