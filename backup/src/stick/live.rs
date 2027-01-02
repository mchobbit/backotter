//! The machine's `Media`, as root in the tool's own mount namespace:
//! - `/sys`, `/dev` and `/proc` as bko-holt reads them (a partition is read
//!   as a device), and statvfs for the free space;
//! - `mount` and `umount`, at the tool's own folders only: `ISO_DIR` for
//!   partition 1's ISO 9660, `CONFIG_DIR` for the config partition;
//! - `fsck.vfat` and `mkfs.vfat` (dosfstools);
//! - the terminal, for `stick repair`'s YES and `stick write`'s ERASE;
//! - for `stick write`, a whole disk: unmounted in every namespace that counts
//!   (`nsenter`), taken (an flock and `O_EXCL`), its table read again
//!   (`blockdev`), and its partitions' devices asked for where they lack;
//! - for `stick update`, a partition 3 in a file (`FILE_DIR`, by a loop device
//!   that goes with its mount), and a stick's backups, read-only
//!   (`BACKUPS_DIR`).

use super::find::Disk;
use super::raw::Taken;
use super::{Media, SMALL_MAX};
use bko_holt::mounts::parse_mountinfo;
use bko_holt::sys::Sys;
use std::fs::File;
use std::io::{BufRead, IsTerminal as _, Seek as _, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// A unit test never starts a real tool or makes a real folder.
#[cfg(not(test))]
use crate::{
    state::ensure_dir,
    tool::{system, which},
};
#[cfg(test)]
use tests::fake::{ensure_dir, system, which};

/// Where partition 1's ISO 9660 is mounted to read the marker.
pub const ISO_DIR: &str = "/run/bko-backup/stick-iso";
/// Where the config partition is mounted.
pub const CONFIG_DIR: &str = "/run/bko-backup/stick";
/// Where a partition 3 that is made in a file is mounted.
pub const FILE_DIR: &str = "/run/bko-backup/stick-file";
/// Where a stick's backups are mounted, never to be written.
pub const BACKUPS_DIR: &str = "/run/bko-backup/stick-backups";
/// The marker's path on the ISO 9660.
pub const MARKER: &str = ".disk/backotter.json";

/// bko-holt's options to write the config partition (holt/src/stick/boot.rs).
pub const RW_OPTIONS: &str = "flush,nosuid,nodev,noexec";
/// The options to read it, and for the ISO 9660.
pub const RO_OPTIONS: &str = "ro,nosuid,nodev,noexec";

/// The longest a `mount` or `umount` may take.
const MOUNT_TIME: Duration = Duration::from_secs(60);
/// The longest an `fsck.vfat` or `mkfs.vfat` may take.
const FSCK_TIME: Duration = Duration::from_secs(600);
/// How long a lock, a table read again or its partitions are waited for.
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Live {
    sys: Sys,
    /// Where the config partition is mounted, while it is.
    mounted: Option<PathBuf>,
    /// Whether the backups are mounted.
    backups: bool,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            sys: Sys::host(),
            mounted: None,
            backups: false,
        }
    }
}

/// Whether DEV may be given to a tool: `/dev/` and a kernel name, no more.
fn dev_ok(dev: &str) -> Result<(), String> {
    let in_name = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    match dev.strip_prefix("/dev/") {
        Some(name) if !name.is_empty() && name.bytes().all(in_name) => Ok(()),
        _ => Err(format!("{dev:?} isn't a device's path")),
    }
}

/// DEV mounted at AT, a folder of the tool's own (made when missing).
fn mount(dev: &str, fstype: &str, opts: &str, at: &str) -> Result<(), String> {
    // autorewritten
    dev_ok(dev)?;
    mount_any(dev, fstype, opts, at)
}

/// `mount` of DEV, a device or the path of an image file.
fn mount_any(dev: &str, fstype: &str, opts: &str, at: &str) -> Result<(), String> {
    ensure_dir(Path::new(at))?;
    let args = ["-t", fstype, "-o", opts, "--", dev, at];
    let o = system("mount", &args, MOUNT_TIME)?;
    if o.ok() {
        Ok(())
    } else {
        Err(o.why(&crate::tool::shown("mount", &args)))
    }
}

/// The mount at AT taken away. When `umount` ran and failed, the mount is
/// detached lazily, and the error still given.
fn umount(at: &str) -> Result<(), String> {
    // autorewritten
    let args = ["--", at];
    let o = system("umount", &args, MOUNT_TIME)?;
    if o.ok() {
        return Ok(());
    }
    // Detached, so that the folder is free for the next: the mount is in
    // the tool's namespace and goes with it.
    let _ = system("umount", &["-l", "--", at], MOUNT_TIME);
    Err(o.why(&crate::tool::shown("umount", &args)))
}

/// The first of NAMES installed.
fn first_of(names: &[&'static str]) -> Result<&'static str, String> {
    names
        .iter()
        .copied()
        .find(|name| which(name).is_some())
        .ok_or_else(|| format!("{} isn't installed (dosfstools)", names.join(" or ")))
}

/// The marker on the ISO 9660 mounted at ISO; None when it can't be looked
/// at, whatever the error: as a rule there is no such file.
fn read_marker(iso: &Path) -> Result<Option<String>, String> {
    // autorewritten
    let path = iso.join(MARKER);
    let Ok(md) = std::fs::metadata(&path) else {
        return Ok(None);
    };
    if md.len() > SMALL_MAX {
        return Err(format!("/{MARKER} is {} bytes", md.len()));
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("/{MARKER}: {e}"))
}

/// A device number as sysfs writes it (`M:N`), from Linux's `dev_t`: the
/// low 12 bits of M from bit 8 on, the low 8 of N from bit 0 on, and the
/// rest of each higher up.
fn devno_text(d: u64) -> String {
    let major = ((d >> 8) & 0xfff) | ((d >> 32) & !0xfff);
    let minor = (d & 0xff) | ((d >> 12) & !0xff);
    format!("{major}:{minor}")
}

/// Whether MD is a block device's, with the number DEVNO (`M:N`).
fn same_device(md: &std::fs::Metadata, devno: &str) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    if !md.file_type().is_block_device() {
        return Err("isn't a block device".into());
    }
    let now = devno_text(md.rdev());
    if now == devno {
        Ok(())
    } else {
        Err(format!("is now the device {now}, not {devno}"))
    }
}

/// ACT until it works, EVERY so often, for at most `PATIENCE`.
fn patiently<T>(every: Duration, mut act: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let end = Instant::now() + PATIENCE;
    loop {
        match act() {
            Err(_) if Instant::now() + every < end => std::thread::sleep(every),
            done => return done,
        }
    }
}

/// DEV opened (WRITE: to write it too) while nothing else has it: until it is
/// closed, no mount and no holder can.
fn open_alone(dev: &str, write: bool) -> Result<File, String> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt as _;
    // Linux's O_EXCL on a block device: fails (EBUSY) while a mount or
    // a holder has it, whichever namespace mounted it.
    const O_EXCL: i32 = 0o200;
    let opened = File::options()
        .read(true)
        .write(write)
        .custom_flags(O_EXCL)
        .open(dev);
    match opened {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == std::io::ErrorKind::ResourceBusy => Err(
            "is in use: mounted or held, maybe by the desktop or another program's namespace"
                .into(),
        ),
        Err(e) => Err(format!("can't be opened: {e}")),
    }
}

/// Whether the mount table TEXT has a mount at AT.  One that can't be read may
/// have it.
fn may_have(text: Option<String>, at: &str) -> bool {
    text.is_none_or(|text| parse_mountinfo(&text).iter().any(|m| m.target == at))
}

/// Waits until each partition of the disk NAME has its device, at two looks in
/// a row, for at most `PATIENCE`.  PAUSE is called before each look.
///
/// Without udev, one look isn't enough: mdev removes an old partition's device
/// a moment after the table was read again, when the new one of that name has
/// it already, and nothing makes it again.  So one that lacks is asked for.
fn partitions_show(sys: &Sys, name: &str, mut pause: impl FnMut(Duration)) -> Result<(), String> {
    let base = format!("/sys/block/{name}");
    let every = Duration::from_millis(500);
    let mut good = 0;
    pause(every);
    for _ in 0..PATIENCE.as_millis() / every.as_millis() {
        pause(every);
        let mut parts = sys.list(&base);
        parts.retain(|n| sys.exists(&format!("{base}/{n}/partition")));
        let mut all = !parts.is_empty();
        for n in parts {
            if !sys.exists(&format!("/dev/{n}")) {
                all = false;
                // The kernel tells mdev, or udev, of it once more.
                let _ = std::fs::write(sys.p(&format!("{base}/{n}/uevent")), "add");
            }
        }
        good = if all { good + 1 } else { 0 };
        if good == 2 {
            return Ok(());
        }
    }
    Err("its new partitions didn't show".into())
}

/// Writes PROMPT to OUT: whether the line then read from INPUT is WORD.
fn ask_word(prompt: &str, word: &str, input: &mut impl BufRead, out: &mut impl Write) -> bool {
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut line = String::new();
    input.read_line(&mut line).is_ok() && line.trim_end() == word
}

impl Media for Live {
    fn sys(&self) -> &Sys {
        &self.sys
    }

    fn marker(&mut self, dev: &str) -> Result<Option<String>, String> {
        mount(dev, "iso9660", RO_OPTIONS, ISO_DIR)?;
        let read = read_marker(Path::new(ISO_DIR));
        // Taken away whatever the read gave. When both fail, the read's error
        // is the one to tell.
        let off = umount(ISO_DIR);
        let text = read?;
        off?;
        Ok(text)
    }

    fn mount(&mut self, dev: &str, rw: bool) -> Result<PathBuf, String> {
        // autorewritten
        if let Some(at) = &self.mounted {
            return Err(format!("{} is mounted already", at.display()));
        }
        let opts = if rw { RW_OPTIONS } else { RO_OPTIONS };
        mount(dev, "vfat", opts, CONFIG_DIR)?;
        let at = PathBuf::from(CONFIG_DIR);
        self.mounted = Some(at.clone());
        Ok(at)
    }

    fn unmount(&mut self) -> Result<(), String> {
        // Forgotten whatever `umount` gives, so tried once only. One that ran
        // and failed has detached it; one that couldn't be started has not.
        match self.mounted.take() {
            Some(at) => umount(&at.to_string_lossy()),
            None => Ok(()),
        }
    }

    fn mount_file(&mut self, file: &Path) -> Result<PathBuf, String> {
        if let Some(at) = &self.mounted {
            return Err(format!("{} is mounted already", at.display()));
        }
        let path = file.to_str().ok_or("its path isn't text")?;
        // (`loop`: the kernel frees the loop device when the mount goes, and that goes with this
        // program's namespace, however the program ends.)
        mount_any(path, "vfat", &format!("loop,{RW_OPTIONS}"), FILE_DIR)?;
        let at = PathBuf::from(FILE_DIR);
        self.mounted = Some(at.clone());
        Ok(at)
    }

    fn btrfs(&mut self) -> bool {
        let known = |sys: &Sys| {
            let all = sys.read("/proc/filesystems").unwrap_or_default();
            all.lines().any(|l| l.trim() == "btrfs")
        };
        if !known(&self.sys) {
            let _ = system("modprobe", &["-q", "btrfs"], MOUNT_TIME);
        }
        known(&self.sys)
    }

    fn mount_backups(&mut self, d: &Disk, start: u64, bytes: u64) -> Result<PathBuf, String> {
        if self.backups {
            return Err(format!("{BACKUPS_DIR} is mounted already"));
        }
        // Its own device, when the kernel shows it where the table says it is.  A stick whose first
        // table is damaged shows none: then the same bytes of the disk, through a loop device.
        let part = d.parts.iter().find(|p| {
            let at = format!("/sys/block/{}/{}/start", d.name, p.name);
            p.bytes == bytes && self.sys.read_u64(&at) == Some(start / 512)
        });
        let (dev, place) = match part {
            Some(p) => (format!("/dev/{}", p.name), String::new()),
            None => (
                format!("/dev/{}", d.name),
                format!(",loop,offset={start},sizelimit={bytes}"),
            ),
        };
        dev_ok(&dev)?;
        // What was read before the stick was written isn't read again.
        self.sys.flush(&dev);
        let with = |log: &str| format!("{RO_OPTIONS},{log}{place}");
        // (Linux before 5.9 knows the second name only.)
        mount_any(&dev, "btrfs", &with("rescue=nologreplay"), BACKUPS_DIR).or_else(|why| {
            mount_any(&dev, "btrfs", &with("nologreplay"), BACKUPS_DIR).map_err(|_| why)
        })?;
        self.backups = true;
        Ok(BACKUPS_DIR.into())
    }

    fn unmount_backups(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.backups) {
            umount(BACKUPS_DIR)
        } else {
            Ok(())
        }
    }

    fn password(&mut self, prompt: &str) -> Result<Option<crate::setup::ask::Pw>, String> {
        crate::setup::ask::password_or_enter(prompt)
    }

    fn free(&self, at: &Path) -> Option<u64> {
        let (_total, _free, avail) = self.sys.statvfs(&at.to_string_lossy())?;
        Some(avail)
    }

    fn resolve(&self, dev: &str) -> String {
        match std::fs::canonicalize(dev) {
            Ok(path) => path.display().to_string(),
            Err(_) => dev.to_string(),
        }
    }

    fn fsck(&mut self, dev: &str, fix: bool) -> Result<i32, String> {
        // autorewritten
        dev_ok(dev)?;
        let exe = first_of(&["fsck.vfat", "fsck.fat", "dosfsck"])?;
        let how = if fix { "-a" } else { "-n" };
        let o = system(exe, &[how, dev], FSCK_TIME)?;
        match o.end {
            crate::rustic::exec::End::Exit(status) => Ok(status),
            _ => Err(o.why(&format!("{exe} {dev}"))),
        }
    }

    fn mkfs(&mut self, dev: &str, label: &str, serial: &str) -> Result<(), String> {
        // autorewritten
        dev_ok(dev)?;
        let exe = first_of(&["mkfs.vfat", "mkfs.fat", "mkdosfs"])?;
        let args = ["-F", "16", "-n", label, "-i", serial, dev];
        let o = system(exe, &args, FSCK_TIME)?;
        if o.ok() {
            Ok(())
        } else {
            Err(o.why(&crate::tool::shown(exe, &args)))
        }
    }

    fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String> {
        dev_ok(dev)?;
        let md = std::fs::metadata(dev).map_err(|e| format!("can't be looked at: {e}"))?;
        same_device(&md, devno)?;
        open_alone(dev, false).map(drop)
    }

    fn at_terminal(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    fn unmount_for_all(&mut self, at: &str) -> Result<(), String> {
        // The tool's namespace is private: its mount and the system's go one by one.  Not by
        // `umount` above, which detaches lazily what is in use.
        let nsenter = ["-t", "1", "-m", "--", "umount", "--", at];
        for (table, tool, args) in [
            ("/proc/1/mountinfo", "nsenter", &nsenter[..]),
            ("/proc/self/mountinfo", "umount", &nsenter[5..]),
        ] {
            let mounted = || may_have(self.sys.read(table), at);
            if !mounted() {
                continue;
            }
            let o = system(tool, args, MOUNT_TIME)?;
            // Gone all the same: udisks removes its folder once the system's mount is gone, and
            // with it goes ours, maybe just before this `umount`.
            if !o.ok() && mounted() {
                return Err(o.why(&crate::tool::shown(tool, args)));
            }
        }
        Ok(())
    }

    fn take(&mut self, d: &Disk) -> Result<Taken, String> {
        let dev = format!("/dev/{}", d.name);
        dev_ok(&dev)?;
        let the_disk = |file: &File| {
            let md = file
                .metadata()
                .map_err(|e| format!("can't be looked at: {e}"))?;
            same_device(&md, &d.devno)
        };
        let lock = File::options().read(true).write(true).open(&dev);
        let lock = lock.map_err(|e| format!("can't be opened to be written: {e}"))?;
        the_disk(&lock)?;
        // The lock udev takes before it looks at a disk: it, and so the desktop, stays away.
        patiently(Duration::from_millis(200), || {
            let locked = lock.try_lock();
            locked.map_err(|_| "is locked by another program".to_string())
        })?;
        // The kernel may still be ending a mount that was just taken away.
        let mut io = patiently(Duration::from_millis(200), || open_alone(&dev, true))?;
        the_disk(&io)?;
        let bytes = io
            .seek(SeekFrom::End(0))
            .map_err(|e| format!("can't be read: {e}"))?;
        if bytes != d.bytes {
            return Err(format!("is {bytes} bytes now, and was {}", d.bytes));
        }
        let seq = format!("/sys/block/{}/diskseq", d.name);
        Ok(Taken::new(lock, io, dev.into(), bytes, seq.into()))
    }

    fn reread(&mut self, d: &Disk, parts: bool) -> Result<(), String> {
        let dev = format!("/dev/{}", d.name);
        dev_ok(&dev)?;
        // Refused while a program that looked at a partition still has it open.
        patiently(Duration::from_millis(500), || {
            let args = ["--rereadpt", &dev];
            let o = system("blockdev", &args, MOUNT_TIME)?;
            if o.ok() {
                Ok(())
            } else {
                Err(o.why(&crate::tool::shown("blockdev", &args)))
            }
        })?;
        if parts {
            partitions_show(&self.sys, &d.name, std::thread::sleep)
        } else {
            Ok(())
        }
    }

    fn confirm(&mut self, prompt: &str, word: &str) -> bool {
        if !self.at_terminal() {
            return false;
        }
        // Ctrl-C at it ends the program, as at setup's prompts (nothing is
        // written while it waits).
        let _at = crate::setup::ask::at_prompt();
        let input = &mut std::io::stdin().lock();
        // Typed before the question shows, it isn't its answer.
        crate::setup::ask::drop_typed(input)
            && ask_word(prompt, word, input, &mut std::io::stderr())
    }

    fn new_uuid(&mut self) -> Result<String, String> {
        crate::installid::InstallId::new_random().map(|id| id.to_string())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.unmount();
        let _ = self.unmount_backups();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::exec::End;
    use bko_holt::testutil::{TempDir, Tree};
    use fake::{ANSWERS, AT_CALL, Answer, CALLS};

    /// Stand-ins: each call is written down, nothing is run or made.
    pub(super) mod fake {
        use super::*;
        use crate::tool::Out;
        use std::{cell::RefCell, collections::VecDeque};

        /// A tool's end and standard error, or why it didn't start.
        pub(crate) type Answer = Result<(End, &'static str), &'static str>;

        thread_local! {
            /// The calls in order: `ensure_dir /x`, `which mkfs.vfat`,
            /// `60s umount|--|/x`.
            pub(crate) static CALLS: RefCell<Vec<String>> = RefCell::default();
            /// One for each call to come, then `OK`: an `Err` fails an
            /// `ensure_dir`, and is a tool that `which` doesn't find.
            pub(crate) static ANSWERS: RefCell<VecDeque<Answer>> = RefCell::default();
            /// Run once, at the next call.
            pub(crate) static AT_CALL: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
        }

        fn answer(call: String) -> Answer {
            if let Some(act) = AT_CALL.take() {
                act();
            }
            CALLS.with_borrow_mut(|calls| calls.push(call));
            ANSWERS.with_borrow_mut(VecDeque::pop_front).unwrap_or(OK)
        }

        pub(crate) fn ensure_dir(dir: &Path) -> Result<(), String> {
            answer(format!("ensure_dir {}", dir.display()))?;
            Ok(())
        }

        pub(crate) fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
            let (end, stderr) = answer(format!("{timeout:?} {name}|{}", args.join("|")))?;
            Ok(Out {
                end,
                stdout: String::new(),
                stderr: stderr.into(),
            })
        }

        pub(crate) fn which(name: &str) -> Option<PathBuf> {
            answer(format!("which {name}")).ok().map(|_| name.into())
        }
    }

    const OK: Answer = Ok((End::Exit(0), "a warning"));
    const BUSY: Answer = Ok((End::Exit(32), "busy"));
    const NONE: Answer = Err("none");

    const DEV: &str = "/dev/sdz3";
    const NO_DEV: &str = "/dev/../sdz3";
    const NOT_A_PATH: &str = r#""/dev/../sdz3" isn't a device's path"#;

    /// ACT on a new `Live` gives WANT, and it and the drop after it make
    /// CALLS, when these get ANSWERS.
    #[track_caller]
    fn check<T: PartialEq + std::fmt::Debug>(
        answers: &[Answer],
        act: impl FnOnce(&mut Live) -> Result<T, String>,
        want: Result<T, &str>,
        calls: &[&str],
    ) {
        // autorewritten
        ANSWERS.set(answers.to_vec().into());
        let gave = act(&mut Live::default());
        let called = CALLS.take();
        let want = want.map_err(String::from);
        assert_eq!(gave, want, "what it gave, answered {answers:?}");
        assert_eq!(called, calls, "what it called, answered {answers:?}");
    }

    #[test]
    fn device_paths() {
        for ok in "sdc3 nvme1n1p3 mmcblk0p3 loop7p3 dm-0 A_z".split(' ') {
            assert_eq!(dev_ok(&format!("/dev/{ok}")), Ok(()), "{ok}");
        }
        let others = "|sdc3|/dev/|/dev//sdc|/dev/../sda|/dev/sd c|/dev/sdc\n|/dev/sd.c|/dev/\u{e9}|/DEV/sdc|-o/dev/sdc";
        for no in others.split('|') {
            assert_eq!(dev_ok(no), Err(format!("{no:?} isn't a device's path")));
        }
    }

    #[test]
    fn device_numbers() {
        assert_eq!(devno_text(0x0823), "8:35");
        assert_eq!(devno_text(0x1_fff1_0301), "259:2096897", "both parts of N");
        assert!(devno_text(1 << 44).starts_with("4096:"), "both parts of M");
    }

    #[test]
    fn the_config_partition_mounted_and_taken_away() {
        // autorewritten
        let make = "ensure_dir /run/bko-backup/stick";
        let write =
            "60s mount|-t|vfat|-o|flush,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick";
        let read = "60s mount|-t|vfat|-o|ro,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick";
        let off = "60s umount|--|/run/bko-backup/stick";
        let detach = "60s umount|-l|--|/run/bko-backup/stick";
        let at = Ok(PathBuf::from("/run/bko-backup/stick"));
        check(&[], |l| l.mount(DEV, false), at, &[make, read, off]);
        let mount = |live: &mut Live| live.mount(DEV, true);
        let twice = |l: &mut Live| mount(l).and_then(|_| mount(l));
        let why = "/run/bko-backup/stick is mounted already";
        check(&[], twice, Err(why), &[make, write, off]);

        let why = "`mount -t vfat -o flush,nosuid,nodev,noexec -- /dev/sdz3 /run/bko-backup/stick` exited 32: busy";
        check(&[OK, BUSY], mount, Err(why), &[make, write]);
        check(&[NONE], mount, Err("none"), &[make]);
        check(&[], |l| l.mount(NO_DEV, true), Err(NOT_A_PATH), &[]);

        // Tried once, failed or not: the drop finds nothing mounted.
        let unmount = |l: &mut Live| mount(l).and_then(|_| l.unmount());
        check(&[], Live::unmount, Ok(()), &[]);
        check(&[], unmount, Ok(()), &[make, write, off]);
        check(&[OK, OK, NONE], unmount, Err("none"), &[make, write, off]);
        let why = "`umount -- /run/bko-backup/stick` exited 32: busy";
        let all = [make, write, off, detach];
        check(&[OK, OK, BUSY], unmount, Err(why), &all);
        check(&[OK, OK, BUSY, NONE], unmount, Err(why), &all);
    }

    #[test]
    fn a_partition_in_a_file_mounted_by_a_loop_device() {
        let file = |l: &mut Live| l.mount_file(Path::new("/var/p3.img"));
        let calls = [
            "ensure_dir /run/bko-backup/stick-file",
            "60s mount|-t|vfat|-o|loop,flush,nosuid,nodev,noexec|--|/var/p3.img|/run/bko-backup/stick-file",
            "60s umount|--|/run/bko-backup/stick-file",
        ];
        check(&[], file, Ok(FILE_DIR.into()), &calls);
        let gone = |l: &mut Live| file(l).and_then(|_| l.unmount());
        check(&[], gone, Ok(()), &calls);
        check(&[OK, NONE], file, Err("none"), &calls[..2]);
        let twice = |l: &mut Live| file(l).and_then(|_| l.mount(DEV, true));
        let why = "/run/bko-backup/stick-file is mounted already";
        check(&[], twice, Err(why), &calls);
    }

    /// Never to be written, and its log never replayed.
    #[test]
    fn the_backups_mounted_read_only() {
        let t = Tree::new("bko-backup-live");
        t.file("/sys/block/sdz/sdz4/start", "8192\n");
        let disk = Disk {
            name: "sdz".into(),
            devno: "8:0".into(),
            bytes: 1 << 30,
            model: None,
            serial: None,
            removable: true,
            usb: true,
            parts: vec![super::super::find::Part {
                name: "sdz4".into(),
                number: 4,
                devno: "8:4".into(),
                bytes: 1 << 20,
            }],
            in_use: Vec::new(),
            mounted: Vec::new(),
        };
        let mount = |start: u64, bytes: u64| {
            let (disk, root) = (disk.clone(), t.root().to_path_buf());
            move |l: &mut Live| {
                l.sys = Sys::sysroot(&root, true);
                l.mount_backups(&disk, start, bytes)
            }
        };
        let make = "ensure_dir /run/bko-backup/stick-backups";
        let to = "/run/bko-backup/stick-backups";
        let call = |dev: &str, log: &str, more: &str| {
            format!("60s mount|-t|btrfs|-o|ro,nosuid,nodev,noexec,{log}{more}|--|{dev}|{to}")
        };
        let off = format!("60s umount|--|{to}");
        let (new, old) = ("rescue=nologreplay", "nologreplay");
        let at = || Ok(PathBuf::from(BACKUPS_DIR));
        let own = call("/dev/sdz4", new, "");
        check(&[], mount(8192 * 512, 1 << 20), at(), &[make, &own, &off]);
        // An older Linux.
        let older = call("/dev/sdz4", old, "");
        let calls = [make, &own, make, &older, &off];
        check(&[OK, BUSY], mount(8192 * 512, 1 << 20), at(), &calls);
        let both = [OK, Err("first"), OK, Err("second")];
        check(&both, mount(8192 * 512, 1 << 20), Err("first"), &calls[..4]);
        // No device that is where the table says: the disk's own bytes.
        for (start, bytes) in [(4096 * 512, 1 << 20), (8192 * 512, 1 << 19)] {
            let more = format!(",loop,offset={start},sizelimit={bytes}");
            let disk = call("/dev/sdz", new, &more);
            check(&[], mount(start, bytes), at(), &[make, &disk, &off]);
        }
    }

    #[test]
    fn whether_linux_has_btrfs() {
        let t = Tree::new("bko-backup-live");
        t.file("/proc/filesystems", "nodev\tsysfs\n\text4\n");
        let root = t.root().to_path_buf();
        let asked = |l: &mut Live| {
            l.sys = Sys::sysroot(&root, true);
            Ok(l.btrfs())
        };
        let load = ["60s modprobe|-q|btrfs"];
        check(&[], asked, Ok(false), &load);
        // It comes with its module.
        let p = t.p("/proc/filesystems");
        AT_CALL.set(Some(Box::new(move || {
            std::fs::write(p, "\tbtrfs\n").unwrap();
        })));
        check(&[], asked, Ok(true), &load);
        check(&[], asked, Ok(true), &[]);
    }

    /// What `marker` calls when no call fails.
    const ISO: [&str; 3] = [
        "ensure_dir /run/bko-backup/stick-iso",
        "60s mount|-t|iso9660|-o|ro,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick-iso",
        "60s umount|--|/run/bko-backup/stick-iso",
    ];

    /// Nothing is mounted over the fakes, so there is no marker to read.
    #[test]
    fn the_iso_mounted_only_to_read_the_marker() {
        let marker = |live: &mut Live| live.marker(DEV);
        check(&[], marker, Ok(None), &ISO);
        check(&[OK, OK, NONE], marker, Err("none"), &ISO);
        // The mount fails: no umount.
        check(&[OK, NONE], marker, Err("none"), &ISO[..2]);
    }

    #[test]
    fn fsck_gives_the_exit_status() {
        // autorewritten
        let fsck = |live: &mut Live| live.fsck(DEV, true);
        let [vfat, fat, dos] = ["which fsck.vfat", "which fsck.fat", "which dosfsck"];
        let fix = [vfat, "600s fsck.vfat|-a|/dev/sdz3"];
        check(&[OK, BUSY], fsck, Ok(32), &fix);
        check(&[OK, NONE], fsck, Err("none"), &fix);
        let look = [vfat, "600s fsck.vfat|-n|/dev/sdz3"];
        check(&[], |l| l.fsck(DEV, false), Ok(0), &look);
        check(&[], |l| l.fsck(NO_DEV, true), Err(NOT_A_PATH), &[]);

        let why = "fsck.vfat or fsck.fat or dosfsck isn't installed (dosfstools)";
        check(&[NONE; 3], fsck, Err(why), &[vfat, fat, dos]);
        let killed = Ok((End::Signal(9), "oops"));
        let why = "`fsck.vfat /dev/sdz3` was killed by signal 9: oops";
        check(&[OK, killed], fsck, Err(why), &fix);
    }

    #[test]
    fn mkfs_with_the_first_tool_there() {
        // autorewritten
        let mkfs = |live: &mut Live| live.mkfs(DEV, "BKO CONF", "1234abcd");
        let [vfat, fat, dos] = ["which mkfs.vfat", "which mkfs.fat", "which mkdosfs"];
        let run = "600s mkfs.fat|-F|16|-n|BKO CONF|-i|1234abcd|/dev/sdz3";
        check(&[NONE], mkfs, Ok(()), &[vfat, fat, run]);
        check(&[NONE, OK, NONE], mkfs, Err("none"), &[vfat, fat, run]);
        let why = "`mkfs.fat -F 16 -n BKO CONF -i 1234abcd /dev/sdz3` exited 32: busy";
        check(&[NONE, OK, BUSY], mkfs, Err(why), &[vfat, fat, run]);
        let why = "mkfs.vfat or mkfs.fat or mkdosfs isn't installed (dosfstools)";
        check(&[NONE; 3], mkfs, Err(why), &[vfat, fat, dos]);
        check(&[], |l| l.mkfs(NO_DEV, "", ""), Err(NOT_A_PATH), &[]);
    }

    #[test]
    fn a_marker_is_a_small_text() {
        // autorewritten
        let iso = TempDir::new("bko-backup-live");
        assert_eq!(read_marker(iso.path()), Ok(None), "no file");
        std::fs::create_dir(iso.path().join(".disk")).unwrap();
        let read = |bytes: &[u8]| {
            std::fs::write(iso.path().join(".disk/backotter.json"), bytes).unwrap();
            read_marker(iso.path())
        };
        assert_eq!(read(b" {}\n"), Ok(Some(" {}\n".into())));
        let most = " ".repeat(65536);
        assert!(read(most.as_bytes()) == Ok(Some(most)), "65536 bytes");
        let why = "/.disk/backotter.json is 65537 bytes";
        assert_eq!(read(" ".repeat(65537).as_bytes()), Err(why.into()));
        let why = read(b"\xff").unwrap_err();
        assert!(why.starts_with("/.disk/backotter.json: "), "{why}");
    }

    #[test]
    fn only_a_block_device_is_claimed() {
        // autorewritten
        check(&[], |l| l.claim(NO_DEV, "1:3"), Err(NOT_A_PATH), &[]);
        // /dev/null has this number, as a character device.
        let why = Err("isn't a block device");
        check(&[], |l| l.claim("/dev/null", "1:3"), why, &[]);
        let why = Live::default().claim("/dev/bko-none", "1:3").unwrap_err();
        assert!(why.starts_with("can't be looked at: "), "{why}");
        let why = open_alone("/none/such", false).unwrap_err();
        assert!(why.starts_with("can't be opened: "), "{why}");
        // A folder opens to be read, not to be written or made.
        assert!(open_alone("/", false).is_ok());
        let why = open_alone("/", true).unwrap_err();
        assert!(why.starts_with("can't be opened: "), "{why}");
    }

    /// A disk that isn't there, or is another, is never taken.
    #[test]
    fn only_the_disk_that_was_found_is_taken() {
        let disk = |name: &str, devno: &str| Disk {
            name: name.into(),
            devno: devno.into(),
            bytes: 0,
            model: None,
            serial: None,
            removable: true,
            usb: true,
            parts: Vec::new(),
            in_use: Vec::new(),
            mounted: Vec::new(),
        };
        let why = |d: &Disk| Live::default().take(d).err().unwrap();
        assert_eq!(why(&disk("../sdz3", "8:0")), NOT_A_PATH);
        let none = why(&disk("bko-none", "8:0"));
        assert!(
            none.starts_with("can't be opened to be written: "),
            "{none}"
        );
        // /dev/null has this number, as a character device.
        assert_eq!(why(&disk("null", "1:3")), "isn't a block device");

        // The table is read again, tried twice; no partition to wait for.
        let reread = |parts| move |l: &mut Live| l.reread(&disk("sdz", "8:0"), parts);
        let run = "60s blockdev|--rereadpt|/dev/sdz";
        check(&[], reread(false), Ok(()), &[run]);
        check(&[BUSY, OK], reread(false), Ok(()), &[run, run]);
        check(
            &[],
            reread(true),
            Err("its new partitions didn't show"),
            &[run],
        );
        check(
            &[],
            |l| l.reread(&disk("../sdz3", ""), true),
            Err(NOT_A_PATH),
            &[],
        );
    }

    /// `/` is in this namespace's table.  The system's can be read by root
    /// alone, and has it too.
    #[test]
    fn unmounted_in_both_namespaces_never_lazily() {
        let (all, ours) = ("60s nsenter|-t|1|-m|--|umount|--|/", "60s umount|--|/");
        let off = |l: &mut Live| l.unmount_for_all("/");
        check(&[], off, Ok(()), &[all, ours]);
        let why = "`nsenter -t 1 -m -- umount -- /` exited 32: busy";
        check(&[BUSY], off, Err(why), &[all]);
        let why = "`umount -- /` exited 32: busy";
        check(&[OK, BUSY], off, Err(why), &[all, ours]);
    }

    /// udisks removes its folder when the system's mount goes, and our mount
    /// with it: `umount` fails, but nothing is mounted any more.
    #[test]
    fn a_failed_umount_counts_only_while_the_place_is_mounted() {
        let table = |targets: &[&str]| -> String {
            let line = |at: &&str| format!("40 1 8:17 / {at} rw - vfat /dev/sdb1 rw\n");
            targets.iter().map(line).collect()
        };
        let why = "`umount -- /media/A` exited 32: busy";
        for (after, want) in [
            (Some(table(&["/media/B", "/media/A/B"])), Ok(())),
            (Some(table(&["/media/B", "/media/A"])), Err(why)),
            (None, Err(why)),
        ] {
            let tree = Tree::new("bko-backup-umount");
            tree.file("/proc/1/mountinfo", table(&["/media/B"]))
                .file("/proc/self/mountinfo", table(&["/media/B", "/media/A"]));
            let ours = tree.p("/proc/self/mountinfo");
            let off = |l: &mut Live| {
                l.sys = Sys::sysroot(tree.root(), true);
                AT_CALL.set(Some(Box::new(move || match after {
                    Some(text) => std::fs::write(ours, text).unwrap(),
                    None => std::fs::remove_file(ours).unwrap(),
                })));
                l.unmount_for_all("/media/A")
            };
            check(&[BUSY], off, want, &["60s umount|--|/media/A"]);
        }
    }

    /// As with mdev: a device goes after the first look, and comes back only
    /// when it is asked for.
    #[test]
    fn a_partition_shows_when_its_device_stays() {
        let tree = Tree::new("bko-backup-nodes");
        let sys = Sys::sysroot(tree.root(), true);
        let uevent = |n: &str| tree.p(&format!("/sys/block/sdz/{n}/uevent"));
        let asked = |n: &str| std::fs::read_to_string(uevent(n)).unwrap() == "add";
        // What it gives, with ACT done before each look (1, 2, ...); and the looks.
        let show = |act: &dyn Fn(u32)| {
            let mut pauses = 0;
            let gave = partitions_show(&sys, "sdz", |_| {
                pauses += 1;
                if pauses > 1 {
                    act(pauses - 1);
                }
            });
            (gave, pauses - 1)
        };
        let no = || Err("its new partitions didn't show".to_string());
        tree.file("/sys/block/sdz/size", "1")
            .dir("/sys/block/sdz/queue");
        assert_eq!(show(&|_| ()), (no(), 20), "no partition");

        for n in ["sdz1", "sdz3"] {
            tree.file(&format!("/sys/block/sdz/{n}/partition"), "1")
                .file(&format!("/sys/block/sdz/{n}/uevent"), "")
                .file(&format!("/dev/{n}"), "");
        }
        assert_eq!(show(&|_| ()), (Ok(()), 2), "there at two looks");
        assert!(!asked("sdz1") && !asked("sdz3"), "asked for in vain");

        let node = tree.p("/dev/sdz3");
        let mdev = |look| {
            if look == 2 {
                std::fs::remove_file(&node).unwrap();
            } else if asked("sdz3") {
                std::fs::write(&node, "").unwrap();
            }
        };
        assert_eq!(show(&mdev), (Ok(()), 4), "gone at the second look");
        assert!(
            asked("sdz3") && !asked("sdz1"),
            "only what lacks is asked for"
        );

        std::fs::remove_file(&node).unwrap();
        assert_eq!(show(&|_| ()), (no(), 20), "one that never comes");
    }

    #[test]
    fn only_yes_is_yes() {
        let said = |mut typed: &[u8]| ask_word("Sure? ", "YES", &mut typed, &mut Vec::new());
        for yes in [&b"YES\n"[..], b"YES \r\n", b"YES", b"YES\nno\n"] {
            assert!(said(yes), "{:?}", yes.escape_ascii().to_string());
        }
        for no in [
            &b"yes\n"[..],
            b"ERASE\n",
            b"YES!",
            b" YES",
            b"\nYES\n",
            b"YES\xff\n",
        ] {
            assert!(!said(no), "{:?}", no.escape_ascii().to_string());
        }
    }

    /// The prompt itself comes back as the line typed, but only when all of
    /// it is out before the line is read.
    #[test]
    fn the_prompt_is_out_before_the_answer_is_read() {
        let (out, back) = std::os::unix::net::UnixStream::pair().unwrap();
        // Nothing there yet is an error, not a wait.
        back.set_nonblocking(true).unwrap();
        let mut out = std::io::BufWriter::new(out);
        let yes = ask_word("YES\n", "YES", &mut std::io::BufReader::new(back), &mut out);
        assert!(yes, "read before the prompt was out");
    }

    /// `confirm` at a pseudo-terminal: this test runs itself again there.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_what_is_typed_after_the_question_answers_it() {
        use std::io::Read as _;
        const CHILD: &str = "BKO_BACKUP_CONFIRM_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let yes = Live::default().confirm("Sure? ", "ERASE");
            return println!("answer: {yes}");
        }
        for (typed, shown, yes) in [
            (&b"no\n"[..], true, false),
            (b"ERASE\n", true, true),
            // The question goes to a file: not asked, whatever is typed.
            (b"ERASE\n", false, false),
        ] {
            let (mut person, tty) = crate::setup::ask::tests::echo::pty();
            person.write_all(b"ERASE\n").unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.env(CHILD, "1").args(["--exact", "--nocapture"]);
            child.arg("stick::live::tests::only_what_is_typed_after_the_question_answers_it");
            child.stdin(tty.try_clone().unwrap());
            child.stdout(std::process::Stdio::piped());
            if shown {
                child.stderr(tty.try_clone().unwrap());
            } else {
                child.stderr(std::process::Stdio::null());
            }
            let mut child = child.spawn().unwrap();
            let (mut screen, mut b) = (Vec::new(), [0; 64]);
            while shown && !String::from_utf8_lossy(&screen).contains("Sure? ") {
                let n = person.read(&mut b).unwrap();
                screen.extend(&b[..n]);
            }
            person.write_all(typed).unwrap();
            while child.try_wait().unwrap().is_none() {
                std::thread::sleep(Duration::from_millis(50));
                if !shown {
                    person.write_all(typed).unwrap();
                }
            }
            let out = child.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(said.contains(&format!("answer: {yes}")), "{yes}: {said}");
        }
    }

    #[test]
    fn small_answers() {
        // autorewritten
        let mut live = Live::default();
        assert_eq!(live.resolve("/proc/self/root/usr"), "/usr", "a link");
        assert_eq!(live.resolve("/none/../usr"), "/none/../usr", "as given");
        // Others write there: asked until two answers agree.
        let avail = || live.sys().statvfs("/usr").unwrap().2;
        let agree = (0..1000).any(|_| live.free(Path::new("/usr")) == Some(avail()));
        assert!(agree, "not the bytes available");
        assert_eq!(live.free(Path::new("/none")), None);
        let [a, b] = [live.new_uuid().unwrap(), live.new_uuid().unwrap()];
        assert!(crate::installid::is_uuid(&a) && a != b, "{a} {b}");
        assert_eq!(a, a.to_lowercase());
    }

    /// A marker's file under `/run`, and `confirm` with no terminal: this
    /// test runs itself again, as `/live-test`, in a box with an empty root,
    /// no devices and nothing of the machine's but its programs.
    #[test]
    fn in_a_box() {
        // autorewritten
        if std::env::args().next().as_deref() == Some("/live-test") {
            return boxed();
        }
        let test = std::env::current_exe().unwrap();
        let bwrap = |run: &str| {
            let options = "--unshare-all --dir /run/bko-backup/stick-iso/.disk --ro-bind /usr /usr \
                --ro-bind-try /lib /lib --ro-bind-try /lib64 /lib64 --ro-bind";
            let mut bwrap = std::process::Command::new("bwrap");
            bwrap.args(options.split(' ')).arg(&test).arg("/live-test");
            bwrap.args(run.split(' ')).output()
        };
        let empty = bwrap("/usr/bin/true");
        if !empty.as_ref().is_ok_and(|o| o.status.success()) {
            return eprintln!("no box here, so not tested in one: {empty:?}");
        }
        let said = format!("{:?}", bwrap("/live-test stick::live::tests::in_a_box"));
        assert!(said.contains(" 1 passed"), "failed, or no test: {said}");
        assert!(!said.contains("Sure?"), "asked without a terminal: {said}");
    }

    /// `in_a_box`'s part in the box: an ordinary file is the marker.
    fn boxed() {
        // autorewritten
        assert!(
            !Live::default().confirm("Sure? ", "YES"),
            "yes without a terminal"
        );
        let marker = |live: &mut Live| live.marker(DEV);
        let file = "/run/bko-backup/stick-iso/.disk/backotter.json";
        std::fs::write(file, "{}").unwrap();
        check(&[], marker, Ok(Some("{}".into())), &ISO);
        // The read's error is said, not the umount's.
        std::fs::write(file, " ".repeat(65537)).unwrap();
        let why = "/.disk/backotter.json is 65537 bytes";
        check(&[OK, OK, NONE], marker, Err(why), &ISO);
    }
}
