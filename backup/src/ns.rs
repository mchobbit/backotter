//! The tool's own mount namespace (docs/design/bko-backup.md, decision 6;
//! stick-config.md sub-steps 1 and 2): entered first, `/` made rprivate
//! and checked, and a tmpfs (mode 0700) at `/run/bko-backup` once the
//! nearest of it and its parents that is there is checked to be in RAM.
//! Everything the tool mounts (the target, D, the snapshots, the tree T)
//! goes under it, so the system sees none of it and a tmpfs never hides an
//! earlier mount; it all goes when the process ends.

use bko_holt::mounts::Mount;
use std::path::{Path, PathBuf};

pub const RUN_DIR: &str = "/run/bko-backup";

/// The namespace entered: its id (`mnt:[N]`), the caller's and init's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    pub id: String,
    pub caller: String,
    pub init: String,
    pub run_dir: PathBuf,
}

/// This thread's own mount table: /proc/self is the thread-group leader's.
#[cfg(target_os = "linux")]
const MOUNTINFO: &str = "/proc/thread-self/mountinfo";

/// Enters a private mount namespace and mounts the tool's tmpfs at
/// `RUN_DIR`.  Call it once, while the process has one thread: unshare
/// moves only the calling thread (it quietly copies a shared `fs_struct` for
/// `CLONE_NEWNS`), so any other thread would stay in the system's
/// namespace and its mounts would reach the system.  It refuses when the
/// process has more than one thread.
///
/// # Errors
///
/// Why: the run then stops (exit 1) before it has mounted anything the
/// system could see.
#[cfg(target_os = "linux")]
pub fn enter() -> Result<Namespace, String> {
    // autorewritten
    // This thread's own, as MOUNTINFO is.
    const NS: &str = "/proc/thread-self/ns/mnt";
    one_thread()?;
    let caller = ns_id(NS)?;
    let init = ns_id("/proc/1/ns/mnt")?;
    sys::unshare_mounts().map_err(|e| format!("no mount namespace of its own: {e}"))?;
    let id = ns_id(NS)?;
    if id == caller || id == init {
        return Err(format!(
            "still in the caller's or init's mount namespace ({id}) after unshare"
        ));
    }
    let mounts = make_private()?;
    // Nothing mounted from here on shows anywhere else.
    mount_run_dir(&mounts)?;
    Ok(Namespace {
        id,
        caller,
        init,
        run_dir: PathBuf::from(RUN_DIR),
    })
}

/// There is none off Linux.
///
/// # Errors
///
/// Always.
#[cfg(not(target_os = "linux"))]
pub fn enter() -> Result<Namespace, String> {
    Err("a private mount namespace is Linux's alone".into())
}

/// Refuses a process of more than one thread (`enter` says why).
#[cfg(target_os = "linux")]
fn one_thread() -> Result<(), String> {
    match thread_count(&read("/proc/self/status")?) {
        Some(1) => Ok(()),
        Some(n) => Err(format!(
            "{n} threads: only the one that unshares would leave the system's mount namespace"
        )),
        None => Err("/proc/self/status: no Threads: line".into()),
    }
}

/// Cuts every mount off from the namespace this one was copied from, checks
/// that none is still shared, and returns them.
#[cfg(target_os = "linux")]
fn make_private() -> Result<Vec<Mount>, String> {
    // autorewritten
    sys::mount(None, "/", None, sys::MS_REC | sys::MS_PRIVATE, None)
        .map_err(|e| format!("/ can't be made private: {e}"))?;
    let info = read(MOUNTINFO)?;
    let shared = propagated(&info);
    if !shared.is_empty() {
        return Err(format!(
            "mounts still shared with the system after / was made private: {}",
            shared.join(", ")
        ));
    }
    Ok(bko_holt::mounts::parse_mountinfo(&info))
}

/// Mounts the tool's tmpfs at `RUN_DIR` and checks it.  The place must be in
/// RAM already by MOUNTS, the table before it: so no directory made for the
/// mount point reaches a disk either.
#[cfg(target_os = "linux")]
fn mount_run_dir(mounts: &[Mount]) -> Result<(), String> {
    // autorewritten
    let run_dir = Path::new(RUN_DIR);
    let (have, missing) = nearest_existing(run_dir)?;
    in_ram(mounts, &have)?;
    // Its parents first: they are after it in MISSING.
    for d in missing.iter().rev() {
        make_dir(d)?;
    }
    // (Not noexec: the checked bko-holt and rustic-bko run from here,
    // program.rs.)
    sys::mount(
        Some("bko-backup"),
        RUN_DIR,
        Some("tmpfs"),
        sys::MS_NOSUID | sys::MS_NODEV,
        Some("mode=0700"),
    )
    .map_err(|e| format!("can't mount a tmpfs at {RUN_DIR}: {e}"))?;
    let after = bko_holt::mounts::parse_mountinfo(&read(MOUNTINFO)?);
    match mount_at(&after, run_dir) {
        Some(m) if m.target == RUN_DIR && m.fstype == "tmpfs" => mode_700(run_dir),
        _ => Err(format!("{RUN_DIR} isn't the tmpfs just mounted there")),
    }
}

/// FROM bind-mounted at TO (in this process's namespace: call `enter`
/// first), then remounted nosuid, nodev, noexec: no device node or
/// set-user-ID file under it acts.
///
/// # Errors
///
/// mount(2)'s, or TO isn't UTF-8.
#[cfg(target_os = "linux")]
pub fn bind(from: &str, to: &Path) -> std::io::Result<()> {
    use sys::{MS_BIND, MS_NODEV, MS_NOEXEC, MS_NOSUID, MS_REMOUNT};
    let to = to
        .to_str()
        .ok_or_else(|| std::io::Error::other("not UTF-8"))?;
    // Two calls: a new bind mount takes its source's flags and ignores these.
    sys::mount(Some(from), to, None, MS_BIND, None)?;
    let restrict = MS_REMOUNT | MS_BIND | MS_NOSUID | MS_NODEV | MS_NOEXEC;
    sys::mount(None, to, None, restrict, None)
}

/// `read_lossy`, its error naming the file.
#[cfg(target_os = "linux")]
fn read(p: &str) -> Result<String, String> {
    read_lossy(p).map_err(|e| format!("{p}: {e}"))
}

/// The mount namespace /proc/PID/ns/mnt names (`mnt:[N]`).
#[cfg(target_os = "linux")]
fn ns_id(link: &str) -> Result<String, String> {
    let target = std::fs::read_link(link).map_err(|e| format!("{link}: {e}"))?;
    let id = target.to_string_lossy().into_owned();
    if id.starts_with("mnt:[") {
        Ok(id)
    } else {
        Err(format!("{link} is {id:?}, not a mount namespace"))
    }
}

/// The new directory D, mode 0700 exactly: mkdir(2)'s mode loses what the
/// umask takes and gains a parent's set-group-ID bit, so it is set again.
#[cfg(target_os = "linux")]
fn make_dir(d: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(d)
        .and_then(|()| std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)))
        .map_err(|e| format!("can't make {}: {e}", d.display()))
}

/// D is a directory (not a link to one) of mode 0700 exactly.
#[cfg(target_os = "linux")]
fn mode_700(d: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(d).map_err(|e| format!("{}: {e}", d.display()))?;
    if m.is_dir() && m.mode() & 0o7777 == 0o700 {
        Ok(())
    } else {
        Err(format!("{} isn't a directory of mode 0700", d.display()))
    }
}

/// The text of P (a mount table, fstab) as bko-holt reads it (`Sys::read`):
/// a byte that isn't UTF-8, which a mount point's name or a comment can
/// hold, is U+FFFD (`tree::exact` tells a path with one).
///
/// # Errors
///
/// read(2)'s.
pub fn read_lossy(p: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The `Threads:` count in STATUS (/proc/self/status).
pub fn thread_count(status: &str) -> Option<u32> {
    let count = status.lines().find_map(|l| l.strip_prefix("Threads:"))?;
    count.trim().parse().ok()
}

/// The mount points in INFO (/proc/self/mountinfo) still shared with, or
/// receiving from, another namespace (`shared:N`, `master:N`).
pub fn propagated(info: &str) -> Vec<String> {
    // autorewritten
    let mount_point_if_propagated = |line: &str| {
        let f: Vec<&str> = line.split(' ').collect();
        // ID, parent, device, root, mount point and options, then the
        // optional fields, however many, up to a lone `-` (one before them
        // makes no range, and so no mount).
        let end = f.iter().position(|x| *x == "-")?;
        f.get(6..end)?
            .iter()
            .any(|o| o.starts_with("shared:") || o.starts_with("master:"))
            .then(|| bko_holt::mounts::unescape(f[4]))
    };
    info.lines().filter_map(mount_point_if_propagated).collect()
}

/// The mount PATH is on: the one with the longest mount point that is PATH
/// or a parent of it, the last mounted when several are stacked there.  (A
/// later mount on a parent, which hides a longer one, isn't looked for.)
pub fn mount_at<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    let p = path.to_str()?;
    let holds_path =
        |t: &str| t == "/" || p == t || p.strip_prefix(t).is_some_and(|r| r.starts_with('/'));
    mounts
        .iter()
        .filter(|m| holds_path(&m.target))
        // Of equals it takes the last, the top of a stack.
        .max_by_key(|m| m.target.len())
}

/// PATH's mount is in RAM (tmpfs or ramfs).
///
/// # Errors
///
/// It isn't, or no mount holds it.
pub fn in_ram(mounts: &[Mount], path: &Path) -> Result<(), String> {
    // autoreviewed: original kept
    match mount_at(mounts, path) {
        Some(m) if m.fstype == "tmpfs" || m.fstype == "ramfs" => Ok(()),
        Some(m) => Err(format!(
            "{} is on {} ({}), not in RAM: the tool's files there would reach a disk",
            path.display(),
            m.target,
            m.fstype
        )),
        None => Err(format!("no mount holds {}", path.display())),
    }
}

/// The nearest of PATH and its parents that is there (a directory, not a
/// link), and the missing ones below it, PATH first.
///
/// # Errors
///
/// The nearest one there isn't a directory, one can't be looked up, or (of a
/// relative PATH) none is there.
pub fn nearest_existing(path: &Path) -> Result<(PathBuf, Vec<PathBuf>), String> {
    // autoreviewed: original kept
    let mut missing = Vec::new();
    for a in path.ancestors() {
        match std::fs::symlink_metadata(a) {
            Ok(m) if m.is_dir() => return Ok((a.to_path_buf(), missing)),
            Ok(_) => return Err(format!("{} isn't a directory", a.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(a.to_path_buf()),
            Err(e) => return Err(format!("{}: {e}", a.display())),
        }
    }
    Err(format!("none of {} is there", path.display()))
}

/// mount(2), umount2(2), unshare(2), and btrfs's subvolume ioctls (delete,
/// snapshot, its ID, the file system's UUID, the read-only flag).
#[cfg(target_os = "linux")]
pub(crate) mod sys {
    use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
    use std::io::Error;

    pub(crate) const MS_RDONLY: c_ulong = 1;
    pub(crate) const MS_NOSUID: c_ulong = 2;
    pub(crate) const MS_NODEV: c_ulong = 4;
    pub(crate) const MS_NOEXEC: c_ulong = 8;
    pub(crate) const MS_REMOUNT: c_ulong = 32;
    pub(crate) const MS_NOATIME: c_ulong = 1024;
    pub(crate) const MS_BIND: c_ulong = 4096;
    pub(crate) const MS_REC: c_ulong = 16384;
    pub(crate) const MS_PRIVATE: c_ulong = 1 << 18;
    /// umount2's lazy detach: the mount and every mount under it.
    pub(crate) const MNT_DETACH: c_int = 2;
    const CLONE_NEWNS: c_int = 0x0002_0000;

    // SAFETY: unshare(2), mount(2), umount2(2) and ioctl(2) have these
    // signatures in every Linux libc (musl's ioctl has an int request, of
    // which it takes the same 32 bits).  unshare takes one int and no
    // pointer, so it is safe to call.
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
        #[link_name = "umount2"]
        fn umount2_2(target: *const c_char, flags: c_int) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    /// What a system call that returned RC came to: 0 is success, anything
    /// else errno's error.  Call it straight after, before errno can change.
    fn done(rc: c_int) -> Result<(), Error> {
        if rc == 0 {
            Ok(())
        } else {
            Err(Error::last_os_error())
        }
    }

    /// S as C has it: an error if there is a NUL in it.
    fn c_string(s: &str) -> Result<CString, Error> {
        CString::new(s).map_err(Error::other)
    }

    /// This thread (the process's only one) in a copy of its mount
    /// namespace.
    pub(crate) fn unshare_mounts() -> Result<(), Error> {
        done(unshare(CLONE_NEWNS))
    }

    pub(crate) fn mount(
        source: Option<&str>,
        target: &str,
        fstype: Option<&str>,
        flags: c_ulong,
        data: Option<&str>,
    ) -> Result<(), Error> {
        // autorewritten
        let source = source.map(c_string).transpose()?;
        let target = c_string(target)?;
        let fstype = fstype.map(c_string).transpose()?;
        let data = data.map(c_string).transpose()?;
        let or_null = |s: &Option<CString>| s.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
        // SAFETY: each pointer is null, which mount(2) takes for a source,
        // type or data it doesn't need, or a NUL-terminated string that
        // lives to the end of this function.
        done(unsafe {
            mount_2(
                or_null(&source),
                target.as_ptr(),
                or_null(&fstype),
                flags,
                or_null(&data).cast(),
            )
        })
    }

    pub(crate) fn umount2(target: &str, flags: c_int) -> Result<(), Error> {
        let target = c_string(target)?;
        // SAFETY: a NUL-terminated string that lives to the end of this
        // function.
        done(unsafe { umount2_2(target.as_ptr(), flags) })
    }

    /// `struct btrfs_ioctl_vol_args`, 4096 bytes.
    #[repr(C)]
    struct VolArgs {
        fd: i64,
        name: [u8; 4088],
    }

    /// `struct btrfs_ioctl_vol_args_v2`, 4096 bytes.
    #[repr(C)]
    struct VolArgsV2 {
        fd: i64,
        transid: u64,
        flags: u64,
        unused: [u64; 4],
        name: [u8; 4040],
    }

    /// `struct btrfs_ioctl_ino_lookup_args`, 4096 bytes.
    #[repr(C)]
    struct InoLookup {
        treeid: u64,
        objectid: u64,
        name: [u8; 4080],
    }

    /// `struct btrfs_ioctl_fs_info_args`, 1024 bytes.
    #[repr(C)]
    struct FsInfo {
        max_id: u64,
        num_devices: u64,
        fsid: [u8; 16],
        rest: [u8; 992],
    }

    /// `_IOC(DIR, 0x94, NR, ARG)`, btrfs's request NR.  The size of ARG is
    /// part of it.
    const fn request<Arg>(dir: c_ulong, nr: c_ulong) -> c_ulong {
        dir << 30 | (size_of::<Arg>() as c_ulong) << 16 | 0x94 << 8 | nr
    }
    /// By its name the kernel reads ARG (`_IOW`), writes it (`_IOR`), or both.
    const IOW: c_ulong = 1;
    const IOR: c_ulong = 2;
    const IOWR: c_ulong = IOW | IOR;

    const BTRFS_IOC_SNAP_DESTROY: c_ulong = request::<VolArgs>(IOW, 15);
    const BTRFS_IOC_INO_LOOKUP: c_ulong = request::<InoLookup>(IOWR, 18);
    const BTRFS_IOC_SNAP_CREATE_V2: c_ulong = request::<VolArgsV2>(IOW, 23);
    const BTRFS_IOC_SUBVOL_GETFLAGS: c_ulong = request::<u64>(IOR, 25);
    const BTRFS_IOC_SUBVOL_SETFLAGS: c_ulong = request::<u64>(IOW, 26);
    const BTRFS_IOC_FS_INFO: c_ulong = request::<FsInfo>(IOR, 31);

    // Their values on x86 and Arm: a struct of another size than the kernel's
    // makes another number, and that doesn't build.
    const _: () = assert!(BTRFS_IOC_SNAP_DESTROY == 0x5000_940f);
    const _: () = assert!(BTRFS_IOC_INO_LOOKUP == 0xd000_9412);
    const _: () = assert!(BTRFS_IOC_SNAP_CREATE_V2 == 0x5000_9417);
    const _: () = assert!(BTRFS_IOC_SUBVOL_GETFLAGS == 0x8008_9419);
    const _: () = assert!(BTRFS_IOC_SUBVOL_SETFLAGS == 0x4008_941a);
    const _: () = assert!(BTRFS_IOC_FS_INFO == 0x8400_941f);

    const BTRFS_SUBVOL_RDONLY: u64 = 1 << 1;
    /// `BTRFS_FIRST_FREE_OBJECTID`: a subvolume's root directory's inode.
    pub(crate) const BTRFS_SUBVOL_ROOT_INO: u64 = 256;

    /// NAME as a struct's name field of N bytes, NULs after it (at least one).
    /// It must be a name in a directory, never a path.
    fn name_field<const N: usize>(name: &str) -> Result<[u8; N], Error> {
        let b = name.as_bytes();
        if b.is_empty() || b.len() >= N || b.contains(&0) || b.contains(&b'/') {
            return Err(Error::other(format!("{name:?}: not a name in a directory")));
        }
        let mut field = [0; N];
        field[..b.len()].copy_from_slice(b);
        Ok(field)
    }

    /// Deletes the btrfs subvolume NAME in the directory held by PARENT
    /// (a name in it, never a path: nothing on the way is followed), as
    /// `btrfs subvolume delete` does once it has found its parent.
    pub(crate) fn snap_destroy(parent: c_int, name: &str) -> Result<(), Error> {
        let mut args = VolArgs {
            fd: 0,
            name: name_field(name)?,
        };
        // SAFETY: the request takes a pointer to a btrfs_ioctl_vol_args,
        // which ARGS is, its name NUL-terminated, alive to the end of this
        // function.
        done(unsafe { ioctl(parent, BTRFS_IOC_SNAP_DESTROY, &raw mut args) })
    }

    /// A snapshot of the subvolume whose root directory SOURCE holds, made
    /// as NAME in the directory DEST holds (a name in it, never a path),
    /// read-only when READONLY: `btrfs subvolume snapshot [-r]`.
    pub(crate) fn snap_create(
        dest: c_int,
        name: &str,
        source: c_int,
        readonly: bool,
    ) -> Result<(), Error> {
        // autorewritten
        let mut args = VolArgsV2 {
            fd: i64::from(source),
            transid: 0,
            flags: if readonly { BTRFS_SUBVOL_RDONLY } else { 0 },
            unused: [0; 4],
            name: name_field(name)?,
        };
        // SAFETY: the request takes a pointer to a btrfs_ioctl_vol_args_v2,
        // which ARGS is, its name NUL-terminated, alive to the end of this
        // function.
        done(unsafe { ioctl(dest, BTRFS_IOC_SNAP_CREATE_V2, &raw mut args) })
    }

    /// The ID of the subvolume the inode FD holds is in (`btrfs inspect
    /// rootid`).
    pub(crate) fn subvol_id(fd: c_int) -> Result<u64, Error> {
        // autorewritten
        // Tree 0 asks for the one FD is in; the kernel fills it in.
        let mut args = InoLookup {
            treeid: 0,
            objectid: BTRFS_SUBVOL_ROOT_INO,
            name: [0; 4080],
        };
        // SAFETY: the request takes a pointer to a
        // btrfs_ioctl_ino_lookup_args, which ARGS is, alive to the end of
        // this function; whatever bytes the kernel writes make a valid one.
        done(unsafe { ioctl(fd, BTRFS_IOC_INO_LOOKUP, &raw mut args) })?;
        Ok(args.treeid)
    }

    /// The btrfs file system's UUID (its fsid) that FD is on, as text.
    pub(crate) fn fs_uuid(fd: c_int) -> Result<String, Error> {
        // autorewritten
        let mut info = FsInfo {
            max_id: 0,
            num_devices: 0,
            fsid: [0; 16],
            rest: [0; 992],
        };
        // SAFETY: the request takes a pointer to a btrfs_ioctl_fs_info_args,
        // which INFO is, alive to the end of this function; whatever bytes
        // the kernel writes make a valid one.
        done(unsafe { ioctl(fd, BTRFS_IOC_FS_INFO, &raw mut info) })?;
        let h = format!("{:032x}", u128::from_be_bytes(info.fsid));
        Ok(format!(
            "{}-{}-{}-{}-{}",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        ))
    }

    /// The subvolume whose root directory FD holds made read-only (`btrfs
    /// property set ro true`).
    pub(crate) fn set_readonly(fd: c_int) -> Result<(), Error> {
        let mut flags: u64 = 0;
        // SAFETY: the request takes a pointer to a u64, alive to the end of
        // this function.
        done(unsafe { ioctl(fd, BTRFS_IOC_SUBVOL_GETFLAGS, &raw mut flags) })?;
        flags |= BTRFS_SUBVOL_RDONLY;
        // SAFETY: as above.
        done(unsafe { ioctl(fd, BTRFS_IOC_SUBVOL_SETFLAGS, &raw const flags) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;

    fn mount(target: &str, fstype: &str) -> Mount {
        Mount {
            target: target.into(),
            fstype: fstype.into(),
            ..Mount::default()
        }
    }

    #[test]
    fn threads_counted() {
        for (status, want) in [
            ("Name:\tx\nThreads:\t1\nSigQ:\t0/1\n", Some(1)),
            ("Threads: \t 32 \r\n", Some(32)),
            ("Threads:\t4294967295\n", Some(u32::MAX)),
            ("Threads:\t4294967296\n", None),
            ("", None),
            // Only at a line's start, whatever the process is called.
            ("Name:\tThreads:\t1\nThreads:\t2\n", Some(2)),
            // The first such line decides.
            ("Threads:\t5\nThreads:\t1\n", Some(5)),
            ("Threads:\tx\nThreads:\t1\n", None),
        ] {
            assert_eq!(thread_count(status), want, "{status:?}");
        }
    }

    #[test]
    fn propagated_mounts_named_in_order() {
        let info = "\
22 1 0:21 / /proc rw,relatime shared:12 - proc proc rw
25 1 0:23 / /run rw,nosuid shared:5 - tmpfs tmpfs rw,mode=755
1 0 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
40 1 259:1 / /boot/efi rw master:3 - vfat /dev/nvme0n1p1 rw
41 25 0:40 / /run/user/1000 rw - tmpfs tmpfs rw,mode=700
42 1 0:41 / /run\\040away\\134 rw shared:9 - ext4 /dev/sdb1 rw
43 25 0:42 / /run rw shared:7 master:5 - ext4 /dev/sdc1 rw
44 1 0:43 / /last rw new_option master:2 propagate_from:1 - ext4 /dev/sdd1 rw
";
        assert_eq!(
            propagated(info).join(","),
            "/proc,/run,/,/boot/efi,/run away\\,/run,/last"
        );
    }

    #[test]
    fn private_mounts_and_broken_lines_not_named() {
        for line in [
            "",
            "1 0 8:1 / /a rw - ext4 /dev/sda1 rw",
            "1 0 8:1 / /a rw propagate_from:2 - ext4 /dev/sda1 rw",
            "1 0 8:1 / /a rw shared - ext4 /dev/sda1 rw",
            "1 0 8:1 / /a rw unshared:1 - ext4 /dev/sda1 rw",
            // Not among the optional fields.
            "1 0 8:1 shared:1 /a shared:2 - ext4 shared:3 master:4",
            // The `-` missing or too early.
            "1 0 8:1 / /a rw shared:1 ext4 /dev/sda1 rw",
            "1 0 8:1 / /a - shared:1 - ext4 /dev/sda1 rw",
            "- 0 8:1 / /a rw shared:1 - ext4 /dev/sda1 rw",
        ] {
            // Whatever a line is, the next one counts.
            let info = format!("{line}\n2 1 8:2 / /b rw shared:1 - xfs /dev/sdb1 rw\n");
            assert_eq!(propagated(&info), ["/b"], "{line:?}");
        }
    }

    #[test]
    fn longest_mount_point_wins_then_the_last() {
        let mounts = [
            mount("/run/user/1000", "tmpfs"),
            mount("/run", "tmpfs"),
            mount("/", "ext4"),
            mount("/run", "btrfs"),
        ];
        for (path, want) in [
            ("/", 2),
            ("/run", 3),
            ("/run/bko-backup", 3),
            ("/run/user/1000", 0),
            ("/run/user/1000/x", 0),
            // Names that only share a prefix.
            ("/run/user/10001", 3),
            ("/runaway", 2),
            ("/ru", 2),
        ] {
            let m = mount_at(&mounts, Path::new(path)).unwrap();
            assert!(std::ptr::eq(m, &raw const mounts[want]), "{path}: {m:?}");
        }
        for path in ["/", "/ru", "/runaway", "/x/run", "run"] {
            assert_eq!(mount_at(&mounts[..2], Path::new(path)), None, "{path}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let latin1 = Path::new(std::ffi::OsStr::from_bytes(b"/caf\xe9"));
            assert_eq!(mount_at(&mounts, latin1), None);
        }
    }

    #[test]
    fn only_tmpfs_and_ramfs_are_in_ram() {
        let path = Path::new("/run/bko-backup");
        for fstype in ["tmpfs", "ramfs"] {
            let mounts = [mount("/", "ext4"), mount("/run", fstype)];
            assert_eq!(in_ram(&mounts, path), Ok(()));
        }
        for fstype in ["ext4", "devtmpfs", "tmpfs2", ""] {
            let mounts = [mount("/", "tmpfs"), mount("/run", fstype)];
            let want = format!(
                "/run/bko-backup is on /run ({fstype}), not in RAM: \
                 the tool's files there would reach a disk"
            );
            assert_eq!(in_ram(&mounts, path), Err(want));
        }
        let want = Err("no mount holds /run/bko-backup".into());
        assert_eq!(in_ram(&[mount("/tmp", "tmpfs")], path), want);
    }

    #[test]
    fn read_whatever_its_bytes() {
        let t = TempDir::new("bkob-lossy");
        let p = t.path().join("mountinfo");
        std::fs::write(&p, b"/mnt/caf\xe9 rw\r\n\0\xff\xfe").unwrap();
        let want = "/mnt/caf\u{fffd} rw\r\n\0\u{fffd}\u{fffd}";
        assert_eq!(read_lossy(&p).unwrap(), want);
        let e = read_lossy(t.path().join("none")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn nearest_directory_and_what_is_missing() {
        let t = TempDir::new("bkob-ns");
        let d = t.path();
        assert_eq!(nearest_existing(d), Ok((d.into(), vec![])));
        let missing = ["a/b/c", "a/b", "a"].map(|p| d.join(p)).to_vec();
        assert_eq!(nearest_existing(&d.join("a/b/c")), Ok((d.into(), missing)));
        let want = Err("none of bkob-none/x is there".into());
        assert_eq!(nearest_existing(Path::new("bkob-none/x")), want);
    }

    #[test]
    fn no_file_or_link_on_the_way() {
        let t = TempDir::new("bkob-ns-way");
        let at = |name: &str| t.path().join(name);
        std::fs::write(at("file"), "").unwrap();
        std::os::unix::fs::symlink(t.path(), at("link")).unwrap();
        std::os::unix::fs::symlink("none", at("dangling")).unwrap();
        for (path, culprit) in [
            ("file", "file"),
            ("link", "link"),
            ("link/x/y", "link"),
            ("dangling/x", "dangling"),
        ] {
            let want = format!("{} isn't a directory", at(culprit).display());
            assert_eq!(nearest_existing(&at(path)), Err(want), "{path}");
        }
        // Any error but "not there" ends the search at once.
        let below = at("file/x/y");
        let want = format!("{}: Not a directory (os error 20)", below.display());
        assert_eq!(nearest_existing(&below), Err(want));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn linux_only() {
        let want = "a private mount namespace is Linux's alone";
        assert_eq!(enter(), Err(want.into()));
    }

    /// None of these may change a mount, whoever runs them: each call that
    /// could is refused before the kernel, or by it for a path that isn't
    /// there.
    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;
        use std::ffi::{OsStr, c_int};
        use std::io::{Error, ErrorKind};
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{PermissionsExt, symlink};

        const EPERM: i32 = 1;
        const ENOENT: i32 = 2;
        const EBADF: i32 = 9;
        const ENOTDIR: i32 = 20;
        const EINVAL: i32 = 22;
        const ENOTTY: i32 = 25;

        fn chmod(p: &Path, mode: u32) {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        }

        fn errno<T: std::fmt::Debug>(r: Result<T, Error>) -> i32 {
            r.unwrap_err().raw_os_error().unwrap()
        }

        /// R failed before any system call, for the reason WHY.
        fn assert_refused(r: Result<(), Error>, why: &str) {
            let e = r.unwrap_err();
            assert_eq!((e.kind(), &*e.to_string()), (ErrorKind::Other, why));
        }

        fn assert_nul(r: Result<(), Error>, at: usize) {
            let why = format!("nul byte found in provided data at position: {at}");
            assert_refused(r, &why);
        }

        #[test]
        fn a_second_thread_refused() {
            std::thread::scope(|s| {
                // It is there until `stay` goes, however the harness runs this.
                let (stay, wait) = std::sync::mpsc::channel::<()>();
                s.spawn(move || wait.recv());
                let e = enter().unwrap_err();
                drop(stay);
                let (n, why) = e.split_once(' ').unwrap();
                assert!(n.parse::<u32>().unwrap() >= 2, "{e}");
                let want = "only the one that unshares would leave the system's mount namespace";
                assert_eq!(why.strip_prefix("threads: "), Some(want));
            });
        }

        #[test]
        fn read_names_the_file() {
            let t = TempDir::new("bkob-read");
            let p = t.path().join("f").display().to_string();
            let want = format!("{p}: No such file or directory (os error 2)");
            assert_eq!(read(&p), Err(want));
            std::fs::write(&p, "a\n").unwrap();
            assert_eq!(read(&p), Ok("a\n".into()));
        }

        #[test]
        fn namespace_named_by_its_link() {
            let t = TempDir::new("bkob-ns-id");
            let link = t.path().join("link").display().to_string();
            for (target, shown) in [
                (&b"net:[4026531840]"[..], r#""net:[4026531840]""#),
                (b"/mnt:[1]", r#""/mnt:[1]""#),
                (b"caf\xe9\"", "\"caf\u{fffd}\\\"\""),
            ] {
                symlink(OsStr::from_bytes(target), &link).unwrap();
                let want = format!("{link} is {shown}, not a mount namespace");
                assert_eq!(ns_id(&link), Err(want));
                std::fs::remove_file(&link).unwrap();
            }
            symlink("mnt:[4026531841]", &link).unwrap();
            assert_eq!(ns_id(&link), Ok("mnt:[4026531841]".into()));
            let dir = t.path().display().to_string();
            let want = format!("{dir}: Invalid argument (os error 22)");
            assert_eq!(ns_id(&dir), Err(want));
        }

        #[test]
        fn directory_made_0700() {
            let t = TempDir::new("bkob-make");
            // Its set-group-ID bit goes to a directory made in it.
            chmod(t.path(), 0o2755);
            let d = t.path().join("d");
            make_dir(&d).unwrap();
            assert_eq!(mode_700(&d), Ok(()));
            chmod(&d, 0o755);
            let want = format!("can't make {}: File exists (os error 17)", d.display());
            assert_eq!(make_dir(&d), Err(want));
            assert!(mode_700(&d).is_err(), "one already there was changed");
        }

        #[test]
        fn only_a_directory_of_mode_0700_will_do() {
            let t = TempDir::new("bkob-mode");
            let [d, file, link] = ["d", "file", "link"].map(|n| t.path().join(n));
            let want = format!("{}: No such file or directory (os error 2)", d.display());
            assert_eq!(mode_700(&d), Err(want));
            std::fs::create_dir(&d).unwrap();
            std::fs::write(&file, "").unwrap();
            symlink(&d, &link).unwrap();
            let refused = |p: &Path| {
                let want = format!("{} isn't a directory of mode 0700", p.display());
                assert_eq!(mode_700(p), Err(want));
            };
            for mode in [0o755, 0o710, 0o701, 0o600, 0o1700, 0o2700, 0o4700] {
                chmod(&d, mode);
                refused(&d);
            }
            chmod(&d, 0o700);
            assert_eq!(mode_700(&d), Ok(()));
            chmod(&file, 0o700);
            refused(&file);
            refused(&link);
        }

        #[test]
        fn first_string_with_a_nul_reported() {
            let mount = |source, target, fstype, data| {
                sys::mount(Some(source), target, Some(fstype), 0, Some(data))
            };
            assert_nul(mount("\0", "/\0", "ab\0", "abc\0"), 0);
            assert_nul(mount("s", "/\0", "ab\0", "abc\0"), 1);
            assert_nul(mount("s", "", "ab\0", "abc\0"), 2);
            assert_nul(mount("s", "", "t", "abc\0"), 3);
            assert_nul(sys::umount2("/none\0", 0), 5);
        }

        #[test]
        fn mount_errors_are_the_kernels() {
            let t = TempDir::new("bkob-mount");
            std::fs::write(t.path().join("file"), "").unwrap();
            let [none, below] = ["none", "file/x"].map(|n| t.path().join(n).display().to_string());
            let mount =
                |target: &str, source, fstype| errno(sys::mount(source, target, fstype, 0, None));
            assert_eq!(mount(&none, None, None), ENOENT);
            assert_eq!(mount(&below, None, None), ENOTDIR);
            // It takes the source and the type before it looks for the target,
            // each a page long at most (64 KiB on some Arm kernels).
            let long = "x".repeat(70_000);
            assert_eq!(mount(&none, Some(&*long), None), EINVAL);
            assert_eq!(mount(&none, None, Some(&*long)), EINVAL);
            // A kernel before 5.9 asks for the right to unmount first.
            let unmounted = errno(sys::umount2(&none, sys::MNT_DETACH));
            assert!([ENOENT, EPERM].contains(&unmounted), "{unmounted}");
            // The flags come first there.
            assert_eq!(errno(sys::umount2(&none, 1 << 30)), EINVAL);
        }

        #[test]
        fn bind_refused() {
            let t = TempDir::new("bkob-bind");
            let none = t.path().join("none");
            assert_eq!(errno(bind("/", &none)), ENOENT);
            assert_nul(bind("/ab\0", &none), 3);
            assert_nul(bind("/", Path::new("/a\0")), 2);
            // TO's name is looked at before FROM's.
            let latin1 = Path::new(OsStr::from_bytes(b"/caf\xe9"));
            assert_refused(bind("\0", latin1), "not UTF-8");
        }

        #[test]
        fn constants() {
            use sys::*;
            assert_eq!(RUN_DIR, "/run/bko-backup");
            assert_eq!([MS_RDONLY, MS_NOSUID, MS_NODEV, MS_NOEXEC], [1, 2, 4, 8]);
            assert_eq!([MS_REMOUNT, MS_NOATIME, MS_BIND], [0x20, 0x400, 0x1000]);
            assert_eq!([MS_REC, MS_PRIVATE], [0x4000, 0x4_0000]);
            assert_eq!((MNT_DETACH, BTRFS_SUBVOL_ROOT_INO), (2, 256));
        }

        #[test]
        fn subvolume_names_checked_before_the_call() {
            type Call = fn(c_int, &str) -> Result<(), Error>;
            let destroy: Call = sys::snap_destroy;
            let create: Call = |dest, name| sys::snap_create(dest, name, -1, true);
            // The longest name leaves room for its NUL in the struct's field.
            for (call, longest) in [(destroy, 4087), (create, 4039)] {
                let x = "x".repeat(longest + 1);
                // The length is in bytes: an e acute is two.
                let e_acute = "\u{e9}".repeat(longest / 2 + 1);
                for name in ["", "/", "a/b", "/a", "a/", "\0", "a\0b", &x, &e_acute] {
                    let why = format!("{name:?}: not a name in a directory");
                    assert_refused(call(-1, name), &why);
                }
                for name in ["a", "caf\u{e9} 1", &x[1..]] {
                    assert_eq!(errno(call(-1, name)), EBADF, "{name}");
                }
            }
        }

        #[test]
        fn no_btrfs_no_ioctl() {
            let null = std::fs::File::open("/dev/null").unwrap();
            for (fd, want) in [(null.as_raw_fd(), ENOTTY), (-1, EBADF)] {
                assert_eq!(errno(sys::snap_destroy(fd, "a")), want);
                assert_eq!(errno(sys::snap_create(fd, "a", fd, false)), want);
                assert_eq!(errno(sys::subvol_id(fd)), want);
                assert_eq!(errno(sys::fs_uuid(fd)), want);
                assert_eq!(errno(sys::set_readonly(fd)), want);
            }
        }
    }
}
