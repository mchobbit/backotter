//! The machine's `Media`, as root in the tool's own mount namespace:
//! - `/sys`, `/dev` and `/proc` as bko-holt reads them (a partition is read
//!   as a device), and statvfs for the free space;
//! - `mount` and `umount`, at the tool's own folders only: `ISO_DIR` for
//!   partition 1's ISO 9660, `CONFIG_DIR` for the config partition;
//! - `fsck.vfat` and `mkfs.vfat` (dosfstools);
//! - the terminal, for `stick repair`'s YES.

use super::{Media, SMALL_MAX};
use bko_holt::sys::Sys;
use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

pub struct Live {
    sys: Sys,
    /// Where the config partition is mounted, while it is.
    mounted: Option<PathBuf>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            sys: Sys::host(),
            mounted: None,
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

/// Whether nothing else has DEV: opened exclusively and closed again.
fn open_alone(dev: &str) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt as _;
    // Linux's O_EXCL on a block device: fails (EBUSY) while a mount or
    // a holder has it, whichever namespace mounted it.
    const O_EXCL: i32 = 0o200;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_EXCL)
        .open(dev);
    match opened {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::ResourceBusy => Err(
            "is in use: mounted or held, maybe by the desktop or another program's namespace"
                .into(),
        ),
        Err(e) => Err(format!("can't be opened: {e}")),
    }
}

/// Writes PROMPT to OUT: whether the line then read from INPUT is `YES`.
fn ask_yes(prompt: &str, input: &mut impl BufRead, out: &mut impl Write) -> bool {
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut line = String::new();
    input.read_line(&mut line).is_ok() && line.trim_end() == "YES"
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
            Some(_) => umount(CONFIG_DIR),
            None => Ok(()),
        }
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
        open_alone(dev)
    }

    fn confirm(&mut self, prompt: &str) -> bool {
        if !std::io::stdin().is_terminal() {
            return false;
        }
        // Ctrl-C at it ends the program, as at setup's prompts (nothing is
        // written while it waits).
        let _at = crate::setup::ask::at_prompt();
        ask_yes(prompt, &mut std::io::stdin().lock(), &mut std::io::stderr())
    }

    fn new_uuid(&mut self) -> Result<String, String> {
        crate::installid::InstallId::new_random().map(|id| id.to_string())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.unmount();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stand-ins: each call is written down, nothing is run or made.
    #[allow(
        dead_code,
        clippy::unnecessary_wraps,
        reason = "for any test to set; the real ones' signatures"
    )]
    pub(super) mod fake {
        use crate::{rustic::exec::End, tool::Out};
        use std::cell::RefCell;
        use std::collections::VecDeque;
        use std::path::{Path, PathBuf};
        use std::time::Duration;

        #[derive(Default)]
        pub(crate) struct Fake {
            /// The calls in order: `ensure_dir "/x"`, `which "mkfs.vfat"`,
            /// `system "umount" ["--", "/x"] 60s`.
            pub(crate) calls: Vec<String>,
            /// Why `ensure_dir` fails.
            pub(crate) no_dir: Option<String>,
            /// The end and standard error of each `system` to come; then
            /// `Exit(0)`.
            pub(crate) ends: VecDeque<(End, String)>,
            /// The names `which` finds.
            pub(crate) installed: Vec<&'static str>,
        }

        thread_local! {
            pub(crate) static FAKE: RefCell<Fake> = RefCell::default();
        }

        pub(crate) fn ensure_dir(dir: &Path) -> Result<(), String> {
            FAKE.with_borrow_mut(|f| {
                f.calls.push(format!("ensure_dir {dir:?}"));
                f.no_dir.clone().map_or(Ok(()), Err)
            })
        }

        pub(crate) fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
            FAKE.with_borrow_mut(|f| {
                f.calls
                    .push(format!("system {name:?} {args:?} {timeout:?}"));
                let (end, stderr) = f.ends.pop_front().unwrap_or((End::Exit(0), String::new()));
                Ok(Out {
                    end,
                    stdout: String::new(),
                    stderr,
                })
            })
        }

        pub(crate) fn which(name: &str) -> Option<PathBuf> {
            FAKE.with_borrow_mut(|f| {
                f.calls.push(format!("which {name:?}"));
                f.installed.contains(&name).then(|| PathBuf::from(name))
            })
        }
    }

    #[test]
    fn device_numbers() {
        // makedev(8, 35) and makedev(259, 1048577).
        assert_eq!(devno_text(0x0823), "8:35");
        let (ma, mi) = (259u64, 1_048_577u64);
        let d = ((ma & 0xfff) << 8) | ((ma & !0xfff) << 32) | (mi & 0xff) | ((mi & !0xff) << 12);
        assert_eq!(devno_text(d), "259:1048577");
    }

    #[test]
    fn device_paths() {
        for ok in [
            "/dev/sdc3",
            "/dev/nvme1n1p3",
            "/dev/mmcblk0p3",
            "/dev/loop7p3",
        ] {
            assert!(dev_ok(ok).is_ok(), "{ok}");
        }
        for no in [
            "sdc3",
            "/dev/",
            "/dev/../sda",
            "/dev/sd c",
            "-o/dev/sdc",
            "/dev/disk/by-id/x",
        ] {
            assert!(dev_ok(no).is_err(), "{no}");
        }
    }
}
