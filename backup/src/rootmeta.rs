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
        // autorewritten
        assert_eq!(time_ns(1, 5), Some(1_000_000_005));
        assert_eq!(time_ns(-1, 5), Some(-999_999_995));
        // The last nanosecond an i64 holds, and the next.
        assert_eq!(time_ns(9_223_372_036, 854_775_807), Some(i64::MAX));
        assert_eq!(time_ns(9_223_372_036, 854_775_808), None);
        assert_eq!(time_ns(9_223_372_037, 0), None);
        // The first whole second, and the one before it.
        assert_eq!(time_ns(-9_223_372_036, 0), Some(-9_223_372_036_000_000_000));
        assert_eq!(time_ns(-9_223_372_037, 0), None);
    }

    #[test]
    fn names() {
        // autorewritten
        let long = |n: usize| format!("user.{}", "x".repeat(n - 5));
        for good in ["security.selinux", "a.b.c", "a.", "user. ~", &long(255)] {
            assert!(name_ok(good), "{good:?}");
        }
        for bad in [
            "",
            ".",
            "nodot",
            ".user.x",
            "user.\u{e9}",
            "user.\x1f",
            "user.\x7f",
            &long(256),
        ] {
            assert!(!name_ok(bad), "{bad:?}");
        }
    }

    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    #[test]
    fn no_live_root() {
        assert_eq!(
            root_meta(Path::new("/")).unwrap_err(),
            "/: snapshot_root is read on 64-bit Linux only"
        );
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    mod live {
        use super::*;
        use bko_holt::json::Obj;
        use bko_holt::load::rootmeta::{INODE_FLAGS, KEY, Real, RootMeta, Sys as _, Ts};
        use bko_holt::testutil::{TempDir, Tree};
        use std::fs::Permissions;
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};

        /// `root_meta`'s error for PATH, which its text begins with.
        fn error(path: &Path) -> String {
            let e = root_meta(path).unwrap_err();
            let rest = e.strip_prefix(path.to_str().unwrap());
            rest.unwrap_or_else(|| panic!("{e}")).to_string()
        }

        /// Sets D's attribute NAME; false where the file system takes none.
        fn set(d: &Path, name: &str, value: &[u8]) -> bool {
            let r = Real.set_xattr(d, name, value);
            if let Err(e) = &r {
                assert_eq!(e.raw_os_error(), Some(95), "{name}: {e}");
                eprintln!("{} takes no {name}: not tested", d.display());
            }
            r.is_ok()
        }

        /// Sets D's atime and mtime, in seconds; whether it has them now.
        fn set_times(d: &Path, atime: i64, mtime: i64) -> bool {
            let ts = |sec| Ts { sec, nsec: 0 };
            Real.set_times(d, ts(atime), ts(mtime)).unwrap();
            let m = d.symlink_metadata().unwrap();
            let held = (m.atime(), m.mtime()) == (atime, mtime);
            if !held {
                eprintln!("{} doesn't hold these times: not tested", d.display());
            }
            held
        }

        /// What `root_meta` says of D while its owner may not read it; None
        /// for root, who always may.
        fn unreadable(d: &Path) -> Option<String> {
            // autorewritten
            let chmod = |mode| std::fs::set_permissions(d, Permissions::from_mode(mode)).unwrap();
            chmod(0o300);
            let r = std::fs::read_dir(d).is_err().then(|| root_meta(d));
            // Before anything can panic: else D couldn't be removed.
            chmod(0o700);
            if r.is_none() {
                eprintln!("this user reads any directory: not tested");
            }
            Some(r?.unwrap_err().replace(d.to_str().unwrap(), "D"))
        }

        #[test]
        fn each_thing_under_its_key() {
            // autorewritten
            // Hidden: no other program's walk of the temporary directory
            // moves the atime.
            let t = Tree::hidden("rootmeta");
            let d = t.root();
            // A group that isn't the user's number, one of the user's own.
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let groups = status.lines().find_map(|l| l.strip_prefix("Groups:"));
            let uid = d.metadata().unwrap().uid();
            let _ = groups
                .unwrap()
                .split_whitespace()
                .map(|g| g.parse().unwrap())
                .find(|g| *g != uid && chown(d, None, Some(*g)).is_ok());
            // Each where the file system has it: nodump and noatime, and DAX,
            // which INODE_FLAGS leaves out.
            let _ = Real
                .set_flags(d, 0x0200_00c0)
                .or_else(|_| Real.set_flags(d, 0xc0));
            let _ = Real.set_projid(d, 4242);
            // After the owner and the project ID, which clear bits of it.
            Real.chmod(d, 0o7773).unwrap();
            let (atime, mtime) = (1_700_000_000_123_456_789, -1_600_000_000_000_000_005);
            Real.set_times(d, Ts::from_ns(atime), Ts::from_ns(mtime))
                .unwrap();

            let got = root_meta(d).unwrap();
            let m = d.metadata().unwrap();
            let want = Obj::new()
                .set("schema", 1_u32)
                .set("mode", 0o7773_u32)
                .set("uid", m.uid())
                .set("gid", m.gid())
                .set("atime_ns", atime)
                .set("mtime_ns", mtime)
                .set("ctime_ns", m.ctime() * 1_000_000_000 + m.ctime_nsec())
                .set("xattrs", got.get("xattrs").cloned())
                .set("flags", Real.flags(d).unwrap().map(|f| f & INODE_FLAGS))
                .set("projid", Real.projid(d).unwrap())
                .build();
            // As text: the keys' order and the numbers' kinds too.
            assert_eq!(format!("{got:?}"), format!("{want:?}"));
        }

        /// /proc has neither inode flags nor project IDs.
        #[test]
        fn null_where_there_is_none() {
            // autorewritten
            let v = root_meta(Path::new("/proc")).unwrap();
            assert_eq!(v.get("flags"), Some(&Value::Null));
            assert_eq!(v.get("projid"), Some(&Value::Null));
            // A new directory's, often 0, isn't null for that.
            let t = TempDir::new("rootmeta");
            let v = root_meta(t.path()).unwrap();
            let flags = Real.flags(t.path()).unwrap().map(|f| f & INODE_FLAGS);
            assert_eq!(v.get("flags"), Some(&flags.into()));
            let projid = Real.projid(t.path()).unwrap();
            assert_eq!(v.get("projid"), Some(&projid.into()));
        }

        /// Read as load reads them.
        #[test]
        fn extended_attributes() {
            // autorewritten
            let t = TempDir::new("rootmeta");
            let d = t.path();
            let all: Vec<u8> = (0..=255).collect();
            let ours: [(&str, &[u8]); 3] =
                [("user.z", &all), ("user.empty ", b""), ("user.a", b"\0")];
            if !ours.iter().all(|(name, value)| set(d, name, value)) {
                return;
            }
            let v = root_meta(d).unwrap();
            // As text: the keys' order too.
            let entry = Obj::new().set("name", "user.a").set("hex", "00").build();
            assert!(v.compact().contains(&entry.compact()));
            let layout = Obj::new().set(KEY, v).build();
            let read = RootMeta::of_layout(&layout).unwrap().unwrap().xattrs;
            let names: Vec<&String> = read.iter().map(|(name, _)| name).collect();
            assert_eq!(names, Vec::from_iter(&Real.xattr_names(d).unwrap()));
            for (name, value) in ours {
                assert!(read.contains(&(name.into(), value.into())), "{name}");
            }
        }

        #[test]
        fn hex_digits() {
            assert_eq!(hex(b""), "");
            assert_eq!(hex(b"\x00\x0f\xa5\xff"), "000fa5ff");
            assert_eq!(hex(&[0xa5; 5000]), "a5".repeat(5000));
        }

        #[test]
        fn not_a_directory() {
            let t = TempDir::new("rootmeta");
            let (file, link) = (t.path().join("file"), t.path().join("link"));
            assert_eq!(error(&file), ": No such file or directory (os error 2)");
            std::fs::write(&file, b"").unwrap();
            assert_eq!(error(&file), " isn't a directory");
            symlink(t.path(), &link).unwrap();
            assert_eq!(error(&link), " isn't a directory");
        }

        /// What can't be read or carried is an error, the first of several
        /// in the order of the reads.
        #[test]
        fn the_first_error() {
            // autorewritten
            const DENIED: &str = "Permission denied (os error 13)";
            // 2286: past what an i64 holds in nanoseconds.
            const LATE: i64 = 10_000_000_000;
            // Hidden, for the atime.
            let t = Tree::hidden("rootmeta");
            let d = t.root();
            if set_times(d, 1, LATE) {
                let e = error(d);
                assert_eq!(e, ": its mtime is outside what snapshot_root can carry");
            }
            if set_times(d, LATE, LATE) {
                let e = error(d);
                assert_eq!(e, ": its atime is outside what snapshot_root can carry");
            }
            if let Some(e) = unreadable(d) {
                assert_eq!(e, format!("D: its inode flags can't be read: {DENIED}"));
            }
            if set(d, "user.x", b"1")
                && let Some(e) = unreadable(d)
            {
                assert_eq!(e, format!("D: extended attribute user.x: {DENIED}"));
                Real.remove_xattr(d, "user.x").unwrap();
            }
            if set(d, "user.\n", b"1") {
                let bad = r#"'s extended attribute "user.\n" has a name system.json can't carry"#;
                assert_eq!(error(d), bad);
                // Its value isn't asked for.
                if let Some(e) = unreadable(d) {
                    assert_eq!(e, format!("D{bad}"));
                }
            }
        }

        #[test]
        fn one_attribute() {
            // autorewritten
            let t = TempDir::new("rootmeta");
            let (d, link) = (t.path(), t.path().join("link"));
            let text = |p: &str, n| sys::lgetxattr(Path::new(p), n).unwrap_err().to_string();
            let nul = "nul byte found in provided data at position: ";
            assert_eq!(text("/\0", "user\0"), format!("{nul}1"));
            assert_eq!(text("/", "user\0"), format!("{nul}4"));
            assert_eq!(
                text(link.to_str().unwrap(), "user.x"),
                "No such file or directory (os error 2)"
            );
            if !set(d, "user.x", b"1") {
                return;
            }
            assert_eq!(sys::lgetxattr(d, "user.x").unwrap(), b"1");
            // The link itself has none.
            symlink(d, &link).unwrap();
            let e = sys::lgetxattr(&link, "user.x").unwrap_err();
            assert_eq!(e.raw_os_error(), Some(61));
        }

        /// A value that grows or shrinks between the question of its size and
        /// its read comes whole all the same, the old one or the new.
        #[test]
        fn an_attribute_that_changes() {
            // autorewritten
            let t = TempDir::new("rootmeta");
            let d = t.path();
            // Mostly growing: a buffer too small is the likelier miss.
            let values: Vec<Vec<u8>> = (1..10).map(|n| vec![n; usize::from(n) * 100]).collect();
            if !set(d, "user.x", &values[0]) {
                return;
            }
            std::thread::scope(|s| {
                let writer = s.spawn(|| {
                    for value in values.iter().cycle().take(3000) {
                        Real.set_xattr(d, "user.x", value).unwrap();
                    }
                });
                while !writer.is_finished() {
                    let got = sys::lgetxattr(d, "user.x").unwrap();
                    assert!(values.contains(&got), "{got:?}");
                }
            });
        }

        /// Failures that no directory gives at will, by a seccomp filter.
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        #[test]
        fn calls_that_fail() {
            // autorewritten
            const X86: bool = cfg!(target_arch = "x86_64");
            // llistxattr(2) with no buffer, and ioctl(2) with
            // FS_IOC_FSGETXATTR.
            let list = (if X86 { 195 } else { 12 }, 0);
            let projid = (if X86 { 16 } else { 29 }, 0x801C_581F);
            let t = TempDir::new("rootmeta");
            let d = t.path();
            // `root_meta` of D in a thread where CALL fails with ERRNO.
            let failing = |call, errno| {
                std::thread::scope(|s| {
                    let run = move || filter(call, errno).map(|()| root_meta(d));
                    s.spawn(run).join().unwrap()
                })
            };
            let unsupported = match failing(list, 95) {
                Ok(r) => r.unwrap(),
                // EPERM, EACCES, EINVAL, ENOSYS: some containers, old
                // kernels and qemu-user refuse a filter.
                Err(e) => {
                    assert!(matches!(e.raw_os_error(), Some(1 | 13 | 22 | 38)), "{e}");
                    eprintln!("no filter of system calls here ({e}): not tested");
                    return;
                }
            };
            assert_eq!(unsupported.get("xattrs"), Some(&Value::Arr(vec![])));
            let error = |call| failing(call, 1).unwrap().unwrap_err();
            let (p, denied) = (d.display(), "Operation not permitted (os error 1)");
            assert_eq!(
                error(list),
                format!("{p}: its extended attributes can't be listed: {denied}")
            );
            assert_eq!(
                error(projid),
                format!("{p}: its project ID can't be read: {denied}")
            );
        }

        /// From now on this thread's system call NR fails with ERRNO where
        /// its second argument's low half is ARG.
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        fn filter((nr, arg): (u32, u32), errno: u32) -> std::io::Result<()> {
            // autorewritten
            use std::ffi::{c_int, c_ulong};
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
            let ops = [
                // The call's number, at 0 in struct seccomp_data; is it NR?
                Op(0x20, 0, 0, 0),
                Op(0x15, 0, 3, nr),
                // Its second argument, at 24; is it ARG?
                Op(0x20, 0, 0, 24),
                Op(0x15, 0, 1, arg),
                // Then ERRNO, else allowed.
                Op(0x06, 0, 0, 0x0005_0000 | errno),
                Op(0x06, 0, 0, 0x7fff_0000),
            ];
            let program = Program(6, ops.as_ptr());
            let (on, none): (c_ulong, c_ulong) = (1, 0);
            // SAFETY: this option takes four integers and no pointer.
            if unsafe { prctl(NO_NEW_PRIVS, on, none, none, none) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: a program of six operations, all alive; the kernel
            // copies them.
            if unsafe { prctl(SECCOMP, MODE_FILTER, &raw const program) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
    }
}
