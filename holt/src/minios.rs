//! `MiniOS` 6 (docs/design/minios-native.md): Debian 13 in another shape,
//! told only by /etc/minios-release, as its os-release is Debian 13's
//! verbatim.
//!
//! Installed in native ("Classic") mode it is an ordinary Debian on its own
//! file system, without initramfs-tools (dracut-core, with the package
//! minios-native-dracut) and, on UEFI, without grub-install (its installer
//! copies a signed shim and GRUB onto the ESP): `load/minios.rs`.  Started
//! from its modules (a stick, or a live install on a disk), `/` is an
//! overlay of squashfs files, which no backup of `/` can make again: dump
//! refuses that, as it does the two BIOS installs whose loader load can't
//! put back (`refusal`).

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::sys::Sys;

const RELEASE: &str = "/etc/minios-release";
/// Its `NAME`.
const NAME: &str = "MiniOS Linux";
/// `VERSION`'s first number, of the one release bko-holt knows.
const MAJOR: &str = "6";
/// The package that makes a native install's initramfs with dracut-core,
/// without Debian's `dracut`; no other system has it.
pub(crate) const DRACUT: &str = "minios-native-dracut";
/// The ESP's directory a native install beside another system puts shim and
/// GRUB in.
pub(crate) const ESP_DIR: &str = "EFI/minios";
/// Its GRUB's own small configuration there.
pub(crate) const ESP_GRUB_CFG: &str = "EFI/minios/grub.cfg";

pub(crate) fn is_minios(sys: &Sys) -> bool {
    sys.is_file(RELEASE)
}

/// What /etc/minios-release says, empty when it can't be read; None on any
/// other system.
fn release(sys: &Sys) -> Option<OsRelease> {
    is_minios(sys).then(|| crate::osrel::parse(&sys.read(RELEASE).unwrap_or_default()))
}

/// The dump's `os.minios`, on `MiniOS` only.
pub(crate) fn os_json(sys: &Sys) -> Option<Value> {
    let r = release(sys)?;
    Some(
        Obj::new()
            .set("version", r.get("VERSION"))
            .set("edition", r.get("EDITION"))
            .build(),
    )
}

/// Why dump refuses this `MiniOS` before it looks further, if it does: `/`
/// (in MOUNTED) is a merged view of its modules, or it isn't `MiniOS` 6.
pub(crate) fn unsupported(sys: &Sys, mounted: &[Mount]) -> Option<String> {
    let r = release(sys)?;
    let root = mounted.iter().rfind(|m| m.target == "/");
    if root.is_some_and(|m| matches!(m.fstype.as_str(), "overlay" | "aufs")) {
        return Some("MiniOS started from its modules (a stick, or a live install on a disk) isn't supported: / is a merged view, not a file system on a disk.  Use MiniOS's own session export, or copy the whole device while MiniOS isn't running.  bko-holt supports MiniOS 6 installed in native (Classic) mode".into());
    }
    let version = r.get("VERSION").unwrap_or("");
    let known = r.get("NAME") == Some(NAME) && version.split('.').next() == Some(MAJOR);
    (!known).then(|| {
        format!("{RELEASE} is there, but it doesn't say {NAME} {MAJOR} (NAME=\"{}\", VERSION=\"{version}\"): bko-holt supports MiniOS 6 only, installed in native (Classic) mode", r.get("NAME").unwrap_or(""))
    })
}

/// Why dump refuses report V, if it does: a `MiniOS` without the file that
/// says so, or a native one started by BIOS without GRUB of its own (by
/// EXTLINUX, or by another system's loader).  Its own GRUB is told by what
/// grub-install left, not by the package grub-pc: its installer runs
/// grub-install without that package on a disk partitioned by hand, and
/// installing the package alone writes no boot code.  Where the package list
/// couldn't be read, load refuses the dump.
pub(crate) fn refusal(sys: &Sys, v: &Value) -> Option<String> {
    let packages = v.at(&["boot", "packages"])?.as_object()?;
    let has = |p: &str| packages.iter().any(|(k, _)| k == p);
    let text = |path: &[&str]| v.at(path).and_then(Value::as_str);
    if v.at(&["os", "minios"]).is_none() {
        return has(DRACUT).then(|| {
            format!("the package {DRACUT} is installed, so this is MiniOS, but {RELEASE}, which says its version, isn't there: put that file back (the MiniOS stick has it), then dump again")
        });
    }
    if text(&["firmware", "mode"]) != Some("bios")
        || text(&["boot", "loader", "name"]) == Some("grub")
            && has("grub2-common")
            && sys.is_file("/boot/grub/i386-pc/core.img")
    {
        return None;
    }
    // Without /sys, a tree that starts by UEFI reads as one that doesn't.
    let esp = v
        .at(&["storage", "fstab"])
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .any(|e| e.get("file").and_then(Value::as_str) == Some("/boot/efi"))
        });
    if esp || !sys.is_file("/proc/self/mountinfo") {
        return Some("dump can't tell how this MiniOS starts: it isn't running, or its /proc and /sys aren't there.  For MiniOS installed on a disk in native (Classic) mode, open the disk with `bko-holt source open` and dump there; a MiniOS stick isn't supported".into());
    }
    let how = if sys.is_file("/boot/extlinux/extlinux.conf") {
        "MiniOS started by EXTLINUX (its installer's loader for BIOS when it finds no GRUB) isn't supported"
    } else {
        "this MiniOS starts by BIOS and has no GRUB of its own (grub-install was never run on it, or another loader took its place): another system's loader starts it, which its backup wouldn't hold"
    };
    Some(format!(
        "{how}.  Install GRUB from this MiniOS: `apt-get install -y grub-pc`, then `grub-install /dev/DISK` (the disk the computer starts from; this replaces the loader there), then `update-grub`.  Restart to see that it works, then dump again"
    ))
}
