//! Gentoo's systemd-boot layouts in the dump (docs/design/gentoo-finish.md
//! GF5 and GF8; load's side is load/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: kernel-install puts each kernel and its
//! initramfs on the ESP, as ENTRY-TOKEN/KVER/linux and initrd, and a loader
//! entry names them.  /boot has none of them, so boot.kernels doesn't list
//! them; boot.gentoo.bls does.
//!
//! installkernel's `uki` layout with the distribution kernel's prebuilt
//! generic UKI (`generic-uki`), copied to the ESP's EFI/Linux as it is:
//! boot.gentoo.generic_uki says that such a kernel is installed.
//!
//! Both only on Gentoo, and only where there is something to say, so no
//! other dump changes.

use super::split_pf;
use crate::json::{Obj, Value};
use crate::sys::Sys;

/// Where kernel-install and bootctl read the entry token, which names the
/// ESP's kernel directories: the first of these that isn't empty (systemd's
/// boot-entry.c), else the machine ID is the token.
pub(crate) const ENTRY_TOKEN: [&str; 2] =
    ["/etc/kernel/entry-token", "/usr/lib/kernel/entry-token"];

/// boot.gentoo.bls: the kernels that installkernel's bls layout put on the
/// ESP mounted at `mount`, from the loader entries in `sd` (the ESP's
/// boot.systemd_boot): each whose path has kernel-install's shape,
/// /TOKEN/KVER/linux.  (A hand-written /EFI/gentoo/vmlinuz is one too: load
/// tells them apart by the token.)  None when no entry names such a kernel.
///
/// - `esp`: `mount`;
/// - `machine_id`: /etc/machine-id;
/// - `entry_token`: the first of `ENTRY_TOKEN`, null without one;
/// - `kernels`: `kernel_json` of each entry.
pub(crate) fn bls_json(sys: &Sys, mount: &str, sd: &Value) -> Option<Value> {
    // autorewritten
    let kernels: Vec<Value> = sd
        .get_arr("entries")?
        .iter()
        .filter_map(|entry| kernel_json(sys, mount, entry))
        .collect();
    if kernels.is_empty() {
        return None;
    }
    let machine_id = sys.read_trim("/etc/machine-id");
    let entry_token = ENTRY_TOKEN.iter().find_map(|path| sys.read_trim(path));
    Some(
        Obj::new()
            .set("esp", mount)
            .set("machine_id", machine_id)
            .set("entry_token", entry_token)
            .set("kernels", kernels)
            .build(),
    )
}

/// The kernel that a loader entry names.  None unless its `linux` is a path
/// of kernel-install's shape, /TOKEN/KVER/linux.  Paths are as the entry has
/// them, from the root of the ESP, which is mounted at `mount`.
///
/// - `entry`: the entry's file;
/// - `version`: the entry's, else KVER;
/// - `token`, `linux`: from the entry's `linux`;
/// - `initrd`: `own_initrd`, null without one, and `initrd_bytes`, its size;
/// - `modules_installed`: whether the version has its directory in
///   /lib/modules or /usr/lib/modules.
fn kernel_json(sys: &Sys, mount: &str, entry: &Value) -> Option<Value> {
    // autorewritten
    let linux = entry.get_str("linux")?;
    let [token, kver, _] = components(linux)?[..] else {
        return None;
    };
    let version = entry
        .get_str("version")
        .filter(|v| !v.is_empty())
        .unwrap_or(kver);
    let initrd = own_initrd(entry, &format!("/{token}/{kver}/"));
    let initrd_bytes =
        initrd.and_then(|path| sys.file_size(&format!("{}{path}", mount.trim_end_matches('/'))));
    let modules_installed = ["/lib/modules", "/usr/lib/modules"]
        .iter()
        .any(|modules| sys.is_dir(&format!("{modules}/{version}")));
    Some(
        Obj::new()
            .set("entry", entry.get_str("file"))
            .set("version", version)
            .set("token", token)
            .set("linux", linux)
            .set("initrd", initrd)
            .set("initrd_bytes", initrd_bytes)
            .set("modules_installed", modules_installed)
            .build(),
    )
}

/// The initramfs of the kernel in the ESP's directory `dir` (/TOKEN/KVER/)
/// among its loader entry's initrds: `dir`'s `initrd`, else the last one
/// below `dir`, which is dracut's, not a microcode image before it.
fn own_initrd<'a>(entry: &'a Value, dir: &str) -> Option<&'a str> {
    // autorewritten
    // Only an entry with several initrd lines has `initrds`.
    let initrds: Vec<&str> = match entry.get_arr("initrds") {
        Some(all) => all.iter().filter_map(Value::as_str).collect(),
        None => entry.get_str("initrd").into_iter().collect(),
    };
    let named = format!("{dir}initrd");
    initrds
        .iter()
        .find(|path| **path == named)
        .or_else(|| {
            initrds
                .iter()
                .rfind(|path| path.starts_with(dir) && components(path).is_some())
        })
        .copied()
}

/// The components of a path from the ESP's root.  None unless it is
/// absolute, with no empty, `.` or `..` component.
fn components(path: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = path.strip_prefix('/')?.split('/').collect();
    let plain = parts.iter().all(|part| !matches!(*part, "" | "." | ".."));
    plain.then_some(parts)
}

/// Whether an installed distribution kernel (gentoo-kernel-bin or
/// gentoo-kernel) is built with USE=generic-uki: installkernel's uki layout
/// installs its prebuilt generic UKI, and nothing is made on the machine.
pub(crate) fn generic_uki(sys: &Sys) -> bool {
    // autorewritten
    const INSTALLED: &str = "/var/db/pkg/sys-kernel";
    sys.list(INSTALLED)
        .iter()
        .filter(|pf| {
            split_pf(pf)
                .is_some_and(|(name, _)| matches!(name, "gentoo-kernel-bin" | "gentoo-kernel"))
        })
        .filter_map(|pf| sys.read(&format!("{INSTALLED}/{pf}/USE")))
        .any(|flags| flags.split_whitespace().any(|flag| flag == "generic-uki"))
}
