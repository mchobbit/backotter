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
//! listed as a symlink or a special file is left alone, unopened; one that took
//! an entry's place after that is an error, and is neither followed nor waited
//! for.  Each entry changed is named (`Walked::report`).  A file system that
//! keeps no inode flags has none to clear; anything else that fails is an
//! error, listed once the rest is done.  Linux only (btrfs).

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, FileType, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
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
    let failed = |why: &dyn Display| format!("{}: {why}", dir.display());
    let listed = std::fs::symlink_metadata(dir).map_err(|e| failed(&e))?;
    if !listed.is_dir() {
        return Err(failed(&"not a directory"));
    }
    let (root, _) = open_listed(dir, listed.file_type()).map_err(|e| failed(&e))?;
    let mut walk = Walk {
        ops,
        rel: Vec::new(),
        done: Walked::default(),
    };
    walk.clear(&root);
    walk.descend(&root);
    Ok(walk.done)
}

/// Opens PATH, listed as a LISTED, and gives what it is now.  Something else
/// may have taken the name since.  A symlink there isn't followed: it may lead
/// out of the tree, to what must keep its flags.  Nor is a FIFO's writer waited
/// for, which may never come.  (`O_NONBLOCK` changes nothing in what is done
/// here with a regular file or a directory; only the open of a file that
/// another process has a write lease on fails at once, instead of waiting.)
fn open_listed(path: &Path, listed: FileType) -> Result<(File, Metadata), String> {
    let changed = |m: &Metadata| format!("changed while it was walked (mode {:o})", m.mode());
    let flags = crate::sys::nofollow_nonblock()
        .ok_or("not opened: bko-holt can't keep from following a symlink on this system")?;
    let f = File::options()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type() != listed => changed(&m),
            _ => format!("not opened: {e}"),
        })?;
    let m = f.metadata().map_err(|e| e.to_string())?;
    if m.file_type() != listed {
        return Err(changed(&m));
    }
    Ok((f, m))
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
        let (f, m) = open_listed(path, listed)?;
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
    use crate::testutil::TempDir;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// An inode flag that restricts nothing (`FS_EXTENT_FL`).
    const EXTENTS: u32 = 0x0008_0000;

    /// A call of one of `Flags`' methods, with the inode it was for.
    #[derive(Debug, PartialEq)]
    enum Call {
        Stub(u64),
        Get(u64),
        Set(u64, u32),
    }
    use Call::{Get, Set, Stub};

    /// Inode flags kept by inode number, not in the file system: what a test
    /// gives a file, without the root that +i and +a need.
    #[derive(Default)]
    struct Fake<'a> {
        /// The flags of each inode that has any to read; None for the rest.
        flags: HashMap<u64, u32>,
        /// The inodes whose `set` fails.
        refuse: Vec<u64>,
        /// The inodes that are btrfs's empty directories.
        stubs: Vec<u64>,
        /// Run by each `get`, with the inode, before it answers.
        on_get: Option<Box<dyn FnMut(u64) -> io::Result<()> + 'a>>,
        /// The mode that each `set` leaves its file with.
        mode_after_set: Option<u32>,
        /// Every call, in order.
        calls: RefCell<Vec<Call>>,
    }

    impl Flags for Fake<'_> {
        fn get(&mut self, f: &File) -> io::Result<Option<u32>> {
            let ino = f.metadata()?.ino();
            self.calls.borrow_mut().push(Get(ino));
            if let Some(on_get) = &mut self.on_get {
                on_get(ino)?;
            }
            Ok(self.flags.get(&ino).copied())
        }
        fn set(&mut self, f: &File, flags: u32) -> io::Result<()> {
            // autorewritten
            let ino = f.metadata()?.ino();
            self.calls.borrow_mut().push(Set(ino, flags));
            if self.refuse.contains(&ino) {
                return Err(io::Error::from_raw_os_error(1));
            }
            if let Some(mode) = self.mode_after_set {
                f.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            self.flags.insert(ino, flags);
            Ok(())
        }
        fn is_stub(&self, m: &Metadata) -> bool {
            self.calls.borrow_mut().push(Stub(m.ino()));
            self.stubs.contains(&m.ino())
        }
    }

    /// A temporary directory, and in it the DIR to walk, with DIRS and empty
    /// FILES in it.
    fn tree(tag: &str, dirs: &[&str], files: &[&str]) -> (TempDir, PathBuf) {
        // autorewritten
        let t = TempDir::new(tag);
        let root = t.path().join("root");
        fs::create_dir(&root).unwrap();
        for dir in dirs {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in files {
            fs::write(root.join(file), b"").unwrap();
        }
        (t, root)
    }

    /// Makes the FIFO P, and on Linux opens it for writing too, so that a walk
    /// that opens it doesn't wait for a writer: it fails its test, not hangs.
    /// (POSIX doesn't say what such an open does.)
    fn mkfifo(p: &Path) -> Option<File> {
        let made = std::process::Command::new("mkfifo").arg(p).status();
        assert!(made.unwrap().success());
        let mut both = File::options();
        both.read(true).write(true);
        cfg!(target_os = "linux").then(|| both.open(p).unwrap())
    }

    fn ino(p: &Path) -> u64 {
        fs::symlink_metadata(p).unwrap().ino()
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn chmod(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn shown(rels: &[Vec<u8>]) -> Vec<String> {
        rels.iter().map(|rel| show(rel)).collect()
    }

    /// `Walked::cleared`, the paths as printed.
    fn cleared(w: &Walked) -> Vec<(String, u32)> {
        let cleared = w.cleared.iter();
        cleared.map(|(rel, had)| (show(rel), *had)).collect()
    }

    // Some tests that walk are for Linux alone: the walk's /proc/self/fd paths
    // work there, elsewhere not at all or only partly.

    /// anduinos2's case in small: a tree with an immutable file, an
    /// append-only one, an immutable directory, a hard link to the immutable
    /// file, symlinks and a FIFO.  Only those with a restricting flag are set,
    /// each once (the hard link's second name finds it cleared), and keep
    /// their other flags; the symlinks and the FIFO aren't opened.
    #[test]
    fn clears_only_what_has_them() {
        // autorewritten
        let files = ["srv/bs2/b/f26", "srv/bs2/b/f31", "etc/plain"];
        let (_t, root) = tree("unflag", &["srv/bs2/b", "etc"], &files);
        fs::hard_link(root.join("srv/bs2/b/f26"), root.join("etc/link")).unwrap();
        symlink("../srv/bs2/b/f26", root.join("etc/sym")).unwrap();
        symlink("../srv", root.join("etc/symdir")).unwrap();
        let _writer = mkfifo(&root.join("etc/fifo"));
        let at = |p: &str| ino(&root.join(p));
        let (etc, link, plain) = (at("etc"), at("etc/link"), at("etc/plain"));
        let (srv, bs2, b) = (at("srv"), at("srv/bs2"), at("srv/bs2/b"));
        let f31 = at("srv/bs2/b/f31");
        let mut ops = Fake {
            flags: HashMap::from([
                (link, IMMUTABLE | EXTENTS),
                (f31, APPEND),
                (bs2, RESTRICTING),
                (plain, EXTENTS),
            ]),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        // etc/link before srv: f26's first name met.
        assert_eq!(
            cleared(&w),
            [
                ("etc/link".into(), IMMUTABLE),
                ("srv/bs2".into(), RESTRICTING),
                ("srv/bs2/b/f31".into(), APPEND)
            ]
        );
        // DIR, etc, link, plain, srv, bs2, b, f26, f31.
        assert_eq!(w.seen, 9);
        // DIR is never asked about as one of btrfs's empty directories.
        #[rustfmt::skip]
        assert_eq!(
            ops.calls.into_inner(),
            [
                Get(ino(&root)),
                Stub(etc), Get(etc),
                Stub(link), Get(link), Set(link, EXTENTS),
                Stub(plain), Get(plain),
                Stub(srv), Get(srv),
                Stub(bs2), Get(bs2), Set(bs2, 0),
                Stub(b), Get(b),
                Stub(link), Get(link),
                Stub(f31), Get(f31), Set(f31, 0),
            ]
        );
    }

    /// Each directory comes before what is in it, and names go by their bytes:
    /// not by letter, nor by whole paths ("a-b" is before "a/z" there).
    #[cfg(target_os = "linux")]
    #[test]
    fn walks_depth_first_by_the_names_bytes() {
        // autorewritten
        use std::ffi::OsStr;
        let (_t, root) = tree("unflag-order", &["a"], &["a/z", "a-b", "B", "é"]);
        let mut order = vec![".", "B", "a", "a/z", "a-b", "\\xc3\\xa9"];
        // Not every file system takes a name that isn't UTF-8.
        if fs::write(root.join(OsStr::from_bytes(b"\xff")), b"").is_ok() {
            order.push("\\xff");
        }
        let mut ops = Fake {
            on_get: Some(Box::new(|_| Err(io::Error::other("no")))),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        let errors = order.iter().map(|p| format!("{p}: its flags not read: no"));
        assert_eq!(w.errors, errors.collect::<Vec<_>>());
    }

    /// The empty directories btrfs leaves where a subvolume was nested go,
    /// from an immutable directory too, their own flags not asked for.  What
    /// can't be removed is an error, and isn't walked.  DIR itself stays.
    #[test]
    fn btrfss_empty_directories_go() {
        // autorewritten
        let dirs = ["var/lib/machines", "var/lib/portables", "var/own", "srv/a"];
        let (_t, root) = tree("unflag-stubs", &dirs, &["file"]);
        let at = |p: &str| ino(&root.join(p));
        let stubs = ["", "var/lib/machines", "var/lib/portables", "srv", "file"];
        let mut ops = Fake {
            stubs: stubs.map(at).to_vec(),
            ..Fake::default()
        };
        for p in ["var/lib", "var/lib/machines", "srv", "srv/a"] {
            ops.flags.insert(at(p), IMMUTABLE);
        }
        let w = clear_tree(&root, &mut ops).unwrap();
        assert_eq!(shown(&w.removed), ["var/lib/machines", "var/lib/portables"]);
        assert_eq!(cleared(&w), [("var/lib".into(), IMMUTABLE)]);
        // The system's own words and numbers for why differ.
        assert_eq!(w.errors.len(), 2, "{:?}", w.errors);
        assert!(w.errors[0].starts_with("file: not removed: "));
        assert!(w.errors[1].starts_with("srv: not removed: "));
        // DIR, var, lib, own.
        assert_eq!(w.seen, 4);
        let left = dirs.map(|p| root.join(p).exists());
        assert_eq!(left, [false, false, true, true]);
    }

    /// The default `is_stub`: a directory with the inode number 2.  Linux
    /// numbers a directory in /sys so (/sys/fs on many kernels), and the
    /// device /dev/pts/ptmx; where it doesn't, this proves little.
    #[test]
    fn a_stub_is_a_directory_with_inode_2() {
        for p in ["/proc", "/sys", "/sys/devices", "/sys/fs", "/dev/pts/ptmx"] {
            if let Ok(m) = fs::symlink_metadata(p) {
                assert_eq!(Kernel.is_stub(&m), m.is_dir() && m.ino() == 2, "{p}");
            }
        }
    }

    /// The sticky bit goes off the directories that their group or others may
    /// write in, DIR itself and one in an immutable one included: not off
    /// their own, and not off a file; the other bits stay, and a directory
    /// without it isn't listed.
    #[test]
    fn a_shared_directorys_sticky_bit_goes() {
        // autorewritten
        let dirs = ["var/tmp/mine", "grp", "others", "plain"];
        let (_t, root) = tree("unflag-sticky", &dirs, &["var/tmp/f"]);
        // Each with its mode before and after; DIR last, as it is on the way
        // to the rest.
        let modes = [
            ("grp", 0o3770, 0o2770),
            ("others", 0o5703, 0o4703),
            ("plain", 0o777, 0o777),
            ("var/tmp/mine", 0o1755, 0o1755),
            ("var/tmp/f", 0o1666, 0o1666),
            ("var/tmp", 0o1777, 0o777),
            ("", 0o1777, 0o777),
        ];
        for (p, before, _) in modes {
            chmod(&root.join(p), before);
        }
        let mut ops = Fake {
            flags: HashMap::from([(ino(&root.join("var")), IMMUTABLE)]),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        // DIR's path is empty: "." is only how it is shown.
        let unstuck = ["", "grp", "others", "var/tmp"];
        assert_eq!(w.unstuck, unstuck.map(|p| p.as_bytes().to_vec()));
        for (p, _, after) in modes {
            assert_eq!(mode(&root.join(p)), after, "{p}");
        }
    }

    /// The mode that counts is the one after the flags are set.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_sticky_bit_is_looked_for_after_the_flags() {
        // autorewritten
        let (_t, root) = tree("unflag-mode", &["dir"], &[]);
        let dir = root.join("dir");
        let mut ops = Fake {
            flags: HashMap::from([(ino(&dir), IMMUTABLE)]),
            mode_after_set: Some(0o1770),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert_eq!(shown(&w.unstuck), ["dir"]);
        assert_eq!(mode(&dir), 0o770);
    }

    /// A tree deeper than `PATH_MAX` (`BackShot2`'s deep0) is walked whole:
    /// each entry opened by name in its directory's descriptor.
    #[test]
    fn walks_past_path_max() {
        // autorewritten
        let (_t, root) = tree("unflag-deep", &[], &[]);
        let name = "x".repeat(200);
        let within = |dir: &File, name: &str| {
            PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name)
        };
        let mut dir = File::open(&root).unwrap();
        for _ in 0..30 {
            let below = within(&dir, &name);
            fs::create_dir(&below).unwrap();
            dir = File::open(&below).unwrap();
        }
        let leaf = within(&dir, "leaf");
        fs::write(&leaf, b"x").unwrap();
        let leaf = ino(&leaf);
        drop(dir);
        let mut ops = Fake {
            flags: HashMap::from([(leaf, RESTRICTING)]),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        assert_eq!(w.seen, 32);
        let path = format!("{name}/").repeat(30) + "leaf";
        assert_eq!(cleared(&w), [(path, RESTRICTING)]);
        assert_eq!(ops.flags[&leaf], 0);
        // TempDir removes it as it is dropped: a remove_dir_all of a tree
        // past PATH_MAX, which std does by descriptors too.
    }

    /// An entry is looked at with one descriptor open for each directory above
    /// it and one for itself: more, and a deep tree would run out of them.
    #[cfg(target_os = "linux")]
    #[test]
    fn holds_one_descriptor_a_level() {
        // autorewritten
        let (_t, root) = tree("unflag-fds", &["a/b/c", "a/d"], &["a/b/c/f", "a/b/f"]);
        // As /proc names it, so that other tests' descriptors aren't counted.
        let root = fs::canonicalize(&root).unwrap();
        let most = std::cell::Cell::new(0);
        let mut ops = Fake {
            on_get: Some(Box::new(|_| {
                let open = fs::read_dir("/proc/self/fd")?
                    .flatten()
                    .filter(|fd| fs::read_link(fd.path()).is_ok_and(|to| to.starts_with(&root)))
                    .count();
                most.set(most.get().max(open));
                Ok(())
            })),
            ..Fake::default()
        };
        clear_tree(&root, &mut ops).unwrap();
        // DIR, a, b, c, f.
        assert_eq!(most.get(), 5);
    }

    /// What can't be cleared is an error naming it, and the rest is still
    /// done: a directory's sticky bit and what is in it, and what comes after.
    #[test]
    fn a_failure_is_reported_and_the_rest_done() {
        // autorewritten
        let files = ["a", "b", "dir/f", "unread/f"];
        let (_t, root) = tree("unflag-fail", &["dir", "unread"], &files);
        chmod(&root.join("dir"), 0o1777);
        chmod(&root.join("unread"), 0o1777);
        let at = |p: &str| ino(&root.join(p));
        let unread = at("unread");
        let mut ops = Fake {
            flags: HashMap::from([
                (at("a"), IMMUTABLE | EXTENTS),
                (at("b"), APPEND),
                (at("dir"), RESTRICTING),
                (at("dir/f"), APPEND),
                (at("unread/f"), IMMUTABLE),
            ]),
            refuse: vec![at("a"), at("dir")],
            on_get: Some(Box::new(move |ino| {
                if ino == unread {
                    return Err(io::Error::other("no answer"));
                }
                Ok(())
            })),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert_eq!(
            w.errors,
            [
                "a: its flags (i) not taken off: Operation not permitted (os error 1)",
                "dir: its flags (i a) not taken off: Operation not permitted (os error 1)",
                "unread: its flags not read: no answer"
            ]
        );
        assert_eq!(
            cleared(&w),
            [
                ("b".into(), APPEND),
                ("dir/f".into(), APPEND),
                ("unread/f".into(), IMMUTABLE)
            ]
        );
        assert_eq!(shown(&w.unstuck), ["dir", "unread"]);
        assert_eq!(w.seen, 7);
    }

    /// Entries that go, or turn into something else, between their directory's
    /// listing and their turn are errors, and what is there now is left alone,
    /// even one of btrfs's empty directories, and what a symlink leads to; the
    /// rest is still done.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_changes_under_the_walk_is_an_error() {
        // autorewritten
        let files = ["first", "gone", "to-dir", "to-fifo", "to-link", "z"];
        let (t, root) = tree("unflag-race", &["to-dirlink"], &files);
        let at = |p: &str| root.join(p);
        // What the links lead to, outside DIR and of the types listed there.
        let (kept, kept_dir) = (t.path().join("kept"), t.path().join("kept-dir"));
        fs::write(&kept, b"").unwrap();
        fs::create_dir(&kept_dir).unwrap();
        chmod(&kept_dir, 0o1777);
        chmod(&at("first"), 0o600);
        // What takes their places, made beside DIR.
        let (dir, fifo) = (t.path().join("dir"), t.path().join("fifo"));
        fs::create_dir(&dir).unwrap();
        chmod(&dir, 0o1777);
        let _writer = mkfifo(&fifo);
        chmod(&fifo, 0o600);
        let first = ino(&at("first"));
        let mut ops = Fake {
            flags: HashMap::from([
                (ino(&at("z")), APPEND),
                (ino(&kept), IMMUTABLE),
                (ino(&kept_dir), IMMUTABLE),
            ]),
            stubs: vec![ino(&dir)],
            on_get: Some(Box::new(|ino| {
                if ino == first {
                    fs::remove_file(at("gone"))?;
                    fs::remove_file(at("to-dir"))?;
                    fs::rename(&dir, at("to-dir"))?;
                    fs::rename(&fifo, at("to-fifo"))?;
                    fs::remove_file(at("to-link"))?;
                    symlink(&kept, at("to-link"))?;
                    fs::remove_dir(at("to-dirlink"))?;
                    symlink(&kept_dir, at("to-dirlink"))?;
                }
                Ok(())
            })),
            ..Fake::default()
        };
        let w = clear_tree(&root, &mut ops).unwrap();
        assert_eq!(
            w.errors,
            [
                "gone: not opened: No such file or directory (os error 2)",
                "to-dir: changed while it was walked (mode 41777)",
                "to-dirlink: changed while it was walked (mode 120777)",
                "to-fifo: changed while it was walked (mode 10600)",
                "to-link: changed while it was walked (mode 120777)"
            ]
        );
        assert_eq!(mode(&kept_dir), 0o1777);
        assert_eq!(mode(&at("to-dir")), 0o1777);
        assert_eq!(cleared(&w), [("z".into(), APPEND)]);
        // DIR, first, z.
        assert_eq!(w.seen, 3);
    }

    /// A file that a FIFO without a writer took the place of is an error at
    /// once: the walk doesn't wait for a writer.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_in_a_files_place_does_not_hold_the_walk() {
        use std::sync::mpsc;
        let (_t, root) = tree("unflag-fifo", &[], &["f"]);
        let f = root.join("f");
        let listed = fs::symlink_metadata(&f).unwrap().file_type();
        fs::remove_file(&f).unwrap();
        drop(mkfifo(&f));
        chmod(&f, 0o600);
        let (done, ended) = mpsc::channel();
        let (said, waited) = std::thread::scope(|s| {
            let visit = s.spawn(|| {
                let mut walk = Walk {
                    ops: &mut Fake::default(),
                    rel: b"f".to_vec(),
                    done: Walked::default(),
                };
                let said = walk.visit(&f, listed);
                let _ = done.send(());
                said
            });
            let waited = ended
                .recv_timeout(std::time::Duration::from_secs(10))
                .is_err();
            // The writer it waits for, so that the test ends.  (Open for both,
            // on Linux, waits for no one itself.)
            let mut both = File::options();
            both.read(true).write(true);
            let _writer = waited.then(|| both.open(&f).unwrap());
            (visit.join().unwrap(), waited)
        });
        assert_eq!(
            said,
            Err("changed while it was walked (mode 10600)".to_string())
        );
        assert!(!waited, "the open waited for a writer");
    }

    /// DIR itself is opened as its entries are: a symlink to a directory that
    /// took its place after `clear_tree` looked at it isn't followed.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_link_in_dirs_place_is_not_followed() {
        let (_t, root) = tree("unflag-dirlink", &["dir"], &[]);
        symlink("dir", root.join("link")).unwrap();
        let dir = fs::symlink_metadata(root.join("dir")).unwrap().file_type();
        assert!(open_listed(&root.join("dir"), dir).is_ok());
        assert_eq!(
            open_listed(&root.join("link"), dir).err().unwrap(),
            "changed while it was walked (mode 120777)"
        );
    }

    /// A directory, DIR too, that can't be read once it is open is an error,
    /// and the rest is still done.  Root may read it whatever its mode.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_directory_that_cannot_be_read_is_an_error() {
        // autorewritten
        let (_t, root) = tree("unflag-unread", &["shut"], &["z"]);
        for (name, seen) in [("shut", 3), ("", 1)] {
            let dir = root.join(name);
            let shut = ino(&dir);
            let readable = std::cell::Cell::new(false);
            let mut ops = Fake {
                on_get: Some(Box::new(|ino| {
                    if ino == shut {
                        chmod(&dir, 0);
                        readable.set(fs::read_dir(&dir).is_ok());
                    }
                    Ok(())
                })),
                ..Fake::default()
            };
            let w = clear_tree(&root, &mut ops);
            // So that TempDir can remove it.
            chmod(&dir, 0o700);
            let w = w.unwrap();
            if readable.get() {
                assert_eq!((w.seen, w.errors), (3, vec![]));
            } else {
                let error = "not read: Permission denied (os error 13)";
                let error = format!("{}: {error}", show(name.as_bytes()));
                assert_eq!((w.seen, w.errors), (seen, vec![error]));
            }
        }
    }

    /// A DIR that isn't there, isn't a directory (a symlink to one is not) or
    /// can't be opened is refused, by its whole path.
    #[test]
    fn a_dir_that_cannot_be_walked_is_refused() {
        // autorewritten
        let (_t, root) = tree("unflag-refused", &["dir", "shut"], &["file"]);
        symlink("dir", root.join("link")).unwrap();
        let refusal = |name: &str| clear_tree(&root.join(name), &mut Fake::default()).err();
        let refused = |name: &str, why: &str| Some(format!("{}: {why}", root.join(name).display()));
        let missing = "No such file or directory (os error 2)";
        assert_eq!(refusal("gone"), refused("gone", missing));
        assert_eq!(refusal("file"), refused("file", "not a directory"));
        assert_eq!(refusal("link"), refused("link", "not a directory"));
        chmod(&root.join("shut"), 0);
        let readable = fs::read_dir(root.join("shut")).is_ok();
        let shut = refusal("shut");
        // So that TempDir can remove it.
        chmod(&root.join("shut"), 0o700);
        // Root may open it whatever its mode.
        if !readable {
            let denied = "not opened: Permission denied (os error 13)";
            assert_eq!(shut, refused("shut", denied));
        }
    }

    /// The report has a line for each change, by its kind, and no errors.
    #[test]
    fn the_report_names_each_change() {
        // autorewritten
        let w = Walked {
            seen: 9,
            cleared: vec![(b"z\n".to_vec(), APPEND), (vec![], RESTRICTING)],
            unstuck: vec![vec![], b"t\xffp".to_vec()],
            removed: vec![b"var/lib/a\\b".to_vec()],
            errors: vec!["b: not opened".into()],
        };
        assert_eq!(
            w.report(),
            [
                "z\\x0a: its flags taken off: a",
                ".: its flags taken off: i a",
                ".: its sticky bit taken off",
                "t\\xffp: its sticky bit taken off",
                "var/lib/a\\x5cb: removed, the empty directory btrfs has in a snapshot where a subvolume is nested",
            ]
        );
    }

    #[test]
    fn names_are_shown_escaped() {
        assert_eq!(show(b""), ".");
        assert_eq!(show(b"a/b c"), "a/b c");
        assert_eq!(show(b"n\nl/\xff\\"), "n\\x0al/\\xff\\x5c");
        // The first and last printable, and their neighbours.
        assert_eq!(show(b"\x1f ~\x7f"), "\\x1f ~\\x7f");
    }

    /// The masks as linux/fs.h gives them, and their letters.
    #[test]
    fn flags_have_chattrs_letters() {
        // autorewritten
        assert_eq!((IMMUTABLE, APPEND, RESTRICTING), (0x10, 0x20, 0x30));
        for (flags, named) in [
            (!RESTRICTING, ""),
            (IMMUTABLE, "i"),
            (APPEND | EXTENTS, "a"),
            (u32::MAX, "i a"),
        ] {
            assert_eq!(letters(flags), named, "{flags:#x}");
        }
    }

    /// `FS_IOC_GETFLAGS` and `FS_IOC_SETFLAGS` as linux/fs.h gives them, for a
    /// long of 8 bytes and of 4; and as the libc's ioctl takes them, on musl
    /// as an int, the first of them negative.
    #[test]
    fn ioctl_numbers_are_linux_fs_h() {
        // autorewritten
        assert_eq!(ioc_f(2, 1, 8), 0x8008_6601);
        assert_eq!(ioc_f(1, 2, 8), 0x4008_6602);
        assert_eq!(ioc_f(2, 1, 4), 0x8004_6601);
        assert_eq!(ioc_f(1, 2, 4), 0x4004_6602);
        #[cfg(all(
            target_os = "linux",
            target_pointer_width = "64",
            any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )
        ))]
        assert_eq!(
            (sys::GETFLAGS, sys::SETFLAGS),
            (const { 0x8008_6601_u32 as sys::IoctlReq }, 0x4008_6602)
        );
    }

    /// An open file, and the kernel's flags it gets back as this is dropped,
    /// so that the `TempDir` can go however the test ends.
    #[cfg(target_os = "linux")]
    struct Restored<'a>(&'a File, u32);

    #[cfg(target_os = "linux")]
    impl Drop for Restored<'_> {
        fn drop(&mut self) {
            let _ = Kernel.set(self.0, self.1);
        }
    }

    /// The kernel's own flags, as root on a file system that keeps them (the
    /// test's TMPDIR: tmpfs since Linux 6.0, ext4, btrfs, xfs): an immutable
    /// file and an append-only directory refuse their removal, and the
    /// directory a new mode, until the walk has cleared them, and their other
    /// flags stay.  Skipped where it can't be set up, which with
    /// `BKO_HOLT_NEED_ROOT` set fails.
    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_flags_cleared_as_root() {
        // autorewritten
        use crate::skip::{NEED_ROOT, skip_unless};
        if crate::sys::euid() != 0 {
            skip_unless(NEED_ROOT, "not root");
            return;
        }
        let (_t, root) = tree("unflag-root", &["dir"], &["dir/f"]);
        chmod(&root.join("dir"), 0o1777);
        let file = File::open(root.join("dir/f")).unwrap();
        let dir = File::open(root.join("dir")).unwrap();
        let Ok(Some(file_had)) = Kernel.get(&file) else {
            skip_unless(NEED_ROOT, &format!("no inode flags in {}", root.display()));
            return;
        };
        let dir_had = Kernel.get(&dir).unwrap().unwrap();
        let _restored = [Restored(&file, file_had), Restored(&dir, dir_had)];
        if Kernel.set(&file, file_had | IMMUTABLE).is_err() {
            skip_unless(NEED_ROOT, &format!("+i refused in {}", root.display()));
            return;
        }
        Kernel.set(&dir, dir_had | APPEND).unwrap();
        assert!(fs::remove_file(root.join("dir/f")).is_err());

        // With flags the walk isn't told of, the sticky bit can't go.
        let w = clear_tree(&root, &mut Fake::default()).unwrap();
        assert_eq!(
            w.errors,
            ["dir: its sticky bit not taken off: Operation not permitted (os error 1)"]
        );
        assert!(w.unstuck.is_empty());

        let w = clear_tree(&root, &mut Kernel).unwrap();
        assert!(w.errors.is_empty(), "{:?}", w.errors);
        assert_eq!(
            cleared(&w),
            [("dir".into(), APPEND), ("dir/f".into(), IMMUTABLE)]
        );
        assert_eq!(shown(&w.unstuck), ["dir"]);
        assert_eq!(Kernel.get(&file).unwrap(), Some(file_had));
        assert_eq!(Kernel.get(&dir).unwrap(), Some(dir_had));
        fs::remove_file(root.join("dir/f")).unwrap();
    }

    /// The kernel's flags as anyone may use them.  What keeps none has None,
    /// whichever error says so: ENOTTY for a /proc file, EINVAL for
    /// /dev/urandom.  Any other error is one: a file opened with `O_PATH` has
    /// no ioctls (EBADF).  A new file in the test's TMPDIR has none that
    /// restrict, and where its owner may set "nodump" (chattr +d), it is read
    /// back.
    ///
    /// And what is left of the subcommand of the test's name, `clear_tree` as
    /// load calls it: a tree with nothing to clear is walked and left as it
    /// was, change times too.
    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_flags_read_and_the_subcommand() {
        // autorewritten
        const NODUMP: u32 = 0x40;
        for p in ["/proc/self/status", "/dev/urandom"] {
            assert_eq!(Kernel.get(&File::open(p).unwrap()).unwrap(), None, "{p}");
        }
        let (_t, root) = tree("unflag-read", &["sub"], &["sub/f"]);
        let path = root.join("sub/f");
        // Not on musl: the libc crate's O_ACCMODE has O_PATH in it there, and
        // std takes that out of custom_flags.
        #[cfg(not(target_env = "musl"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            const O_PATH: i32 = 0x20_0000;
            let mut o_path = File::options();
            let o_path = o_path.read(true).custom_flags(O_PATH).open(&path).unwrap();
            let ebadf = Some(9);
            assert_eq!(Kernel.get(&o_path).unwrap_err().raw_os_error(), ebadf);
            assert_eq!(Kernel.set(&o_path, 0).unwrap_err().raw_os_error(), ebadf);
        }

        let file = File::open(&path).unwrap();
        let had = Kernel.get(&file).unwrap().unwrap_or(0);
        assert_eq!(had & RESTRICTING, 0, "{had:#x}");
        if Kernel.set(&file, had | NODUMP).is_ok() {
            assert_eq!(Kernel.get(&file).unwrap(), Some(had | NODUMP));
        }

        let changed = || {
            ["", "sub", "sub/f"].map(|p| {
                let m = fs::metadata(root.join(p)).unwrap();
                (m.ctime(), m.ctime_nsec())
            })
        };
        let before = changed();
        let w = clear_tree(&root, &mut Kernel).unwrap();
        assert_eq!((w.seen, w.report(), w.errors), (3, vec![], vec![]));
        assert_eq!(changed(), before);
    }
}
