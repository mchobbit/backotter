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

/// The GRUB image that starts `MiniOS`, of an ESP's FILES: its installer's in
/// `ESP_DIR`, or in EFI/BOOT unless the fallback loader there is a copy of
/// one that isn't shim (`FALLBACK_COPY_OF`: systemd-boot's, rEFInd's), which
/// starts no GRUB.  N: the machine's names.
pub(crate) fn esp_grub<'f>(
    files: &'f [String],
    fallback_copy_of: Option<&str>,
    n: &crate::arch::Names,
) -> Option<&'f str> {
    let find = |dir: &str| {
        let want = format!("{dir}/{}", n.grub);
        files.iter().find(|f| f.eq_ignore_ascii_case(&want))
    };
    // Shim by its own name, or by the fallback loader's in `ESP_DIR`, where
    // MiniOS's installer names it so: elsewhere that name may be any loader's
    // (EFI/limine/BOOTX64.EFI).
    let name = |p: &str| p.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let own_shim = format!("{ESP_DIR}/{}", name(n.fallback));
    let is_shim = |f: &str| name(f) == name(n.shim) || f.eq_ignore_ascii_case(&own_shim);
    find(ESP_DIR)
        .or_else(|| find("EFI/BOOT").filter(|_| fallback_copy_of.is_none_or(is_shim)))
        .map(String::as_str)
}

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
    if esp && sys.offline_source() {
        // With an ESP mounted, only BIOS boot code on some disk and a rescue
        // system started by BIOS make it read as BIOS (efi::machine_is_uefi).
        let mounted = v
            .at(&["boot", "esps"])
            .and_then(Value::as_array)
            .is_some_and(|a| {
                a.iter()
                    .any(|e| e.get("mounted_at").and_then(Value::as_str) == Some("/boot/efi"))
            });
        return Some(if mounted {
            "the disks don't show whether this MiniOS starts by UEFI or BIOS: it has an EFI system partition, but a disk of this computer has boot code for BIOS, and the rescue system started by BIOS.  If MiniOS starts by UEFI, start the rescue system by UEFI too, open the disk again with `bko-holt source open`, then dump again.  If it starts by BIOS, it isn't supported as it is, as it has no GRUB of its own"
        } else {
            "the disks don't show whether this MiniOS starts by UEFI or BIOS: its /etc/fstab has an EFI system partition at /boot/efi, but none is mounted there.  Connect the disk that has it, open the source again with `bko-holt source open`, then dump again"
        }.into());
    }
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
