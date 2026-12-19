//! Gentoo's systemd-boot layouts in the dump (docs/design/gentoo-finish.md
//! GF5 and GF8): installkernel's `bls` layout, where kernel-install puts
//! each kernel and its initramfs on the ESP as ENTRY-TOKEN/KVER/linux and
//! initrd and a loader entry naming them, so /boot has none of them and
//! boot.kernels doesn't list them; and the dist-kernel's prebuilt generic
//! UKI (`generic-uki`), which installkernel's `uki` layout copies to the
//! ESP's EFI/Linux as it is.  Only on Gentoo, and only where there is
//! something to say, so no other dump changes.

use super::split_pf;
use crate::json::{Obj, Value};
use crate::sys::Sys;

/// Where kernel-install and bootctl read the entry token they name the
/// ESP's kernel directories by, the first non-empty one (else the machine
/// ID): systemd's boot-entry.c reads /etc/kernel, then /usr/lib/kernel.
pub(crate) const ENTRY_TOKEN: [&str; 2] = ["/etc/kernel/entry-token", "/usr/lib/kernel/entry-token"];

/// boot.gentoo.bls: the kernels installkernel's bls layout put on the ESP
/// mounted at `mount`, as `sd` (boot.systemd_boot's value for it) has their
/// entries: each entry whose `linux` is kernel-install's
/// /TOKEN/KVER/linux, with its file, version (the entry's `version`, else
/// the path's KVER), token, linux path, initrd (the entry's
/// /TOKEN/KVER/initrd, else its last initrd under /TOKEN/KVER/: the one
/// dracut made, not a microcode image before it; null with none), the
/// initrd's size and whether /lib/modules/KVER is there; then `esp`
/// (`mount`), `machine_id` (/etc/machine-id) and `entry_token`
/// (/etc/kernel/entry-token, else /usr/lib/kernel/entry-token; null
/// without one).  None when no entry is
/// such a kernel's.  Paths are as the entries have them, from the ESP's
/// root; one with an empty, `.` or `..` component is skipped.
pub(crate) fn bls_json(sys: &Sys, mount: &str, sd: &Value) -> Option<Value> {
    let ok = |p: &str| {
        p.starts_with('/')
            && p[1..]
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != "..")
    };
    let mut kernels = Vec::new();
    for e in sd.get("entries").and_then(Value::as_array)? {
        let Some(linux) = e.get("linux").and_then(Value::as_str).filter(|l| ok(l)) else {
            continue;
        };
        let parts: Vec<&str> = linux[1..].split('/').collect();
        let [token, kver, _] = parts[..] else {
            continue;
        };
        let version = e
            .get("version")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or(kver);
        let dir = format!("/{token}/{kver}/");
        let initrds: Vec<&str> = match e.get("initrds").and_then(Value::as_array) {
            Some(a) => a.iter().filter_map(Value::as_str).collect(),
            None => e.get("initrd").and_then(Value::as_str).into_iter().collect(),
        };
        let initrd = initrds
            .iter()
            .copied()
            .find(|i| *i == format!("{dir}initrd"))
            .or_else(|| {
                initrds
                    .iter()
                    .copied()
                    .filter(|i| i.starts_with(&dir) && ok(i))
                    .last()
            });
        let bytes = initrd.and_then(|i| sys.file_size(&format!("{}{i}", mount.trim_end_matches('/'))));
        kernels.push(
            Obj::new()
                .set("entry", e.get("file").and_then(Value::as_str))
                .set("version", version)
                .set("token", token)
                .set("linux", linux)
                .set("initrd", initrd)
                .set("initrd_bytes", bytes)
                .set(
                    "modules_installed",
                    sys.is_dir(&format!("/lib/modules/{version}"))
                        || sys.is_dir(&format!("/usr/lib/modules/{version}")),
                )
                .build(),
        );
    }
    if kernels.is_empty() {
        return None;
    }
    Some(
        Obj::new()
            .set("esp", mount)
            .set("machine_id", sys.read_trim("/etc/machine-id"))
            .set(
                "entry_token",
                ENTRY_TOKEN.iter().find_map(|p| sys.read_trim(p)),
            )
            .set("kernels", kernels)
            .build(),
    )
}

/// Whether an installed distribution kernel (gentoo-kernel-bin or
/// gentoo-kernel) is built with USE=generic-uki: its prebuilt generic UKI
/// is what installkernel's uki layout installs, with nothing made on the
/// machine.
pub(crate) fn generic_uki(sys: &Sys) -> bool {
    sys.list("/var/db/pkg/sys-kernel").iter().any(|pf| {
        split_pf(pf).is_some_and(|(n, _)| matches!(n, "gentoo-kernel-bin" | "gentoo-kernel"))
            && sys
                .read(&format!("/var/db/pkg/sys-kernel/{pf}/USE"))
                .is_some_and(|u| u.split_whitespace().any(|w| w == "generic-uki"))
    })
}
