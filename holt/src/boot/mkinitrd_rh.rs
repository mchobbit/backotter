//! Red Hat's mkinitrd 6 (`PCLinuxOS`): the initramfs generator whose images
//! have nash as their init; part of `crate::boot`, which re-exports it.

use super::{Package, has_package, parse_shell_assignments};
use crate::json::{Obj, Value};
use crate::sys::{Sys, natural_cmp};

/// The generator's name in `boot.initramfs`.  Never plain `mkinitrd`:
/// that is Slackware's, another program with the same name.
pub(crate) const MKINITRD_RH: &str = "mkinitrd-rh";
/// mkinitrd's own configuration, a shell file it sources.
const SYSCONFIG_MKINITRD: &str = "/etc/sysconfig/mkinitrd";
/// installkernel's, whose INITRDOPTS a kernel update's mkinitrd gets.
pub(crate) const SYSCONFIG_INSTALLKERNEL: &str = "/etc/sysconfig/installkernel";

/// Prints the first line of the init in an image (`$1`): mkinitrd 6 packs
/// `cpio -H newc | gzip -9` (`--nocompress` leaves out the gzip, which -f
/// passes through).
pub(crate) const FIRST_LINE_OF_INIT: &str =
    "gzip -dcf -- \"$1\" | cpio -i --quiet --to-stdout init | head -n 1";

/// The installed mkinitrd, when it is Red Hat's: the `mkinitrd` package's
/// shell script that writes a nash init.  Other distributions' `mkinitrd`
/// is a link to dracut, or Slackware's.
fn script(sys: &Sys, packages: &[Package]) -> Option<&'static str> {
    if !has_package(packages, "mkinitrd") {
        return None;
    }
    ["/sbin/mkinitrd", "/usr/sbin/mkinitrd"]
        .into_iter()
        .find(|p| {
            sys.read(p)
                .is_some_and(|t| t.starts_with("#!") && t.contains("#!/bin/nash"))
        })
}

/// What made the image at PATH: `nash` (mkinitrd), `dracut`, `other`
/// (neither), or None when no init could be read from it.
fn made_by(sys: &Sys, packages: &[Package], path: &str) -> Option<&'static str> {
    let init = sys.run("sh", &["-c", FIRST_LINE_OF_INIT, "sh", path])?;
    if init.starts_with("#!/bin/nash") {
        return Some("nash");
    }
    if has_package(packages, "dracut")
        && sys
            .run("lsinitrd", &[path])
            .is_some_and(|t| t.lines().any(|l| l.starts_with("dracut modules:")))
    {
        return Some("dracut");
    }
    (!init.trim().is_empty()).then_some("other")
}

/// Red Hat's mkinitrd's generator, then the `boot.initramfs` fields only it
/// has: `mkinitrd_rh` (the script; `initrdopts`, installkernel's
/// INITRDOPTS; `images`, each /boot/initrd-K.img that has a
/// /boot/vmlinuz-K, with what made it), and `evidence`.  None when it isn't
/// installed.  With dracut installed beside it (it's in `PCLinuxOS`'s repo),
/// the images say which of the two makes them: the running kernel's, else
/// the newest one that could be read; bootloader-config calls mkinitrd by
/// name, so mkinitrd when none could.
pub(super) fn mkinitrd_rh(
    sys: &Sys,
    packages: &[Package],
) -> Option<(&'static str, Vec<(&'static str, Value)>)> {
    let script = script(sys, packages)?;
    let mut why = vec![format!(
        "{script} is Red Hat's mkinitrd, whose images have nash as their init"
    )];
    if let Some(t) = sys.read(SYSCONFIG_MKINITRD) {
        let keys: Vec<String> = parse_shell_assignments(&t)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        why.push(if keys.is_empty() {
            format!("{SYSCONFIG_MKINITRD} sets nothing")
        } else {
            format!("{SYSCONFIG_MKINITRD} sets {}", keys.join(", "))
        });
    }
    let initrdopts = sys.read(SYSCONFIG_INSTALLKERNEL).and_then(|t| {
        parse_shell_assignments(&t)
            .into_iter()
            .find(|(k, _)| k == "INITRDOPTS")
            .map(|(_, v)| v)
    });
    why.push(match &initrdopts {
        Some(o) => format!("{SYSCONFIG_INSTALLKERNEL} has INITRDOPTS={o:?}"),
        None => format!("{SYSCONFIG_INSTALLKERNEL} has no INITRDOPTS"),
    });
    let mut kernels: Vec<String> = sys
        .list("/boot")
        .iter()
        .filter_map(|f| f.strip_prefix("initrd-")?.strip_suffix(".img"))
        .filter(|k| sys.is_file(&format!("/boot/vmlinuz-{k}")))
        .map(str::to_string)
        .collect();
    kernels.sort_by(|a, b| natural_cmp(a, b));
    let images: Vec<(String, Option<&str>)> = kernels
        .into_iter()
        .map(|k| {
            let by = made_by(sys, packages, &format!("/boot/initrd-{k}.img"));
            (k, by)
        })
        .collect();
    for (k, by) in &images {
        why.push(format!(
            "/boot/initrd-{k}.img {}",
            match by {
                Some("nash") => "has a nash init: mkinitrd made it",
                Some("dracut") => "is dracut's",
                Some(_) => "has no nash init: mkinitrd didn't make it",
                None => "couldn't be read",
            }
        ));
    }
    let running = sys.read_trim("/proc/sys/kernel/osrelease");
    let newest = || images.iter().rev().find_map(|(_, by)| *by);
    let decides = images
        .iter()
        .find(|(k, _)| running.as_deref() == Some(k))
        .and_then(|(_, by)| *by)
        .or_else(newest);
    let generator = if decides == Some("dracut") {
        "dracut"
    } else {
        MKINITRD_RH
    };
    if has_package(packages, "dracut") {
        why.push(format!(
            "dracut is installed too; {}",
            match decides {
                Some("dracut") => "the images it made are the ones that boot",
                Some("nash") => "the images that boot are mkinitrd's",
                _ => "no image says which tool made it, and bootloader-config runs mkinitrd",
            }
        ));
    }
    let images: Vec<Value> = images
        .into_iter()
        .map(|(k, by)| Obj::new().set("kernel", k).set("made_by", by).build())
        .collect();
    Some((
        generator,
        vec![
            (
                "mkinitrd_rh",
                Obj::new()
                    .set("script", script)
                    .set("initrdopts", initrdopts)
                    .set("images", images)
                    .build(),
            ),
            ("evidence", why.into()),
        ],
    ))
}
