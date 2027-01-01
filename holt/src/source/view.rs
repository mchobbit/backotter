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
    fn an_overlays_layers_are_from_the_root_the_upper_first() {
        assert_eq!(
            overlay_options(&["persistent/a/usr".into(), "ostree/b/usr".into()]),
            "lowerdir=/persistent/a/usr:/ostree/b/usr,redirect_dir=follow"
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn there_is_nothing_to_enter() {
        assert_eq!(enter(&[]), Ok(()));
    }

    /// Views that are mounted, and what stops one.
    #[cfg(target_os = "linux")]
    mod mounted {
        use super::super::{View, enter, mnt};
        use crate::skip::{NEED_ROOT, skip, skip_unless};
        use crate::testutil::TempDir;
        use std::fs;
        use std::os::unix::fs::MetadataExt as _;
        use std::path::{Path, PathBuf};
        use std::process::{Command, Stdio};

        /// This thread's mount namespace.
        fn namespace() -> PathBuf {
            fs::read_link("/proc/thread-self/ns/mnt").unwrap()
        }

        /// The mounts this thread sees.
        fn table() -> String {
            fs::read_to_string("/proc/thread-self/mountinfo").unwrap()
        }

        /// Runs `IN_CHILD`, given an empty directory, in this program started
        /// once more for the test NAME, by unshare(1) with FLAG: `-rm`, or `-m`
        /// for what only the real root may.  Its mounts show nowhere else and
        /// end with it.
        fn unshared(flag: &str, name: &str, in_child: fn(&Path)) {
            // autorewritten
            const INSIDE: &str = "BKO_SOURCE_VIEW";
            if let Some(dir) = std::env::var_os(INSIDE) {
                in_child(Path::new(&dir));
                return;
            }
            let unshare = || {
                let mut c = Command::new("unshare");
                c.args([flag, "--propagation", "private"]);
                c
            };
            if !unshare()
                .arg("true")
                .output()
                .is_ok_and(|o| o.status.success())
            {
                skip_unless(NEED_ROOT, &format!("no namespace (unshare {flag})"));
                return;
            }
            let d = TempDir::new("source-view");
            let out = unshare()
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", &format!("source::view::tests::mounted::{name}")])
                .arg("--include-ignored")
                .env(INSIDE, fs::canonicalize(d.path()).unwrap())
                .stderr(Stdio::inherit())
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains(" 1 passed"), "{said}");
        }

        fn is_root() -> bool {
            fs::metadata("/proc/thread-self").unwrap().uid() == 0
        }

        /// Runs CHECK, which is to mount nothing.  The kernel lets no user do
        /// that here; for root it is `unshared`, in case the code is broken.
        fn unmounted(name: &str, check: fn(&Path)) {
            if is_root() {
                unshared("-m", name, check);
            } else {
                check(Path::new("/missing"));
            }
        }

        /// The flags of the mount at AT, and what it is of: type, source and
        /// the file system's own options.
        fn mounted_at(at: &Path) -> (Vec<String>, String) {
            let (table, at) = (table(), at.to_str());
            let line = table.lines().find(|l| l.split(' ').nth(4) == at).unwrap();
            let (mount, of) = line.split_once(" - ").unwrap();
            let flags = mount.split(' ').nth(5).unwrap().split(',');
            (flags.map(str::to_string).collect(), of.to_string())
        }

        /// DIRS over AT, all of them below D.
        fn view(d: &Path, at: &str, dirs: &[&str]) -> View {
            let from_root = |p: &str| {
                let p = d.join(p).into_os_string().into_string().unwrap();
                p.trim_start_matches('/').to_string()
            };
            View {
                at: from_root(at),
                dirs: dirs.iter().map(|p| from_root(p)).collect(),
            }
        }

        fn put(d: &Path, files: &[&str]) {
            for f in files {
                let p = d.join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, f).unwrap();
            }
        }

        /// On most systems there is nothing to mount, and perhaps no right to.
        #[test]
        fn an_empty_view_does_nothing() {
            unmounted("an_empty_view_does_nothing", |_| {
                let before = namespace();
                assert_eq!(enter(&[]), Ok(()));
                assert_eq!(namespace(), before);
            });
        }

        #[test]
        fn binds_are_made_in_their_order_for_this_thread_alone() {
            // autorewritten
            let name = "binds_are_made_in_their_order_for_this_thread_alone";
            unshared("-rm", name, |d| {
                // A mount below /, and all of them shared: what is mounted in a
                // copy of the namespace then shows here too, unless the copy is
                // made private.
                let mount = |args: &[&str]| {
                    let done = Command::new("mount").args(args).status();
                    assert!(done.unwrap().success(), "mount {args:?}");
                };
                let dir = d.to_str().unwrap();
                mount(&["--bind", dir, dir]);
                mount(&["--make-rshared", "/"]);
                put(d, &["new/file", "new/local/hidden", "own/file"]);
                put(d, &["usr/hidden", "opt/file", "home/file"]);
                let (before, outside) = (table(), namespace());

                let inside = || {
                    let views = [
                        view(d, "usr", &["new"]),
                        // On a directory that the first one brought.
                        view(d, "usr/local", &["own"]),
                        view(d, "opt", &[]),
                        // Without what is mounted in it.
                        view(d, "home", &["usr"]),
                    ];
                    assert_eq!(enter(&views), Ok(()));
                    assert_ne!(namespace(), outside);
                    let read = |p: &str| fs::read_to_string(d.join(p)).unwrap();
                    assert_eq!(read("usr/file"), "new/file");
                    assert_eq!(read("usr/local/file"), "own/file");
                    assert_eq!(read("opt/file"), "opt/file");
                    assert!(!d.join("usr/hidden").exists());
                    assert!(!d.join("usr/local/hidden").exists());
                    assert!(d.join("home/local/hidden").exists());
                };
                std::thread::scope(|s| s.spawn(inside).join().unwrap());
                assert_eq!(table(), before);
                assert!(d.join("usr/hidden").exists());
            });
        }

        #[test]
        #[ignore = "root only: mounts an overlay with redirect_dir"]
        fn layers_are_one_read_only_directory() {
            // autorewritten
            unshared("-m", "layers_are_one_read_only_directory", |d| {
                put(d, &["new/both", "old/both", "old/one", "usr/hidden"]);
                match enter(&[view(d, "usr", &["new", "old"])]) {
                    // The kernel's answer to `redirect_dir=follow` there.
                    Err(e) if e.ends_with("Operation not permitted (os error 1)") => {
                        skip_unless(NEED_ROOT, "a container's root, not the real one");
                        return;
                    }
                    done => assert_eq!(done, Ok(())),
                }
                let read = |p: &str| fs::read_to_string(d.join(p)).unwrap();
                assert_eq!(read("usr/both"), "new/both");
                assert_eq!(read("usr/one"), "old/one");
                assert!(!d.join("usr/hidden").exists());
                let (flags, of) = mounted_at(&d.join("usr"));
                assert!(flags.contains(&"ro".into()), "{flags:?}");
                assert!(flags.contains(&"nodev".into()), "{flags:?}");
                assert!(of.starts_with("overlay overlay "), "{of}");
            });
        }

        #[test]
        fn mount_hands_on_all_that_it_is_given() {
            // autorewritten
            unshared("-rm", "mount_hands_on_all_that_it_is_given", |d| {
                put(d, &["new/file", "old/file", "usr/hidden"]);
                let usr = d.join("usr");
                let (source, at) = (Some("bko"), usr.to_str().unwrap());
                let flags = mnt::MS_RDONLY | mnt::MS_NODEV;
                let layers = format!("lowerdir={0}/new:{0}/old", d.display());
                mnt::mount(source, at, Some("overlay"), flags, Some(&layers)).unwrap();
                let (flags, of) = mounted_at(&usr);
                assert_eq!(flags[..2], ["ro", "nodev"]);
                assert!(of.starts_with("overlay bko "), "{of}");
                assert!(of.contains(&layers), "{of}");
            });
        }

        #[test]
        fn only_a_directory_is_mounted_on() {
            // autorewritten
            unshared("-rm", "only_a_directory_is_mounted_on", |d| {
                put(d, &["own/file", "dir/file"]);
                std::os::unix::fs::symlink("dir", d.join("link")).unwrap();
                for at in ["link", "own/file", "missing"] {
                    // Nor is a place without layers passed over.
                    for dirs in [&["own"][..], &[]] {
                        let why = format!("{}/{at} isn't a directory", d.display());
                        assert_eq!(enter(&[view(d, at, dirs)]), Err(why));
                    }
                }
            });
        }

        #[test]
        fn a_mount_that_fails_is_named_with_its_layers() {
            // autorewritten
            unshared("-rm", "a_mount_that_fails_is_named_with_its_layers", |d| {
                put(d, &["old/file", "usr/file"]);
                let failed = |dirs: &[&str]| {
                    let v = view(d, "usr", dirs);
                    let from = v.dirs.join(" over ");
                    let why = "No such file or directory (os error 2)";
                    assert_eq!(
                        enter(&[v]),
                        Err(format!("{}/usr from {from}: {why}", d.display()))
                    );
                };
                failed(&["missing"]);
                failed(&["missing", "old"]);
            });
        }

        #[test]
        fn nothing_is_mounted_after_a_failure() {
            unshared("-rm", "nothing_is_mounted_after_a_failure", |d| {
                put(d, &["new/file", "usr/file", "opt/file"]);
                let views = [view(d, "usr", &["missing"]), view(d, "opt", &["new"])];
                assert!(enter(&views).is_err());
                assert_eq!(fs::read_to_string(d.join("opt/file")).unwrap(), "opt/file");
            });
        }

        #[test]
        fn a_root_that_cant_be_made_private_is_an_error() {
            unshared("-rm", "a_root_that_cant_be_made_private_is_an_error", |d| {
                // Such a root isn't a mount point.
                std::os::unix::fs::chroot(d).unwrap();
                let why = "/ can't be made private: Invalid argument (os error 22)";
                assert_eq!(enter(&[view(d, "usr", &[])]), Err(why.into()));
            });
        }

        #[test]
        fn who_isnt_root_gets_no_namespace() {
            if is_root() {
                skip("root gets one");
                return;
            }
            let why = "no mount namespace of its own: Operation not permitted (os error 1)";
            assert_eq!(enter(&[view(Path::new("/"), "usr", &[])]), Err(why.into()));
        }

        #[test]
        fn a_text_with_a_nul_is_an_error_before_the_call() {
            // autorewritten
            unmounted("a_text_with_a_nul_is_an_error_before_the_call", |_| {
                let nul = "a\0b";
                for e in [
                    mnt::mount(Some(nul), "/missing", None, 0, None),
                    mnt::mount(None, nul, None, 0, None),
                    mnt::mount(None, "/missing", Some(nul), 0, None),
                    mnt::mount(None, "/missing", None, 0, Some(nul)),
                ] {
                    let why = "nul byte found in provided data at position: 1";
                    assert_eq!(e.unwrap_err().to_string(), why);
                }
            });
        }
    }
}
