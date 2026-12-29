//! Readies each btrfs snapshot that load's restore stage makes of a base for
//! the archiver's exact restore into it (load/snapshots.rs).
//!
//! A shared snapshot comes back as a writable snapshot of its base (the
//! subvolume it was a snapshot of on the source, restored by then), which
//! `rustic-bko restore --exact` then makes exact from the backup: it removes
//! what the backup's snapshot hasn't got and rewrites what differs.  Three
//! things that the base brings along would make it fail or come out wrong, so
//! `clear_tree` takes them out of DIR, the new snapshot, first.
//!
//! **Immutable and append-only entries** (chattr +i, +a).  Linux lets no one
//! unlink, rename or rewrite an immutable file, nor remove anything from an
//! immutable or append-only directory.  rustic-bko takes those flags off only
//! where the backup's node for the entry says it had them, so what the snapshot
//! hasn't got at all keeps them, and the restore fails, "Operation not
//! permitted": `BackShot2`'s btrfs-1 content on anduinos2, planted in /srv
//! after the deployment snapshot of @root was taken, so in the base and not in
//! the snapshot.  So `FS_IMMUTABLE_FL` and `FS_APPEND_FL` go off each regular
//! file and directory that has either, DIR included.  An entry with neither
//! isn't written to: it keeps its change time, and its inode stays shared with
//! the base's.  The snapshot still ends with exactly the source's flags: an
//! entry whose flag went off no longer matches its node's metadata, so the
//! restore sets that again, the flags last (rustic-bko's late flags pass).  The
//! base keeps its own flags, as only DIR is changed.
//!
//! **The empty directories that btrfs shows** in a snapshot where the base has
//! a subvolume nested (inode 2, `Flags::is_stub`).  Nothing can be made in
//! one, and its mode, owner and times can't be set.  Where the source's
//! snapshot was taken before that subvolume was made (systemd's
//! /var/lib/machines), the backup may have a directory with files there, and
//! the restore fails, "Permission denied", or an empty one with mode 0700,
//! which comes back 0755.  So they are removed, and the restore makes real
//! ones.
//!
//! **The sticky bit of a directory that its group or others may write in**
//! (/tmp, /var/tmp).  There Linux refuses even root an open with `O_CREAT` of
//! another user's file (`fs.protected_regular`, which systemd sets to 1, Debian
//! and Ubuntu to 2), and that is how rustic-bko opens a file to rewrite it: a
//! user's file that had changed since the snapshot failed at every try,
//! "Permission denied".  So the bit goes off; the restore puts each directory's
//! mode back after its files.
//!
//! Each entry is opened by its name in its directory's descriptor, through
//! /proc/self/fd, so a tree deeper than `PATH_MAX` is walked whole.  What is
//! listed as a symlink or a special file is left alone, unopened.  Each entry
//! changed is named (`Walked::report`).  A file system that keeps no inode
//! flags has none to clear; anything else that fails is an error, listed once
//! the rest is done.  Linux only (btrfs).

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, FileType, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

/// `FS_IMMUTABLE_FL` (linux/fs.h).
pub const IMMUTABLE: u32 = 0x10;
/// `FS_APPEND_FL`.
pub const APPEND: u32 = 0x20;
/// The inode flags that stop a restore from removing, replacing or rewriting
/// an entry.
pub const RESTRICTING: u32 = IMMUTABLE | APPEND;

/// REL, a path from DIR, as printed: printable ASCII as it is, any other byte
/// and `\` as \xNN; DIR itself (empty) as ".".
pub fn show(rel: &[u8]) -> String {
    // autorewritten
    if rel.is_empty() {
        return ".".into();
    }
    rel.iter()
        .map(|&b| match b {
            b' '..=b'~' if b != b'\\' => char::from(b).to_string(),
            _ => format!("\\x{b:02x}"),
        })
        .collect()
}

/// Those of FLAGS that restrict, as chattr's letters.
pub fn letters(flags: u32) -> String {
    match flags & RESTRICTING {
        IMMUTABLE => "i",
        APPEND => "a",
        RESTRICTING => "i a",
        _ => "",
    }
    .into()
}

/// What a walk did.  Each path is from DIR, and empty for DIR itself.
#[derive(Debug, Default)]
pub struct Walked {
    /// How many entries it looked at the flags of, DIR included: not those in
    /// `removed`, nor those that couldn't be opened or removed, or had changed.
    pub seen: u64,
    /// The entries it took restricting flags off, each with those it had.
    pub cleared: Vec<(Vec<u8>, u32)>,
    /// The directories it took the sticky bit off.
    pub unstuck: Vec<Vec<u8>>,
    /// btrfs's empty directories, which it removed.
    pub removed: Vec<Vec<u8>>,
    /// What failed, each a line that starts with the entry's path.
    pub errors: Vec<String>,
}

impl Walked {
    /// What it changed, a line for each change, for the log.
    pub fn report(&self) -> Vec<String> {
        // autorewritten
        let mut lines = Vec::new();
        for (rel, had) in &self.cleared {
            let had = letters(*had);
            lines.push(format!("{}: its flags taken off: {had}", show(rel)));
        }
        for rel in &self.unstuck {
            lines.push(format!("{}: its sticky bit taken off", show(rel)));
        }
        for rel in &self.removed {
            lines.push(format!(
                "{}: removed, the empty directory btrfs has in a snapshot \
                 where a subvolume is nested",
                show(rel)
            ));
        }
        lines
    }
}

/// Takes out of DIR what would spoil an exact restore into it (see the top of
/// this file): the restricting flags of each regular file and directory, DIR
/// included, through OPS; the sticky bit of each directory that its group or
/// others may write in, DIR included; and btrfs's empty directories below it.
/// Err only when DIR can't be walked at all: it isn't a directory, or can't
/// be opened.
pub fn clear_tree(dir: &Path, ops: &mut impl Flags) -> Result<Walked, String> {
    // autorewritten
    let failed = |e: io::Error| format!("{}: {e}", dir.display());
    if !std::fs::symlink_metadata(dir).map_err(failed)?.is_dir() {
        return Err(format!("{}: not a directory", dir.display()));
    }
    let root = File::open(dir).map_err(failed)?;
    let mut walk = Walk {
        ops,
        rel: Vec::new(),
        done: Walked::default(),
    };
    walk.clear(&root);
    walk.descend(&root);
    Ok(walk.done)
}

/// A walk under way.  What `visit`, `clear_flags` and `clear_sticky` return as
/// an error doesn't name the entry: `failed` does.
struct Walk<'a, F> {
    ops: &'a mut F,
    /// The path from DIR of the entry it is at.
    rel: Vec<u8>,
    done: Walked,
}

impl<F: Flags> Walk<'_, F> {
    /// Notes that WHAT failed at the entry it is at.
    fn failed(&mut self, what: impl Display) {
        let line = format!("{}: {what}", show(&self.rel));
        self.done.errors.push(line);
    }

    /// Visits each regular file and directory below DIR, the directory it is
    /// at: depth first, by name.  Only the directories from the top down to
    /// the entry it is at are held open, one descriptor each.
    fn descend(&mut self, dir: &File) {
        // autorewritten
        let at = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        for (name, kind) in self.list(&at) {
            let len = self.rel.len();
            if len > 0 {
                self.rel.push(b'/');
            }
            self.rel.extend_from_slice(name.as_bytes());
            if let Err(e) = self.visit(&at.join(name), kind) {
                self.failed(e);
            }
            self.rel.truncate(len);
        }
    }

    /// The regular files and directories in AT, the directory it is at, by
    /// name.
    fn list(&mut self, at: &Path) -> Vec<(OsString, FileType)> {
        // autorewritten
        let entries = match std::fs::read_dir(at) {
            Ok(entries) => entries,
            Err(e) => {
                self.failed(format_args!("not read: {e}"));
                return Vec::new();
            }
        };
        let mut found = Vec::new();
        for entry in entries {
            match entry.and_then(|e| Ok((e.file_name(), e.file_type()?))) {
                Ok(entry) => found.push(entry),
                Err(e) => self.failed(format_args!("not read whole: {e}")),
            }
        }
        found.retain(|(_, kind)| kind.is_file() || kind.is_dir());
        found.sort_by(|(a, _), (b, _)| a.cmp(b));
        found
    }

    /// Opens the entry it is at by PATH, listed as a LISTED; removes it if it
    /// is one of btrfs's empty directories, else clears it and all below it.
    fn visit(&mut self, path: &Path, listed: FileType) -> Result<(), String> {
        // autorewritten
        // Something else may have taken the name since it was listed.  Its
        // type tells, but for a symlink to something of the same type, which
        // the open follows; and a FIFO with no writer blocks the open.
        let f = File::open(path).map_err(|e| format!("not opened: {e}"))?;
        let m = f.metadata().map_err(|e| e.to_string())?;
        if m.file_type() != listed {
            let mode = m.mode();
            return Err(format!("changed while it was walked (mode {mode:o})"));
        }
        if self.ops.is_stub(&m) {
            std::fs::remove_dir(path).map_err(|e| format!("not removed: {e}"))?;
            self.done.removed.push(self.rel.clone());
            return Ok(());
        }
        self.clear(&f);
        if listed.is_dir() {
            self.descend(&f);
        }
        Ok(())
    }

    /// Clears F, the entry it is at: its flags first, as an immutable
    /// directory's mode can't be set; its sticky bit even if they stay.
    fn clear(&mut self, f: &File) {
        self.done.seen += 1;
        if let Err(e) = self.clear_flags(f) {
            self.failed(e);
        }
        if let Err(e) = self.clear_sticky(f) {
            self.failed(e);
        }
    }

    /// Takes F's restricting flags off, if it has any; its others stay.
    fn clear_flags(&mut self, f: &File) -> Result<(), String> {
        // autorewritten
        let flags = self.ops.get(f);
        let flags = flags.map_err(|e| format!("its flags not read: {e}"))?;
        let flags = flags.unwrap_or(0);
        if flags & RESTRICTING != 0 {
            self.ops
                .set(f, flags & !RESTRICTING)
                .map_err(|e| format!("its flags ({}) not taken off: {e}", letters(flags)))?;
            let had = flags & RESTRICTING;
            self.done.cleared.push((self.rel.clone(), had));
        }
        Ok(())
    }

    /// Takes F's sticky bit off, if it is a directory that its group or others
    /// may write in.
    fn clear_sticky(&mut self, f: &File) -> Result<(), String> {
        let m = f.metadata().map_err(|e| e.to_string())?;
        let mode = m.mode();
        if m.is_dir() && mode & 0o1000 != 0 && mode & 0o022 != 0 {
            f.set_permissions(std::fs::Permissions::from_mode(mode & 0o6777))
                .map_err(|e| format!("its sticky bit not taken off: {e}"))?;
            self.done.unstuck.push(self.rel.clone());
        }
        Ok(())
    }
}

/// An open file's inode flags, read and set.
pub trait Flags {
    /// F's flags; None where its file system keeps none.
    fn get(&mut self, f: &File) -> io::Result<Option<u32>>;
    /// Sets F's flags to FLAGS.
    fn set(&mut self, f: &File, flags: u32) -> io::Result<()>;
    /// Whether M is what btrfs shows in a snapshot where a subvolume is nested
    /// in what it was taken of: a directory with the inode number 2
    /// (`BTRFS_EMPTY_SUBVOL_DIR_OBJECTID`), which no other has on btrfs.
    fn is_stub(&self, m: &Metadata) -> bool {
        m.is_dir() && m.ino() == 2
    }
}

/// The kernel's own flags: `FS_IOC_GETFLAGS` and `FS_IOC_SETFLAGS`, on Linux,
/// on an architecture with the generic ioctl numbers; elsewhere an error.
pub struct Kernel;

/// An 'f' ioctl's number as asm-generic encodes it: DIR (read 2, write 1) in
/// bits 30-31, its argument's SIZE in 16-29, the 'f' in 8-15, NR in 0-7.
#[allow(dead_code, reason = "only the tests use it where Kernel has no ioctl")]
const fn ioc_f(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'f' as u32) << 8) | nr
}

cfg_select! {
    all(
        target_os = "linux",
        any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )
    ) => {
        mod sys {
            use std::os::raw::{c_int, c_long};

            /// ioctl's request as the libc declares it: an int in musl's, an
            /// unsigned long in glibc's.
            #[cfg(target_env = "musl")]
            pub(super) type IoctlReq = c_int;
            #[cfg(not(target_env = "musl"))]
            pub(super) type IoctlReq = std::os::raw::c_ulong;

            /// _IOR('f', 1, long) and _IOW('f', 2, long); on musl the same 32
            /// bits as an int (GETFLAGS negative), which the ABI sign-extends
            /// as an int.
            const SIZE: usize = size_of::<c_long>();
            pub(super) const GETFLAGS: IoctlReq = super::ioc_f(2, 1, SIZE) as IoctlReq;
            pub(super) const SETFLAGS: IoctlReq = super::ioc_f(1, 2, SIZE) as IoctlReq;

            // The errors of a file system that keeps no inode flags; these
            // numbers hold on each architecture above.
            pub(super) const EINVAL: i32 = 22;
            pub(super) const ENOTTY: i32 = 25;
            pub(super) const EOPNOTSUPP: i32 = 95;

            // SAFETY: ioctl(2) is variadic and returns int in every Linux
            // libc, and this prototype is each libc's exactly: the request an
            // int on musl and an unsigned long on glibc (IoctlReq).
            unsafe extern "C" {
                pub(super) fn ioctl(fd: c_int, request: IoctlReq, ...) -> c_int;
            }
        }

        impl Flags for Kernel {
            fn get(&mut self, f: &File) -> io::Result<Option<u32>> {
                // autorewritten
                let mut flags: i32 = 0;
                // SAFETY: f's descriptor is open for the call; FS_IOC_GETFLAGS
                // writes one int (whatever size its number says) through the
                // pointer, to flags, which outlives the call.
                let rc = unsafe { sys::ioctl(f.as_raw_fd(), sys::GETFLAGS, &raw mut flags) };
                if rc == 0 {
                    return Ok(Some(flags.cast_unsigned()));
                }
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(sys::ENOTTY | sys::EINVAL | sys::EOPNOTSUPP) => Ok(None),
                    _ => Err(e),
                }
            }

            fn set(&mut self, f: &File, flags: u32) -> io::Result<()> {
                // autorewritten
                let flags = flags.cast_signed();
                // SAFETY: f's descriptor is open for the call; FS_IOC_SETFLAGS
                // reads one int through the pointer, from flags, which
                // outlives the call.
                let rc = unsafe { sys::ioctl(f.as_raw_fd(), sys::SETFLAGS, &raw const flags) };
                if rc == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            }
        }
    }
    _ => {
        impl Flags for Kernel {
            fn get(&mut self, _f: &File) -> io::Result<Option<u32>> {
                Err(io::Error::other(
                    "inode flags are read only on Linux, on an architecture holt knows the ioctl's number of",
                ))
            }

            fn set(&mut self, _f: &File, _flags: u32) -> io::Result<()> {
                Err(io::Error::other("inode flags are set only on Linux"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;

    /// Inode flags kept by inode number, not in the file system: what a
    /// test gives a file, without the root that +i and +a need.
    #[derive(Default)]
    struct Fake {
        flags: HashMap<u64, u32>,
        sets: Vec<u64>,
        refuse: Option<u64>,
        stubs: Vec<u64>,
    }

    impl Flags for Fake {
        fn get(&mut self, f: &File) -> io::Result<Option<u32>> {
            Ok(Some(*self.flags.get(&f.metadata()?.ino()).unwrap_or(&0)))
        }
        fn set(&mut self, f: &File, flags: u32) -> io::Result<()> {
            let ino = f.metadata()?.ino();
            if self.refuse == Some(ino) {
                return Err(io::Error::from_raw_os_error(1));
            }
            self.sets.push(ino);
            self.flags.insert(ino, flags);
            Ok(())
        }
        fn is_stub(&self, m: &Metadata) -> bool {
            Kernel.is_stub(m) || self.stubs.contains(&m.ino())
        }
    }

    fn ino(p: &Path) -> u64 {
        std::fs::symlink_metadata(p).unwrap().ino()
    }

    /// anduinos2's case in small: a tree with an immutable file, an
    /// append-only one, an immutable directory, a hard link to the
    /// immutable file, a symlink to it and a FIFO.  Only those with flags
    /// are set, each once (the hard link's second name finds it cleared),
    /// keeping their other flags; the symlink and FIFO aren't opened.
    #[test]
    fn clears_only_what_has_them() {
        let t = crate::testutil::TempDir::new("unflag");
        let d = t.path().join("root");
        std::fs::create_dir_all(d.join("srv/bs2/b")).unwrap();
        std::fs::create_dir_all(d.join("etc")).unwrap();
        std::fs::write(d.join("srv/bs2/b/f26"), b"i").unwrap();
        std::fs::write(d.join("srv/bs2/b/f31"), b"a").unwrap();
        std::fs::write(d.join("etc/plain"), b"").unwrap();
        std::fs::hard_link(d.join("srv/bs2/b/f26"), d.join("etc/link")).unwrap();
        std::os::unix::fs::symlink("../srv/bs2/b/f26", d.join("etc/sym")).unwrap();
        let fifo = std::process::Command::new("mkfifo")
            .arg(d.join("etc/fifo"))
            .status()
            .unwrap();
        assert!(fifo.success());
        let mut ops = Fake::default();
        ops.flags
            .insert(ino(&d.join("srv/bs2/b/f26")), IMMUTABLE | 0x0008_0000);
        ops.flags.insert(ino(&d.join("srv/bs2/b/f31")), APPEND);
        ops.flags.insert(ino(&d.join("srv/bs2")), IMMUTABLE);
        ops.flags.insert(ino(&d.join("etc/plain")), 0x0008_0000);
        let w = clear_tree(&d, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        let got: Vec<(String, u32)> = w.cleared.iter().map(|(r, f)| (show(r), *f)).collect();
        // Depth first by name: etc/link before srv (f26's first name met).
        assert_eq!(
            got,
            vec![
                ("etc/link".to_string(), IMMUTABLE),
                ("srv/bs2".into(), IMMUTABLE),
                ("srv/bs2/b/f31".into(), APPEND)
            ]
        );
        assert_eq!(ops.flags[&ino(&d.join("srv/bs2/b/f26"))], 0x0008_0000);
        assert_eq!(ops.flags[&ino(&d.join("etc/plain"))], 0x0008_0000);
        assert_eq!(
            ops.sets.len(),
            3,
            "only those with a restricting flag are set"
        );
        // DIR, etc, link, plain, srv, bs2, b, f26, f31: not sym or fifo.
        assert_eq!(w.seen, 9);
    }

    /// The empty directories btrfs leaves where a subvolume was nested go,
    /// from an immutable directory too; one that isn't empty is reported.
    #[test]
    fn btrfss_empty_directories_go() {
        let t = crate::testutil::TempDir::new("unflag-stubs");
        let d = t.path().join("root");
        for x in ["var/lib/machines", "var/lib/portables", "var/own", "srv/a"] {
            std::fs::create_dir_all(d.join(x)).unwrap();
        }
        let its = |p: &str| ino(&d.join(p));
        let mut ops = Fake {
            stubs: vec![
                its("var/lib/machines"),
                its("var/lib/portables"),
                its("srv"),
            ],
            ..Fake::default()
        };
        ops.flags.insert(its("var/lib"), IMMUTABLE);
        let w = clear_tree(&d, &mut ops).unwrap();
        assert_eq!(
            w.removed,
            [b"var/lib/machines".to_vec(), b"var/lib/portables".to_vec()]
        );
        assert_eq!(w.cleared.len(), 1);
        assert!(!d.join("var/lib/machines").exists() && !d.join("var/lib/portables").exists());
        assert!(d.join("var/own").exists() && d.join("srv/a").exists());
        assert!(
            w.errors.len() == 1 && w.errors[0].starts_with("srv: not removed: "),
            "{:?}",
            w.errors
        );
    }

    /// The sticky bit goes off the directories others may write in, DIR
    /// itself and one in an immutable one included: not off their own, and not
    /// off a file; the other bits stay.
    #[test]
    fn a_shared_directorys_sticky_bit_goes() {
        let t = crate::testutil::TempDir::new("unflag-sticky");
        let d = t.path().join("root");
        std::fs::create_dir_all(d.join("var/tmp/mine")).unwrap();
        std::fs::create_dir_all(d.join("grp")).unwrap();
        std::fs::write(d.join("var/tmp/f"), b"").unwrap();
        let set = |p: &str, m| {
            std::fs::set_permissions(d.join(p), std::fs::Permissions::from_mode(m)).unwrap();
        };
        let modes = [
            ("grp", 0o3770, 0o2770),
            ("var/tmp/mine", 0o1755, 0o1755),
            ("var/tmp/f", 0o1666, 0o1666),
            ("var/tmp", 0o1777, 0o777),
            ("", 0o1777, 0o777),
        ];
        for (p, m, _) in modes {
            set(p, m);
        }
        let mut ops = Fake::default();
        ops.flags.insert(ino(&d.join("var")), IMMUTABLE);
        let w = clear_tree(&d, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        let got: Vec<String> = w.unstuck.iter().map(|r| show(r)).collect();
        assert_eq!(got, [".", "grp", "var/tmp"]);
        for (p, _, m) in modes {
            let is = std::fs::metadata(d.join(p)).unwrap().mode() & 0o7777;
            assert_eq!(is, m, "{p}");
        }
    }

    /// A tree deeper than `PATH_MAX` (`BackShot2`'s deep0) is walked whole:
    /// each entry opened by name in its directory's descriptor.
    #[test]
    fn walks_past_path_max() {
        let t = crate::testutil::TempDir::new("unflag-deep");
        let d = t.path().join("root");
        std::fs::create_dir(&d).unwrap();
        let name = "x".repeat(200);
        let mut cur = File::open(&d).unwrap();
        for _ in 0..30 {
            let at = PathBuf::from(format!("/proc/self/fd/{}", cur.as_raw_fd())).join(&name);
            std::fs::create_dir(&at).unwrap();
            cur = File::open(&at).unwrap();
        }
        let leaf = PathBuf::from(format!("/proc/self/fd/{}", cur.as_raw_fd())).join("leaf");
        std::fs::write(&leaf, b"x").unwrap();
        let leaf_ino = ino(&leaf);
        drop(cur);
        let mut ops = Fake::default();
        ops.flags.insert(leaf_ino, IMMUTABLE | APPEND);
        let w = clear_tree(&d, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        assert_eq!(w.seen, 32);
        assert_eq!(w.cleared.len(), 1);
        let (rel, fl) = &w.cleared[0];
        assert!(rel.len() > 4096 && rel.ends_with(b"/leaf"), "{}", rel.len());
        assert_eq!(*fl, IMMUTABLE | APPEND);
        assert_eq!(ops.flags[&leaf_ino], 0);
        // TempDir removes it as it is dropped: a remove_dir_all of a tree
        // past PATH_MAX, which std does by descriptors too.
    }

    /// What can't be cleared is an error naming it, and the rest is still
    /// done; a DIR that isn't a directory is refused.
    #[test]
    fn a_failure_is_reported_and_the_rest_done() {
        let t = crate::testutil::TempDir::new("unflag-fail");
        let d = t.path().join("root");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("a"), b"").unwrap();
        std::fs::write(d.join("b"), b"").unwrap();
        let mut ops = Fake::default();
        ops.flags.insert(ino(&d.join("a")), IMMUTABLE);
        ops.flags.insert(ino(&d.join("b")), APPEND);
        ops.refuse = Some(ino(&d.join("a")));
        let w = clear_tree(&d, &mut ops).unwrap();
        assert_eq!(
            w.errors,
            vec![
                "a: its flags (i) not taken off: Operation not permitted (os error 1)".to_string()
            ]
        );
        assert_eq!(w.cleared, vec![(b"b".to_vec(), APPEND)]);
        assert!(
            clear_tree(&d.join("a"), &mut Fake::default())
                .unwrap_err()
                .ends_with("/a: not a directory")
        );
        std::os::unix::fs::symlink(&d, t.path().join("link")).unwrap();
        assert!(
            clear_tree(&t.path().join("link"), &mut Fake::default())
                .unwrap_err()
                .ends_with("/link: not a directory")
        );
    }

    #[test]
    fn names_are_shown_escaped() {
        assert_eq!(show(b""), ".");
        assert_eq!(show(b"a/b c"), "a/b c");
        assert_eq!(show(b"n\nl/\xff\\"), "n\\x0al/\\xff\\x5c");
        assert_eq!(letters(IMMUTABLE | APPEND | 0x80), "i a");
        assert_eq!(letters(0), "");
    }

    /// `FS_IOC_GETFLAGS` and `FS_IOC_SETFLAGS` as linux/fs.h gives them, for a
    /// long of 8 bytes and of 4.
    #[test]
    fn ioctl_numbers_are_linux_fs_h() {
        assert_eq!(ioc_f(2, 1, 8), 0x8008_6601);
        assert_eq!(ioc_f(1, 2, 8), 0x4008_6602);
        assert_eq!(ioc_f(2, 1, 4), 0x8004_6601);
        assert_eq!(ioc_f(1, 2, 4), 0x4004_6602);
        #[cfg(all(
            target_os = "linux",
            target_env = "musl",
            any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )
        ))]
        assert_eq!(
            (sys::GETFLAGS, sys::SETFLAGS),
            (0x8008_6601_u32 as i32, 0x4008_6602)
        );
    }

    /// The kernel's own flags, as root on a file system that keeps them
    /// (the test's TMPDIR: tmpfs since Linux 6.0, ext4, btrfs, xfs): an
    /// immutable file and an append-only directory refuse their removal
    /// until the walk has cleared them, and their other flags stay.  Skipped
    /// where it can't be set up, which with BKO_HOLT_NEED_ROOT set fails.
    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_flags_cleared_as_root() {
        use crate::skip::{NEED_ROOT, skip_unless};
        if crate::sys::euid() != 0 {
            skip_unless(NEED_ROOT, "not root");
            return;
        }
        let t = crate::testutil::TempDir::new("unflag-root");
        let d = t.path().join("root");
        std::fs::create_dir_all(d.join("dir")).unwrap();
        std::fs::write(d.join("dir/f"), b"x").unwrap();
        let f = File::open(d.join("dir/f")).unwrap();
        let dir = File::open(d.join("dir")).unwrap();
        let mut k = Kernel;
        let Ok(Some(had)) = k.get(&f) else {
            skip_unless(
                NEED_ROOT,
                &format!("no inode flags in {}", t.path().display()),
            );
            return;
        };
        if k.set(&f, had | IMMUTABLE).is_err() {
            skip_unless(NEED_ROOT, &format!("+i refused in {}", t.path().display()));
            return;
        }
        let dhad = k.get(&dir).unwrap().unwrap();
        k.set(&dir, dhad | APPEND).unwrap();
        assert!(std::fs::remove_file(d.join("dir/f")).is_err());
        let w = clear_tree(&d, &mut Kernel).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        assert_eq!(
            w.cleared,
            vec![(b"dir".to_vec(), APPEND), (b"dir/f".to_vec(), IMMUTABLE)]
        );
        assert_eq!(k.get(&f).unwrap(), Some(had));
        assert_eq!(k.get(&dir).unwrap(), Some(dhad));
        std::fs::remove_file(d.join("dir/f")).unwrap();
    }

    /// The kernel's flags as anyone may read them: a /proc file has no
    /// inode flags (ENOTTY, so None, not an error); a file of the test's TMPDIR
    /// has none that restrict, or none at all.  And the subcommand: its
    /// usage, a DIR that isn't there, and a tree with nothing to clear,
    /// which it walks and leaves as it was.
    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_flags_read_and_the_subcommand() {
        let proc_file = File::open("/proc/self/status").unwrap();
        assert!(matches!(Kernel.get(&proc_file), Ok(None)));
        let t = crate::testutil::TempDir::new("unflag-read");
        let d = t.path().join("tree");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/f"), b"x").unwrap();
        let f = File::open(d.join("sub/f")).unwrap();
        match Kernel.get(&f) {
            Ok(Some(fl)) => assert_eq!(fl & RESTRICTING, 0, "{fl:#x}"),
            Ok(None) => {}
            Err(e) => panic!("{e}"),
        }
        let before = std::fs::metadata(d.join("sub/f")).unwrap().ctime_nsec();
        assert!(clear_tree(&d.join("gone"), &mut Kernel).is_err());
        let w = clear_tree(&d, &mut Kernel).unwrap();
        assert_eq!((w.report(), w.errors), (vec![], vec![]));
        assert_eq!(
            std::fs::metadata(d.join("sub/f")).unwrap().ctime_nsec(),
            before
        );
    }
}
