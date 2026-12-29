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
    use std::io::{Error, Result as IoResult};
    use std::rc::Rc;

    const T: &str = "/mnt/bko-target";

    /// A rescue system in a temporary tree, and the flusher for it: it
    /// flushes nothing, notes what it's asked and fails what it's told to.
    struct Machine {
        tree: Tree,
        /// What was done, in order: `syncfs DIR`, `fsync DEVICE`, `sync`,
        /// and the commands run.
        did: Rc<RefCell<Vec<String>>>,
        /// Those that fail with EIO.
        failing: Vec<&'static str>,
        /// The device that can't be opened.
        unopenable: &'static str,
        /// What `zpool list` says of each pool.
        health: Vec<(&'static str, &'static str)>,
        /// Once this is done, mountinfo reads so (None: it's gone).
        then: Option<(&'static str, Option<String>)>,
    }

    impl Machine {
        fn new(name: &str, mountinfo: &str) -> Self {
            // autorewritten
            let tree = Tree::new(name);
            tree.file(MOUNTINFO, mountinfo);
            Self {
                tree,
                did: Rc::default(),
                failing: Vec::new(),
                unopenable: "",
                health: Vec::new(),
                then: None,
            }
        }

        /// `check` of the target T on this machine.
        fn check(&self, t: &str, disks: &[&str], mounts: bool) -> Result<Vec<String>, String> {
            // autorewritten
            let did = Rc::clone(&self.did);
            let mut runner = FakeRunner {
                act: Some(Rc::new(move |cmd, _| did.borrow_mut().push(cmd.into()))),
                ..FakeRunner::default()
            };
            for (pool, says) in &self.health {
                runner = runner.with(&format!("zpool list -H -o health {pool}"), says);
            }
            let sys = Sys::new(self.tree.root(), Box::new(runner), true);
            check(&sys, t, &strings(disks), mounts, self)
        }

        fn did(&self) -> Vec<String> {
            self.did.borrow().clone()
        }

        fn flush(&self, how: &str, path: &Path) -> IoResult<()> {
            // autorewritten
            let path = path.strip_prefix(self.tree.root()).unwrap();
            let what = format!("{how} /{}", path.display());
            self.did.borrow_mut().push(what.clone());
            match &self.then {
                Some((when, Some(text))) if *when == what => {
                    self.tree.file(MOUNTINFO, text);
                }
                Some((when, None)) if *when == what => {
                    std::fs::remove_file(self.tree.p(MOUNTINFO)).unwrap();
                }
                _ => {}
            }
            if self.failing.contains(&what.as_str()) {
                return Err(eio());
            }
            Ok(())
        }
    }

    impl Flush for Machine {
        fn syncfs(&self, dir: &Path) -> IoResult<()> {
            self.flush("syncfs", dir)
        }
        fn fsync_dev(&self, dev: &Path) -> IoResult<bool> {
            self.flush("fsync", dev)?;
            Ok(self.unopenable.is_empty() || !dev.ends_with(self.unopenable))
        }
        fn sync_all(&self) {
            self.did.borrow_mut().push("sync".into());
        }
    }

    fn eio() -> Error {
        Error::from_raw_os_error(5)
    }

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(ToString::to_string).collect()
    }

    /// The mounts of `rescue`: the root file system's super options are ROOT.
    /// The rescue system's own come first; the target's /dev and /run are
    /// the boot stage's rbinds, a stick's mount among them.
    fn mounted(root: &str) -> String {
        // autorewritten
        format!(
            "20 1 0:21 / / rw,relatime - ext4 /dev/sda1 rw\n\
             21 20 0:5 / /dev rw - devtmpfs udev rw\n\
             22 20 0:30 / /run rw - tmpfs tmpfs rw\n\
             23 22 8:17 / /run/stick rw - vfat /dev/sdb1 rw\n\
             36 20 254:0 / {T} rw,relatime - ext4 /dev/mapper/root {root}\n\
             37 36 253:17 / {T}/boot/efi rw,relatime - vfat /dev/vdb1 rw,errors=remount-ro\n\
             38 36 0:50 / {T}/srv rw - zfs tank/srv ro,xattr\n\
             39 36 0:5 / {T}/dev rw - devtmpfs udev rw\n\
             40 36 0:30 / {T}/run rw - tmpfs tmpfs rw\n\
             41 40 8:17 / {T}/run/stick rw - vfat /dev/sdb1 rw\n"
        )
    }

    /// The disk vdb: vdb1 is the ESP, vdb2 a LUKS volume that holds the root
    /// file system as dm-0.  /srv is in the pool `tank`, read-only already.
    fn rescue(name: &str, root: &str) -> Machine {
        // autorewritten
        let mut m = Machine::new(name, &mounted(root));
        m.tree
            .disk("vdb", "253:16", &[0u8; 4096], 512)
            .partition("vdb", "vdb1", "253:17", 1, 0, 4, &[0u8; 4096])
            .partition("vdb", "vdb2", "253:18", 2, 4, 4, &[0u8; 4096])
            .file("/sys/block/vdb/vdb2/holders/dm-0", "")
            .file("/sys/block/dm-0/slaves/vdb2", "")
            .file("/dev/dm-0", "")
            .symlink("/dev/mapper/root", "../dm-0");
        m.health = vec![("tank", "ONLINE\n")];
        m
    }

    /// All that's done on `rescue`, in order.
    const ALL_OF_RESCUE: [&str; 8] = [
        "syncfs /mnt/bko-target",
        "syncfs /mnt/bko-target/boot/efi",
        "syncfs /mnt/bko-target/srv",
        "zpool list -H -o health tank",
        "fsync /dev/dm-0",
        "fsync /dev/vdb2",
        "fsync /dev/vdb1",
        "fsync /dev/vdb",
    ];

    // ---- check ----

    #[test]
    fn flushes_the_file_systems_then_the_devices() {
        // autorewritten
        let m = rescue("settle-ok", "rw,errors=remount-ro");
        assert_eq!(
            m.check(T, &["vdb"], true).unwrap(),
            [
                "syncfs /dev/mapper/root (ext4 at /mnt/bko-target): ok",
                "syncfs /dev/vdb1 (vfat at /mnt/bko-target/boot/efi): ok",
                "syncfs tank/srv (zfs at /mnt/bko-target/srv): ok",
                "zpool tank: ONLINE",
                "fsync /dev/dm-0: ok",
                "fsync /dev/vdb2: ok",
                "fsync /dev/vdb1: ok",
                "fsync /dev/vdb: ok",
            ]
        );
        assert_eq!(m.did(), ALL_OF_RESCUE);
    }

    /// The log says so, and the rest is still flushed.
    #[test]
    fn a_device_that_cant_be_opened_is_no_failure() {
        // autorewritten
        let mut m = rescue("settle-unopenable", "rw");
        m.unopenable = "vdb1";
        assert_eq!(
            m.check(T, &["vdb"], true).unwrap()[5..],
            [
                "fsync /dev/vdb2: ok",
                "fsync /dev/vdb1: can't open it, so nothing to flush",
                "fsync /dev/vdb: ok",
            ]
        );
        assert_eq!(m.did(), ALL_OF_RESCUE);
    }

    /// Everything goes wrong: every failure is told, in order, and none
    /// keeps the rest from being flushed.
    #[test]
    fn collects_every_failure_and_stops_at_none() {
        // autorewritten
        let mut m = rescue("settle-all-fail", "ro");
        m.failing = vec![
            "syncfs /mnt/bko-target",
            "syncfs /mnt/bko-target/srv",
            "fsync /dev/dm-0",
            "fsync /dev/vdb",
        ];
        m.health = vec![("tank", "SUSPENDED\n")];
        let eio = eio();
        assert_eq!(
            m.check(T, &["vdb"], true).unwrap_err(),
            [
                format!("/dev/mapper/root (ext4 at /mnt/bko-target): its writes didn't all reach the disk: syncfs: {eio}"),
                format!("tank/srv (zfs at /mnt/bko-target/srv): its writes didn't all reach the disk: syncfs: {eio}"),
                "/dev/mapper/root (ext4 at /mnt/bko-target): the kernel made it read-only while load wrote to it, its answer to a write the disk refused".into(),
                "ZFS pool tank: SUSPENDED: its writes didn't all reach the disks (`zpool status tank` says which)".into(),
                format!("/dev/dm-0: writes to it failed: fsync: {eio}"),
                format!("/dev/vdb: writes to it failed: fsync: {eio}"),
            ]
            .join("\n    ")
        );
        assert_eq!(m.did(), ALL_OF_RESCUE);
    }

    /// One failed flush, of a file system or of a device, is enough, and is
    /// all that's told.
    #[test]
    fn any_one_failure_fails() {
        // autorewritten
        for (failing, why) in [
            (
                "syncfs /mnt/bko-target/boot/efi",
                "/dev/vdb1 (vfat at /mnt/bko-target/boot/efi): its writes didn't all reach the disk: syncfs: ",
            ),
            ("fsync /dev/vdb2", "/dev/vdb2: writes to it failed: fsync: "),
        ] {
            let mut m = rescue("settle-one-fails", "rw");
            m.failing = vec![failing];
            let e = m.check(T, &["vdb"], true).unwrap_err();
            assert_eq!(e, format!("{why}{}", eio()));
            assert_eq!(m.did(), ALL_OF_RESCUE);
        }
    }

    /// The devices under the file systems are flushed whatever the disks are.
    #[test]
    fn flushes_the_file_systems_devices_without_a_disk() {
        let m = rescue("settle-no-disk", "rw");
        m.check(T, &[], true).unwrap();
        assert_eq!(
            m.did()[4..],
            ["fsync /dev/dm-0", "fsync /dev/vdb1", "fsync /dev/vdb2"]
        );
    }

    /// After close's commands (not `mounts`) only the devices are flushed:
    /// no file system, no pool, and a read-only one isn't looked for.
    #[test]
    fn after_close_only_the_disks() {
        // autorewritten
        let m = rescue("settle-close", "ro");
        let log = m.check(T, &["vdb", "vdz"], false).unwrap();
        assert_eq!(
            log,
            [
                "fsync /dev/dm-0: ok",
                "fsync /dev/vdb2: ok",
                "fsync /dev/vdb1: ok",
                "fsync /dev/vdb: ok",
            ]
        );
        assert_eq!(m.did(), ALL_OF_RESCUE[4..]);
    }

    #[test]
    fn without_mountinfo_only_a_sync() {
        // autorewritten
        for mounts in [true, false] {
            let m = rescue("settle-no-mountinfo", "rw");
            std::fs::remove_file(m.tree.p(MOUNTINFO)).unwrap();
            assert_eq!(
                m.check(T, &["vdb"], mounts).unwrap(),
                ["sync: no /proc/self/mountinfo, so sync(2), which reports no error"]
            );
            assert_eq!(m.did(), ["sync"]);
        }
    }

    /// Which file systems are read-only is asked after the last syncfs, whose
    /// own writes can be the ones that fail; what's flushed was settled
    /// before the first.
    #[test]
    fn mountinfo_is_read_again_after_the_syncfs_calls() {
        // autorewritten
        let gone = "/dev/mapper/root (ext4 at /mnt/bko-target): the kernel made it read-only while load wrote to it, its answer to a write the disk refused";
        let (rw, ro) = (mounted("rw"), mounted("ro,errors=remount-ro"));
        for (before, after, want) in [
            (&rw, Some(ro.clone()), Some(gone)),
            (&ro, Some(ro.clone()), Some(gone)),
            (&ro, Some(rw.clone()), None),
            (&ro, None, None),
        ] {
            let mut m = rescue("settle-again", "rw");
            m.tree.file(MOUNTINFO, before);
            m.then = Some(("syncfs /mnt/bko-target/srv", after));
            let r = m.check(T, &["vdb"], true);
            assert_eq!(r.err().as_deref(), want);
            assert_eq!(m.did(), ALL_OF_RESCUE);
        }
    }

    /// Of what's read-only after the syncfs calls, only a superblock that was
    /// synced is told, and once, at its first mount under T: not /elsewhere,
    /// not the new one, not the root file system again at T itself.
    #[test]
    fn only_the_synced_ones_can_be_gone_read_only() {
        // autorewritten
        let mut m = rescue("settle-only-synced", "rw");
        let after = format!(
            "50 1 254:0 / /elsewhere rw - ext4 /dev/outside ro\n\
             51 1 9:9 / {T}/new rw - ext4 /dev/new ro\n\
             52 1 254:0 /home {T}/home rw - ext4 /dev/second ro\n\
             53 1 254:0 / {T} rw - ext4 /dev/mapper/root ro\n"
        );
        m.then = Some(("syncfs /mnt/bko-target/srv", Some(after)));
        assert_eq!(
            m.check(T, &["vdb"], true).unwrap_err(),
            "/dev/second (ext4 at /mnt/bko-target/home): the kernel made it read-only while load wrote to it, its answer to a write the disk refused"
        );
        assert_eq!(m.did(), ALL_OF_RESCUE);
    }

    /// load gives T without a trailing slash.  With one the file systems are
    /// flushed all the same, but none is seen to have gone read-only.
    #[test]
    fn a_trailing_slash_hides_what_went_read_only() {
        let m = rescue("settle-slash", "ro");
        assert!(m.check("/mnt/bko-target/", &["vdb"], true).is_ok());
        assert_eq!(m.did(), ALL_OF_RESCUE);
    }

    /// Each pool is asked about once, in mount order, though one has failed.
    #[test]
    fn asks_each_pool_once() {
        // autorewritten
        let mut m = Machine::new(
            "settle-pools",
            &format!(
                "36 20 0:50 / {T} rw - zfs rpool/ROOT/debian rw\n\
                 37 36 0:51 / {T}/boot rw - zfs bpool rw\n\
                 38 36 0:52 / {T}/home rw - zfs rpool/home rw\n\
                 39 36 0:53 / {T}/odd rw - zfs /nameless rw\n\
                 40 36 0:54 / {T}/data rw - fuse tank/data rw\n"
            ),
        );
        m.health = vec![("rpool", "FAULTED\n"), ("bpool", "UNAVAIL\n")];
        assert_eq!(
            m.check(T, &[], true).unwrap_err(),
            "ZFS pool rpool: FAULTED: its writes didn't all reach the disks (`zpool status rpool` says which)\n    \
             ZFS pool bpool: UNAVAIL: its writes didn't all reach the disks (`zpool status bpool` says which)"
        );
        assert_eq!(
            m.did()[5..],
            [
                "zpool list -H -o health rpool",
                "zpool list -H -o health bpool"
            ]
        );
    }

    #[test]
    fn a_pool_that_takes_no_writes_fails() {
        // autorewritten
        let mut m = rescue("settle-health", "rw");
        for bad in ["SUSPENDED", "FAULTED", "UNAVAIL", " FAULTED\n"] {
            m.health = vec![("tank", bad)];
            assert_eq!(
                m.check(T, &[], true).unwrap_err(),
                format!(
                    "ZFS pool tank: {}: its writes didn't all reach the disks (`zpool status tank` says which)",
                    bad.trim()
                )
            );
        }
        for good in ["ONLINE\n", "DEGRADED", "REMOVED", "suspended", ""] {
            m.health = vec![("tank", good)];
            let log = m.check(T, &[], true).unwrap();
            assert_eq!(log[3], format!("zpool tank: {}", good.trim()));
        }
        m.health.clear();
        let log = m.check(T, &[], true).unwrap();
        assert_eq!(log[3], "zpool tank: no health from zpool list");
    }

    #[test]
    fn the_failures_text() {
        assert_eq!(
            failed_text("/dev/a: x\n    /dev/b: y"),
            "what the stage wrote didn't all reach the disks, so it hasn't happened \
             (the kernel's log, dmesg, names the failed writes):\n    /dev/a: x\n    /dev/b: y"
        );
    }

    // ---- The target's file systems ----

    /// The mounts `file_systems` picks for the target T, as `SOURCE TARGET`.
    fn picked(t: &str, mountinfo: &str) -> Vec<String> {
        file_systems(&parse_mountinfo(mountinfo), t)
            .iter()
            .map(|m| format!("{} {}", m.source, m.target))
            .collect()
    }

    /// Only what's at or under the target, once a superblock, in mount order;
    /// no pseudo file system.
    #[test]
    fn picks_the_targets_file_systems() {
        // autorewritten
        let mounts = "1 0 8:1 / / rw - ext4 root rw\n\
             2 1 8:3 / /t rw - btrfs top rw\n\
             3 2 8:3 /home /t/home rw - btrfs top-again rw\n\
             4 2 8:2 / /t/boot rw - ext4 boot rw\n\
             5 2 0:9 / /t/tmp rw - tmpfs tmpfs rw\n\
             6 1 8:4 / /t2 rw - ext4 sibling rw\n";
        let target = ["top /t", "boot /t/boot"];
        for (t, want) in [
            ("/t", &target[..]),
            ("/t/", &target),
            ("/t//", &target),
            ("/t/boot", &["boot /t/boot"]),
            ("/none", &[]),
            // Only the root's own mount; everything.
            ("/", &["root /"]),
            ("", &["root /", "top /t", "boot /t/boot", "sibling /t2"]),
            ("//", &["root /", "top /t", "boot /t/boot", "sibling /t2"]),
        ] {
            assert_eq!(picked(t, mounts), want, "{t:?}");
        }
    }

    /// A copy of a mount outside the target is left out, but only under its
    /// dev, proc, sys and run; Ubuntu Core's own partitions stay.
    #[test]
    fn leaves_out_what_an_rbind_brought() {
        // autorewritten
        assert_eq!(
            picked(
                "/t",
                "1 0 8:9 / /run/stick rw - vfat stick rw\n\
                 2 0 8:8 / /srv rw - ext4 srv rw\n\
                 3 0 8:1 / /t rw - ext4 root rw\n\
                 4 3 8:9 / /t/dev rw - vfat stick rw\n\
                 5 3 8:9 / /t/proc/x rw - vfat stick rw\n\
                 6 3 8:9 / /t/sys/x rw - vfat stick rw\n\
                 7 3 8:9 / /t/run/stick rw - vfat stick rw\n\
                 8 3 8:7 / /t/run/mnt/ubuntu-seed rw - vfat seed rw\n\
                 9 3 8:9 /sub /t/run/sub rw - vfat another-root rw\n\
                 10 3 8:8 / /t/runner rw - ext4 srv rw\n"
            ),
            [
                "root /t",
                "seed /t/run/mnt/ubuntu-seed",
                "another-root /t/run/sub",
                "srv /t/runner",
            ]
        );
    }

    /// Of mounts stacked at one path, the top one is what the path reaches.
    /// A superblock is taken at a mount that isn't covered; one that has none
    /// comes last, at its first.
    #[test]
    fn a_covered_mount_comes_last() {
        // autorewritten
        for (why, mounts, want) in [
            (
                "stacked",
                "1 0 8:3 / /t rw - ext4 root rw\n\
                 2 1 8:1 / /t/boot rw - ext4 under rw\n\
                 3 2 8:2 / /t/boot rw - ext4 over rw\n\
                 4 1 8:3 /home /t/home rw - ext4 root rw\n",
                &["root /t", "over /t/boot", "under /t/boot"][..],
            ),
            (
                "covered here, open there",
                "1 0 8:1 / /t/a rw - ext4 a rw\n\
                 2 1 8:2 / /t/a rw - ext4 b rw\n\
                 3 0 8:1 / /t/c rw - ext4 a rw\n",
                &["b /t/a", "a /t/c"],
            ),
            (
                "covered twice, and by a pseudo file system",
                "1 0 8:1 / /t/a rw - ext4 a rw\n\
                 2 1 0:9 / /t/a rw - tmpfs tmpfs rw\n\
                 3 0 8:1 / /t/b rw - ext4 a rw\n\
                 4 3 0:9 / /t/b rw - tmpfs tmpfs rw\n",
                &["a /t/a"],
            ),
            (
                "its own parent, and repeated IDs",
                "1 1 8:1 / /t rw - ext4 a rw\n\
                 2 0 8:2 / /t/b rw - ext4 b rw\n\
                 2 0 8:3 / /t/c rw - ext4 c rw\n\
                 3 2 8:4 / /t/c rw - ext4 d rw\n",
                &["b /t/b", "d /t/c", "a /t", "c /t/c"],
            ),
        ] {
            assert_eq!(picked("/t", mounts), want, "{why}");
        }
    }

    #[test]
    fn under_is_at_or_below() {
        // autorewritten
        for (p, t, want) in [
            ("/t", "/t", true),
            ("/t/a", "/t", true),
            ("/t2", "/t", false),
            ("/", "/t", false),
            ("/t", "/t/", false),
            ("/t/a", "/t/", false),
            ("/", "/", true),
            ("/a", "/", false),
            ("/a", "", true),
            ("", "", true),
            ("a", "", false),
        ] {
            assert_eq!(under(p, t), want, "{p:?} under {t:?}");
        }
    }

    /// The superblock read-only under a read-write mount; not a mount that's
    /// read-only itself, nor ZFS's `readonly=on`.
    #[test]
    fn read_only_by_the_kernel() {
        // autorewritten
        for (options, fstype, super_options, want) in [
            ("rw,relatime", "ext4", "ro,errors=remount-ro", true),
            ("relatime,rw", "btrfs", "ssd,ro", true),
            ("rw,relatime", "ext4", "rw,errors=remount-ro", false),
            ("ro,relatime", "ext4", "ro", false),
            ("rwx", "ext4", "ro", false),
            ("rw", "ext4", "", false),
            ("rw", "zfs", "ro,xattr", false),
        ] {
            let m = Mount {
                options: options.into(),
                fstype: fstype.into(),
                super_options: super_options.into(),
                ..Mount::default()
            };
            assert_eq!(gone_read_only(&m), want, "{m:?}");
        }
    }

    // ---- The block devices ----

    /// `devices` in a tree with the FILES, given as `dev/NAME` or below
    /// /sys/block.
    fn found(files: &[&str], disks: &[&str], sources: &[&str]) -> Vec<String> {
        // autorewritten
        let tree = Tree::new("settle-devices");
        for f in files {
            if f.starts_with("dev/") {
                tree.file(&format!("/{f}"), "");
            } else {
                tree.file(&format!("/sys/block/{f}"), "");
            }
        }
        tree.symlink("/dev/mapper/root", "../dm-0")
            .symlink("/dev/mapper/gone", "../dm-99");
        let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
        devices(&sys, &strings(disks), &strings(sources))
    }

    /// From the disks up: the partitions (vda3 has no `partition` file, so it
    /// is none), and holders of holders.
    #[test]
    fn devices_on_the_disks() {
        // autorewritten
        let vda = [
            "dev/vda",
            "vda/vda1/partition",
            "vda/vda2/partition",
            "vda/vda10/partition",
            "vda/vda3/size",
            "vda/queue/rotational",
        ];
        assert_eq!(found(&vda, &["vda"], &[]), ["vda10", "vda2", "vda1", "vda"]);
        assert_eq!(
            found(&vda, &["gone", "vda", "vda"], &[]),
            ["vda10", "vda2", "vda1", "vda"],
            "a disk missing, one named twice"
        );
        assert!(found(&vda[1..], &["vda"], &[]).is_empty(), "no /dev/vda");
        assert_eq!(
            found(
                &[
                    "dev/vda",
                    "dev/vdb",
                    "vda/vda1/partition",
                    "vda/vda1/holders/md0",
                    "vdb/holders/md0",
                    "md0/holders/dm-0",
                    "dm-0/holders/dm-1",
                    "dm-1/holders/dm-0",
                ],
                &["vda", "vdb"],
                &[]
            ),
            ["dm-1", "dm-0", "md0", "vdb", "vda1", "vda"],
            "an array of a partition and a disk; holders in a circle"
        );
        assert_eq!(
            found(
                &[
                    "dev/vda",
                    "dev/vdb",
                    "vdb/vdb1/partition",
                    "vdb/vdb1/holders/dm-0",
                ],
                &["vda", "vdb"],
                &[]
            ),
            ["dm-0", "vdb1", "vdb", "vda"],
            "a holder of the second disk's partition"
        );
    }

    /// A name in another disk's directory is taken for its partition, one in
    /// its own isn't.  Of two disks that have the name, the first one's counts.
    #[test]
    fn a_disk_in_a_disks_directory() {
        // autorewritten
        let files = [
            "dev/vda",
            "dev/vdb",
            "vda/vdb/holders/dm-1",
            "vdb/holders/dm-2",
            "vda/vda/holders/dm-3",
            "vda/holders/dm-4",
        ];
        assert_eq!(
            found(&files, &["vda", "vdb"], &[]),
            ["dm-1", "dm-4", "vdb", "vda"]
        );
        let twice = [
            "dev/vda",
            "dev/vdb",
            "vda/p1/partition",
            "vda/p1/holders/dm-1",
            "vdb/p1/partition",
            "vdb/p1/holders/dm-2",
        ];
        assert_eq!(
            found(&twice, &["vdb", "vda"], &[]),
            ["dm-2", "vda", "p1", "vdb"]
        );
    }

    /// From the file systems' devices down: slaves of slaves.
    #[test]
    fn devices_under_the_file_systems() {
        // autorewritten
        let stack = [
            "dev/dm-0",
            "dev/dm-1",
            "dev/vda1",
            "dm-0/slaves/dm-1",
            "dm-1/slaves/vda1",
            "dm-1/slaves/vdb1",
            "dm-1/slaves/dm-0",
        ];
        let all = ["dm-0", "dm-1", "vda1", "vdb1"];
        assert_eq!(found(&stack, &[], &["/dev/mapper/root"]), all);
        assert_eq!(found(&stack, &[], &["/dev/dm-0"]), all);
        assert_eq!(found(&stack, &[], &["/dev/disk/x/vda1"]), ["vda1"]);
        assert!(
            found(
                &stack,
                &[],
                &[
                    "",
                    "tmpfs",
                    "tank/vda1",
                    "vda1",
                    "/devs/vda1",
                    "/dev/",
                    "/dev/gone",
                    "/dev/mapper/gone"
                ]
            )
            .is_empty(),
            "sources that are no device"
        );
        assert_eq!(
            found(
                &stack[..3],
                &[],
                &["/dev/dm-0", "/dev/dm-1", "/dev/mapper/root"]
            ),
            ["dm-1", "dm-0"],
            "a source given twice counts where it's last"
        );
    }

    /// Both ways: what the disks led to keeps its place; an array's member on
    /// another disk comes before all of that.
    #[test]
    fn devices_on_and_under() {
        // autorewritten
        let files = [
            "dev/vda",
            "dev/md0",
            "dev/sdz1",
            "vda/vda1/partition",
            "vda/vda1/holders/md0",
            "md0/slaves/vda1",
            "md0/slaves/vdb1",
        ];
        assert_eq!(
            found(&files, &["vda"], &["/dev/sdz1", "/dev/md0"]),
            ["sdz1", "vdb1", "md0", "vda1", "vda"]
        );
    }

    // ---- The flushers ----

    /// The kernel only for the running system: `Inert` finds no fault even
    /// with a path that isn't there.
    #[test]
    fn a_tests_tree_is_never_flushed() {
        // autorewritten
        let tree = Tree::new("settle-for-sys");
        let gone = tree.p("/gone");
        let of = |root: &Path| for_sys(&Sys::new(root, Box::new(FakeRunner::default()), true));
        let inert = of(tree.root());
        assert!(inert.syncfs(&gone).is_ok());
        assert!(inert.fsync_dev(&gone).unwrap());
        inert.sync_all();
        #[cfg(target_os = "linux")]
        {
            let real = of(Path::new("/"));
            assert!(real.syncfs(&gone).is_err());
            assert!(!real.fsync_dev(&gone).unwrap());
        }
    }

    /// The real one, on a file of ours and on /proc, which has no disk: a file
    /// there takes no fsync (EINVAL), and that's no failure.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_kernels_answers() {
        let tree = Tree::new("settle-real");
        tree.file("/dev/vda", "x");
        assert!(Real.syncfs(Path::new("/proc")).is_ok());
        let e = Real.syncfs(&tree.p("/gone")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        assert!(Real.fsync_dev(&tree.p("/dev/vda")).unwrap());
        assert!(Real.fsync_dev(Path::new(MOUNTINFO)).unwrap());
        assert!(!Real.fsync_dev(&tree.p("/dev/gone")).unwrap());
    }
}
