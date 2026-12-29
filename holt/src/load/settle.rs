//! At a writing stage's end: is what it wrote on the disks?
//!
//! The restore's archiver, the boot stage's tools and load's own file
//! writes leave most of their data in the page cache.  A write the disk
//! then refuses (EIO: a full thin pool or zram device, a failing drive)
//! fails later, in the kernel's writeback, where no command sees it, and
//! the stage would end with exit 0 on a tree that isn't on the disk.
//! (`BackShot2`'s trial C, 2026-11-30: a zram target full during the
//! restore, its EIO seen only by the boot stage's mkinitfs, on a file
//! system ext4 had made read-only by then.)
//!
//! So before a stage counts as done, `check` writes everything out and asks
//! the kernel whether it got there.  It also runs before close's commands,
//! which take the mounts down: umount reports no writeback error.  On Linux
//! it asks, in this order:
//!
//! 1. syncfs(2) of each file system mounted at or under the target, once a
//!    superblock.  From Linux 5.8 it gives back a writeback error since the
//!    file system's last syncfs that reported one (errseq: a descriptor
//!    opened after the error still sees it, unless another syncfs saw it
//!    first).
//! 2. Whether the kernel has made one of them read-only, its answer to a
//!    failed write (`gone_read_only`).  For ZFS it asks for the pool's
//!    health instead: one SUSPENDED, FAULTED or UNAVAIL fails.
//! 3. fsync(2) of the target disks and of each block device on them or under
//!    the file systems.  It flushes the device's own cache, and gives back
//!    the error of a write that went past the file systems (a table, a boot
//!    sector).
//!
//! Any failure fails the stage, naming the device, the mount and the error;
//! the rest is still flushed and asked.  Elsewhere (the BSDs, illumos,
//! Haiku) there is no syncfs and no mountinfo: only sync(2), whose errors no
//! one sees.

use crate::mounts::{Mount, parse_mountinfo};
use crate::sys::Sys;
use std::collections::BTreeSet;
use std::path::Path;

/// What does the flushing: the kernel (`Real`), nothing (`Inert`), or a
/// test's fake.
pub(crate) trait Flush {
    /// syncfs(2) of the file system DIR is on.
    fn syncfs(&self, dir: &Path) -> std::io::Result<()>;
    /// fsync(2) of the device DEV, opened read-only; Ok(false) when it
    /// can't be opened (gone, no medium): nothing of ours is in it then.
    fn fsync_dev(&self, dev: &Path) -> std::io::Result<bool>;
    /// sync(2), where there is no syncfs.
    fn sync_all(&self) {}
}

/// The flusher for SYS: the kernel on the running system; nothing in a
/// test's tree, whose paths aren't the system's.
pub(crate) fn for_sys(sys: &Sys) -> &'static dyn Flush {
    if sys.root() == Path::new("/") {
        &Real
    } else {
        &Inert
    }
}

/// Flushes nothing, and says it went well.
pub(crate) struct Inert;

impl Flush for Inert {
    fn syncfs(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
    fn fsync_dev(&self, _: &Path) -> std::io::Result<bool> {
        Ok(true)
    }
}

pub(crate) struct Real;

#[cfg(target_os = "linux")]
impl Flush for Real {
    fn syncfs(&self, dir: &Path) -> std::io::Result<()> {
        // autoreviewed: original kept
        use std::os::fd::AsRawFd;
        // SAFETY: syncfs(2) takes one descriptor and is in glibc (2.14 on)
        // and musl alike.
        unsafe extern "C" {
            safe fn syncfs(fd: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        let f = std::fs::File::open(dir)?;
        if syncfs(f.as_raw_fd()) == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn fsync_dev(&self, dev: &Path) -> std::io::Result<bool> {
        // autoreviewed: original kept
        // Read-only: its close makes no udev change event, and no exclusive
        // open (a pool's, an md array's) refuses it.
        let Ok(f) = std::fs::File::open(dev) else {
            return Ok(false);
        };
        // A device that takes no fsync (EINVAL and the like) is no failure.
        match f.sync_all() {
            Err(e) if !super::writetable::sync_unsupported(&e) => Err(e),
            _ => Ok(true),
        }
    }
}

/// No mountinfo here, so `check` only ever calls `sync_all`.
#[cfg(not(target_os = "linux"))]
impl Flush for Real {
    fn syncfs(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
    fn fsync_dev(&self, _: &Path) -> std::io::Result<bool> {
        Ok(true)
    }
    fn sync_all(&self) {
        // SAFETY: sync(2) takes nothing, returns nothing and cannot fail.
        unsafe extern "C" {
            safe fn sync();
        }
        sync();
    }
}

/// Whether P is T or under it.
fn under(p: &str, t: &str) -> bool {
    p == t || p.strip_prefix(t).is_some_and(|r| r.starts_with('/'))
}

/// The target T's file systems in MOUNTS, one mount for each superblock:
/// the first, in mount order, with no other stacked on it at its path.  Then
/// the superblocks whose every mount is covered so, each by its first one,
/// opened anyway (syncfs reaches the superblock of whatever the path opens).
/// Left out are pseudo file systems and what the boot stage's rbinds brought
/// in (`is_rescue_copy`).
pub(crate) fn file_systems<'a>(mounts: &'a [Mount], t: &str) -> Vec<&'a Mount> {
    // autorewritten
    let t = if t.len() > 1 {
        t.trim_end_matches('/')
    } else {
        t
    };
    let (covered, open): (Vec<&Mount>, Vec<&Mount>) = mounts
        .iter()
        .filter(|m| under(&m.target, t) && crate::mounts::is_layout_mount(m))
        .filter(|m| !is_rescue_copy(mounts, m, t))
        .partition(|m| is_covered(mounts, m));
    let mut seen = BTreeSet::new();
    open.into_iter()
        .chain(covered)
        .filter(|m| seen.insert(m.devno.as_str()))
        .collect()
}

/// Whether M is a copy, under T/dev, T/proc, T/sys or T/run, of a mount
/// outside T: the boot stage's `mount --rbind` of the rescue system's /run
/// brings its own, a stick's among them.  Ubuntu Core's own partitions
/// under T/run/mnt have no such mount outside, and stay.
fn is_rescue_copy(mounts: &[Mount], m: &Mount, t: &str) -> bool {
    ["dev", "proc", "sys", "run"]
        .iter()
        .any(|d| under(&m.target, &format!("{t}/{d}")))
        && mounts
            .iter()
            .any(|o| !under(&o.target, t) && o.devno == m.devno && o.root == m.root)
}

/// Whether one of MOUNTS is stacked on M at the same path, which then opens
/// that one instead.
fn is_covered(mounts: &[Mount], m: &Mount) -> bool {
    mounts
        .iter()
        .any(|o| o.parent == m.id && o.target == m.target)
}

/// Whether the kernel made M's file system read-only (the superblock's
/// options say `ro`) under a read-write mount (the mount's say `rw`): ext4's
/// `errors=remount-ro`, btrfs's and f2fs's answer to a failed write.  Not
/// ZFS, where the property `readonly=on`, which the boot stage sets, looks
/// the same.
fn gone_read_only(m: &Mount) -> bool {
    let has = |options: &str, word: &str| options.split(',').any(|o| o == word);
    m.fstype != "zfs" && has(&m.options, "rw") && has(&m.super_options, "ro")
}

/// The block devices to fsync, by kernel name: the target disks DISKS, their
/// partitions and everything stacked on them, and the file systems' devices
/// SOURCES with everything they sit on.  The top of a stack comes first, but
/// not always: the walk is breadth-first, so a device reached by two paths of
/// different length (md0 on both vdc and dm-0, dm-0 on vdb2), or an array's
/// member on a disk not in DISKS, can come before what sits on it.
pub(crate) fn devices(sys: &Sys, disks: &[String], sources: &[String]) -> Vec<String> {
    // autorewritten
    let mut bottom_up = follow_stack(disks_and_partitions(sys, disks), |n| {
        sys.list(&format!("{}/holders", sysfs_dir(sys, disks, n)))
    });
    // A device that two of SOURCES name stays in twice: the later one
    // decides its place.
    let named = sources.iter().filter_map(|s| kernel_name(sys, s)).collect();
    let top_down = follow_stack(named, |n| sys.list(&format!("/sys/block/{n}/slaves")));
    for n in top_down.into_iter().rev() {
        add_device(&mut bottom_up, n);
    }
    bottom_up.reverse();
    bottom_up
}

/// Those of DISKS that are there, each followed by its partitions.
fn disks_and_partitions(sys: &Sys, disks: &[String]) -> Vec<String> {
    // autorewritten
    let mut found = Vec::new();
    for d in disks.iter().filter(|d| sys.exists(&format!("/dev/{d}"))) {
        add_device(&mut found, d.clone());
        for p in sys.list(&format!("/sys/block/{d}")) {
            if sys.exists(&format!("/sys/block/{d}/{p}/partition")) {
                add_device(&mut found, p);
            }
        }
    }
    found
}

/// The sysfs directory of device N: a partition's is in its disk's, one of
/// DISKS; any other's (sdX, dm-N, mdN) is /sys/block/N.
fn sysfs_dir(sys: &Sys, disks: &[String], n: &str) -> String {
    disks
        .iter()
        .filter(|d| *d != n)
        .map(|d| format!("/sys/block/{d}/{n}"))
        .find(|dir| sys.exists(dir))
        .unwrap_or_else(|| format!("/sys/block/{n}"))
}

/// The kernel name of the device at /dev path DEV (dm-N for a /dev/mapper
/// link), or None when it isn't a device in /dev.
fn kernel_name(sys: &Sys, dev: &str) -> Option<String> {
    if !dev.starts_with("/dev/") {
        return None;
    }
    let path = sys.readlink(dev).unwrap_or_else(|| dev.to_string());
    let name = path.rsplit('/').next().filter(|n| !n.is_empty())?;
    sys.exists(&format!("/dev/{name}"))
        .then(|| name.to_string())
}

/// NAMES, then what NEXT gives for each of them, for each of those, and so
/// on; nothing found is added twice, so a cycle ends.
fn follow_stack(mut names: Vec<String>, next: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut i = 0;
    while i < names.len() {
        for n in next(&names[i]) {
            add_device(&mut names, n);
        }
        i += 1;
    }
    names
}

/// Adds N to NAMES unless it's there.
fn add_device(names: &mut Vec<String>, n: String) {
    if !names.contains(&n) {
        names.push(n);
    }
}

const MOUNTINFO: &str = "/proc/self/mountinfo";

/// One step's result: Ok its line for the log, Err its failure.
type Step = Result<String, String>;

/// Gets the stage's writes onto the disks, through F: syncs the target T's
/// file systems (MOUNTS: false after close's commands, which took them
/// down), then fsyncs the devices under them and the target disks DISKS
/// (kernel names).  Every step is taken, whatever failed before it.  Ok:
/// what the log gets.  Err: every failure, one a line, each naming its
/// device.
pub(crate) fn check(
    sys: &Sys,
    t: &str,
    disks: &[String],
    mounts: bool,
    f: &dyn Flush,
) -> Result<Vec<String>, String> {
    // autorewritten
    let Some(info) = sys.read(MOUNTINFO) else {
        // No mountinfo: not Linux.
        f.sync_all();
        return Ok(vec![format!(
            "sync: no {MOUNTINFO}, so sync(2), which reports no error"
        )]);
    };
    let all = parse_mountinfo(&info);
    let mut steps: Vec<Step> = Vec::new();
    let mut sources = Vec::new();
    if mounts {
        let fs = file_systems(&all, t);
        steps.extend(fs.iter().map(|m| sync_file_system(sys, m, f)));
        steps.extend(made_read_only(sys, t, &fs).into_iter().map(Err));
        steps.extend(pools(&fs).into_iter().map(|p| pool_health(sys, p)));
        sources.extend(fs.iter().map(|m| m.source.clone()));
    }
    let devs = devices(sys, disks, &sources);
    steps.extend(devs.iter().map(|d| fsync_device(sys, d, f)));

    let (mut log, mut failures) = (Vec::new(), Vec::new());
    for step in steps {
        match step {
            Ok(line) => log.push(line),
            Err(failure) => failures.push(failure),
        }
    }
    if failures.is_empty() {
        Ok(log)
    } else {
        Err(failures.join("\n    "))
    }
}

/// How the log and the failures name M's file system.
fn described(m: &Mount) -> String {
    format!("{} ({} at {})", m.source, m.fstype, m.target)
}

/// The syncfs of M's file system.
fn sync_file_system(sys: &Sys, m: &Mount, f: &dyn Flush) -> Step {
    let fs = described(m);
    match f.syncfs(&sys.p(&m.target)) {
        Ok(()) => Ok(format!("syncfs {fs}: ok")),
        Err(e) => Err(format!(
            "{fs}: its writes didn't all reach the disk: syncfs: {e}"
        )),
    }
}

/// A failure for each of the file systems SYNCED that the kernel has made
/// read-only.  It reads mountinfo again, after the syncfs calls: their own
/// writes can be the ones that fail.
fn made_read_only(sys: &Sys, t: &str, synced: &[&Mount]) -> Vec<String> {
    // autorewritten
    let now = parse_mountinfo(&sys.read(MOUNTINFO).unwrap_or_default());
    let mut said = BTreeSet::new();
    now.iter()
        .filter(|m| under(&m.target, t) && gone_read_only(m))
        .filter(|m| synced.iter().any(|s| s.devno == m.devno))
        .filter(|m| said.insert(m.devno.as_str()))
        .map(|m| {
            format!(
                "{}: the kernel made it read-only while load wrote to it, its answer to a write the disk refused",
                described(m)
            )
        })
        .collect()
}

/// The pools of the ZFS file systems among FS, by name, each once.
fn pools<'a>(fs: &[&'a Mount]) -> Vec<&'a str> {
    let mut seen = BTreeSet::new();
    fs.iter()
        .filter(|m| m.fstype == "zfs")
        .filter_map(|m| m.source.split('/').next())
        .filter(|p| !p.is_empty() && seen.insert(*p))
        .collect()
}

/// The health of the imported pool POOL: one that ZFS stopped writing to
/// fails.
fn pool_health(sys: &Sys, pool: &str) -> Step {
    let health = sys.run("zpool", &["list", "-H", "-o", "health", pool]);
    match health.as_deref().map(str::trim) {
        Some(h @ ("SUSPENDED" | "FAULTED" | "UNAVAIL")) => Err(format!(
            "ZFS pool {pool}: {h}: its writes didn't all reach the disks (`zpool status {pool}` says which)"
        )),
        Some(h) => Ok(format!("zpool {pool}: {h}")),
        None => Ok(format!("zpool {pool}: no health from zpool list")),
    }
}

/// The fsync of the device with the kernel name NAME.
fn fsync_device(sys: &Sys, name: &str, f: &dyn Flush) -> Step {
    let dev = format!("/dev/{name}");
    match f.fsync_dev(&sys.p(&dev)) {
        Ok(true) => Ok(format!("fsync {dev}: ok")),
        Ok(false) => Ok(format!("fsync {dev}: can't open it, so nothing to flush")),
        Err(e) => Err(format!("{dev}: writes to it failed: fsync: {e}")),
    }
}

/// The failure's text, after `bko-holt load: STAGE: `.
pub(crate) fn failed_text(why: &str) -> String {
    format!(
        "what the stage wrote didn't all reach the disks, so it hasn't happened (the kernel's log, dmesg, names the failed writes):\n    {why}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::cell::RefCell;

    /// A flusher that fails the paths it's told to, and records what it
    /// was asked.
    #[derive(Default)]
    struct Fake {
        fail_fs: Vec<String>,
        fail_dev: Vec<String>,
        asked: RefCell<Vec<String>>,
    }

    impl Flush for Fake {
        fn syncfs(&self, dir: &Path) -> std::io::Result<()> {
            let d = dir.to_string_lossy().into_owned();
            self.asked.borrow_mut().push(format!("syncfs {d}"));
            if self.fail_fs.iter().any(|f| d.ends_with(f.as_str())) {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            Ok(())
        }
        fn fsync_dev(&self, dev: &Path) -> std::io::Result<bool> {
            let d = dev.to_string_lossy().into_owned();
            self.asked.borrow_mut().push(format!("fsync {d}"));
            if self.fail_dev.iter().any(|f| d.ends_with(f.as_str())) {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            Ok(true)
        }
    }

    fn asked(f: &Fake, t: &Tree) -> Vec<String> {
        let root = t.root().to_string_lossy().into_owned();
        f.asked
            .borrow()
            .iter()
            .map(|a| a.replace(&root, ""))
            .collect()
    }

    const T: &str = "/mnt/bko-target";

    /// A rescue system with vdb (vdb1 the ESP, vdb2 a LUKS volume holding
    /// root as dm-0), the target mounted, and the boot stage's rbinds.
    fn rescue(name: &str, root_super: &str) -> (Tree, Sys) {
        let t = Tree::new(name);
        t.disk("vdb", "253:16", &[0u8; 4096], 512)
            .partition("vdb", "vdb1", "253:17", 1, 0, 4, &[0u8; 4096])
            .partition("vdb", "vdb2", "253:18", 2, 4, 4, &[0u8; 4096])
            .file("/sys/block/vdb/vdb2/holders/dm-0", "")
            .file("/sys/block/dm-0/slaves/vdb2", "")
            .dir("/sys/block/dm-0/holders")
            .file("/dev/dm-0", "")
            .symlink("/dev/mapper/root", "../dm-0")
            .dir("/mnt/bko-target/boot/efi");
        t.file(
            "/proc/self/mountinfo",
            format!(
                "20 1 0:21 / / rw,relatime - ext4 /dev/sda1 rw\n\
                 21 20 0:5 / /dev rw - devtmpfs udev rw\n\
                 22 20 0:30 / /run rw - tmpfs tmpfs rw\n\
                 23 22 8:17 / /run/stick rw - vfat /dev/sdb1 rw\n\
                 36 20 254:0 / {T} rw,relatime - ext4 /dev/mapper/root {root_super}\n\
                 37 36 253:17 / {T}/boot/efi rw,relatime - vfat /dev/vdb1 rw,errors=remount-ro\n\
                 38 36 0:5 / {T}/dev rw - devtmpfs udev rw\n\
                 39 36 0:30 / {T}/run rw - tmpfs tmpfs rw\n\
                 40 39 8:17 / {T}/run/stick rw - vfat /dev/sdb1 rw\n"
            ),
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        (t, s)
    }

    /// The target's own file systems are synced, once a superblock; the
    /// rescue's (a stick under /run, rbound into the tree) and pseudo file
    /// systems aren't; then the devices, top of the stack first.
    #[test]
    fn syncs_the_targets_file_systems_then_its_devices() {
        let (t, s) = rescue("settle-ok", "rw,errors=remount-ro");
        let f = Fake::default();
        let log = check(&s, T, &["vdb".into()], true, &f).unwrap();
        assert_eq!(
            asked(&f, &t),
            [
                "syncfs /mnt/bko-target",
                "syncfs /mnt/bko-target/boot/efi",
                "fsync /dev/dm-0",
                "fsync /dev/vdb2",
                "fsync /dev/vdb1",
                "fsync /dev/vdb",
            ],
            "{log:?}"
        );
    }

    /// A syncfs error fails, naming the device, the file system, the mount
    /// point and the error; the rest is still flushed and said.
    #[test]
    fn a_syncfs_error_fails_naming_the_device() {
        let (_t, s) = rescue("settle-eio", "rw");
        let f = Fake {
            fail_fs: vec![T.into()],
            ..Fake::default()
        };
        let e = check(&s, T, &["vdb".into()], true, &f).unwrap_err();
        assert!(
            e.starts_with("/dev/mapper/root (ext4 at /mnt/bko-target): its writes didn't all reach the disk: syncfs: "),
            "{e}"
        );
        assert!(e.contains("os error 5"), "{e}");
        assert_eq!(e.lines().count(), 1, "{e}");
        let f = Fake {
            fail_dev: vec!["/dev/vdb".into()],
            ..Fake::default()
        };
        let e = check(&s, T, &["vdb".into()], true, &f).unwrap_err();
        assert!(
            e.starts_with("/dev/vdb: writes to it failed: fsync: "),
            "{e}"
        );
    }

    /// ext4 made read-only by an error under its read-write mount fails;
    /// a read-only mount of its own doesn't, nor ZFS's readonly=on.
    #[test]
    fn a_file_system_gone_read_only_fails() {
        let (_t, s) = rescue("settle-ro", "ro,errors=remount-ro");
        let e = check(&s, T, &[], true, &Fake::default()).unwrap_err();
        assert!(
            e.contains("/dev/mapper/root (ext4 at /mnt/bko-target): the kernel made it read-only"),
            "{e}"
        );
        let m = |o: &str, fs: &str, so: &str| Mount {
            options: o.into(),
            fstype: fs.into(),
            super_options: so.into(),
            ..Mount::default()
        };
        assert!(gone_read_only(&m(
            "rw,relatime",
            "ext4",
            "ro,errors=remount-ro"
        )));
        assert!(!gone_read_only(&m(
            "rw,relatime",
            "ext4",
            "rw,errors=remount-ro"
        )));
        assert!(!gone_read_only(&m("ro,relatime", "ext4", "ro")));
        assert!(!gone_read_only(&m("rw", "zfs", "ro,xattr")));
    }

    /// After close's commands (mounts: false) only the devices: the target
    /// disk and its partitions, what's still there.
    #[test]
    fn after_close_only_the_disks() {
        let (t, s) = rescue("settle-close", "rw");
        let f = Fake::default();
        check(&s, T, &["vdb".into(), "vdz".into()], false, &f).unwrap();
        assert_eq!(
            asked(&f, &t),
            [
                "fsync /dev/dm-0",
                "fsync /dev/vdb2",
                "fsync /dev/vdb1",
                "fsync /dev/vdb"
            ]
        );
    }

    /// A ZFS target: each pool's health; SUSPENDED fails.
    #[test]
    fn a_suspended_pool_fails() {
        let t = Tree::new("settle-zfs");
        t.file(
            "/proc/self/mountinfo",
            format!(
                "36 20 0:50 / {T} rw,relatime - zfs rpool/ROOT/debian rw,xattr,posixacl\n\
                 37 36 0:51 / {T}/home rw,relatime - zfs rpool/home rw,xattr,posixacl\n"
            ),
        );
        for (health, ok) in [("ONLINE", true), ("SUSPENDED", false)] {
            let s = Sys::new(
                t.root(),
                Box::new(
                    FakeRunner::default()
                        .with("zpool list -H -o health rpool", &format!("{health}\n")),
                ),
                true,
            );
            let f = Fake::default();
            let r = check(&s, T, &[], true, &f);
            assert_eq!(r.is_ok(), ok, "{health}: {r:?}");
            assert_eq!(f.asked.borrow().len(), 2);
            if !ok {
                assert!(r.unwrap_err().starts_with("ZFS pool rpool: SUSPENDED"));
            }
        }
    }

    /// Of two mounts stacked at one path, the top one's file system is
    /// the one the path reaches.
    #[test]
    fn a_covered_mount_is_reached_through_the_top_one() {
        let ms = parse_mountinfo(&format!(
            "36 20 8:3 / {T} rw - ext4 /dev/sda3 rw\n\
             37 36 8:1 / {T}/boot rw - ext4 /dev/sda1 rw\n\
             38 37 8:2 / {T}/boot rw - ext4 /dev/sda2 rw\n\
             39 36 8:3 /home {T}/home rw - ext4 /dev/sda3 rw\n"
        ));
        let fs: Vec<(&str, &str)> = file_systems(&ms, T)
            .iter()
            .map(|m| (m.source.as_str(), m.target.as_str()))
            .collect();
        assert_eq!(
            fs,
            [
                ("/dev/sda3", T),
                ("/dev/sda2", "/mnt/bko-target/boot"),
                ("/dev/sda1", "/mnt/bko-target/boot"),
            ]
        );
    }
}
