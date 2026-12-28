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

/// Why dump refuses report V of a native `MiniOS`, if it does: started by
/// BIOS without grub-pc, by EXTLINUX or by another system's GRUB.  Where the
/// package list couldn't be read, load refuses the dump.
pub(crate) fn refusal(sys: &Sys, v: &Value) -> Option<String> {
    v.at(&["os", "minios"])?;
    let packages = v.at(&["boot", "packages"])?.as_object()?;
    if v.at(&["firmware", "mode"]).and_then(Value::as_str) != Some("bios")
        || packages.iter().any(|(k, _)| k == "grub-pc")
    {
        return None;
    }
    let how = if sys.is_file("/boot/extlinux/extlinux.conf") {
        "MiniOS started by EXTLINUX (its installer's loader for BIOS when it finds no GRUB) isn't supported"
    } else {
        "this MiniOS starts by BIOS and has no GRUB of its own (the package grub-pc isn't installed): another system's GRUB starts it, which its backup wouldn't hold"
    };
    Some(format!(
        "{how}.  Install GRUB on this MiniOS (`apt-get install grub-pc`, and choose the disk the computer starts from), restart to see that it works, then dump again"
    ))
}
