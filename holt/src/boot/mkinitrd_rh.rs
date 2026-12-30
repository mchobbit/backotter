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

/// How a nash init begins (options may come after it).
const NASH_INIT: &str = "#!/bin/nash";

/// Prints the first line of the init in an image (`$1`): mkinitrd 6 packs
/// `cpio -H newc | gzip -9` (`--nocompress` leaves out the gzip; with -f gzip
/// passes such an image through).  It prints nothing where it finds no init,
/// or there is no gzip or cpio: the status is head's.
pub(crate) const FIRST_LINE_OF_INIT: &str =
    "gzip -dcf -- \"$1\" | cpio -i --quiet --to-stdout init | head -n 1";

/// The installed mkinitrd, when it is Red Hat's: the `mkinitrd` package's
/// shell script that writes a nash init.  Other distributions' `mkinitrd`
/// is a link to dracut, or Slackware's.
fn script(sys: &Sys, packages: &[Package]) -> Option<&'static str> {
    if !has_package(packages, "mkinitrd") {
        return None;
    }
    let is_red_hats = |text: String| text.starts_with("#!") && text.contains(NASH_INIT);
    ["/sbin/mkinitrd", "/usr/sbin/mkinitrd"]
        .into_iter()
        .find(|path| sys.read(path).is_some_and(is_red_hats))
}

/// What made the image at PATH: `nash` (mkinitrd), `dracut`, `other`
/// (neither), or None when no init could be read from it.  Dracut's own
/// lsinitrd tells its images, those too in which cpio found no init.
fn made_by(sys: &Sys, packages: &[Package], path: &str) -> Option<&'static str> {
    // autorewritten
    let init = sys.run("sh", &["-c", FIRST_LINE_OF_INIT, "sh", path])?;
    let is_dracuts = || {
        has_package(packages, "dracut")
            && sys
                .run("lsinitrd", &[path])
                .is_some_and(|said| said.lines().any(|l| l.starts_with("dracut modules:")))
    };
    if init.starts_with(NASH_INIT) {
        Some("nash")
    } else if is_dracuts() {
        Some("dracut")
    } else if init.trim().is_empty() {
        None
    } else {
        Some("other")
    }
}

/// Red Hat's mkinitrd's generator, then the `boot.initramfs` fields only it
/// has: `mkinitrd_rh` (the script; `initrdopts`, installkernel's
/// INITRDOPTS; `images`, each /boot/initrd-K.img that has a
/// /boot/vmlinuz-K, with what made it), and `evidence`.  None when it isn't
/// installed.
///
/// With dracut installed beside it (it's in `PCLinuxOS`'s repo), the images
/// say which of the two makes them: the running kernel's, else the newest one
/// that could be read.  When none could, it's mkinitrd, which bootloader-config
/// calls by name.
pub(super) fn mkinitrd_rh(
    sys: &Sys,
    packages: &[Package],
) -> Option<(&'static str, Vec<(&'static str, Value)>)> {
    // autorewritten
    let script = script(sys, packages)?;
    let mut evidence = vec![format!(
        "{script} is Red Hat's mkinitrd, whose images have nash as their init"
    )];

    if let Some(text) = sys.read(SYSCONFIG_MKINITRD) {
        let set = parse_shell_assignments(&text);
        let names: Vec<&str> = set.iter().map(|(name, _)| name.as_str()).collect();
        evidence.push(if names.is_empty() {
            format!("{SYSCONFIG_MKINITRD} sets nothing")
        } else {
            format!("{SYSCONFIG_MKINITRD} sets {}", names.join(", "))
        });
    }

    let initrdopts = sys.read(SYSCONFIG_INSTALLKERNEL).and_then(|text| {
        parse_shell_assignments(&text)
            .into_iter()
            .find_map(|(name, value)| (name == "INITRDOPTS").then_some(value))
    });
    evidence.push(match &initrdopts {
        Some(opts) => format!("{SYSCONFIG_INSTALLKERNEL} has INITRDOPTS={opts:?}"),
        None => format!("{SYSCONFIG_INSTALLKERNEL} has no INITRDOPTS"),
    });

    let images = images(sys, packages);
    evidence.extend(images.iter().map(|(kernel, made_by)| {
        let verdict = match made_by {
            Some("nash") => "has a nash init: mkinitrd made it",
            Some("dracut") => "is dracut's",
            Some(_) => "has no nash init: mkinitrd didn't make it",
            None => "couldn't be read",
        };
        format!("/boot/initrd-{kernel}.img {verdict}")
    }));

    let running = sys.read_trim("/proc/sys/kernel/osrelease");
    let of_running = images
        .iter()
        .find(|(kernel, _)| running.as_ref() == Some(kernel))
        .and_then(|(_, made_by)| *made_by);
    let newest = || images.iter().rev().find_map(|(_, made_by)| *made_by);
    let (generator, why) = match of_running.or_else(newest) {
        Some("dracut") => ("dracut", "the images it made are the ones that boot"),
        Some("nash") => (MKINITRD_RH, "the images that boot are mkinitrd's"),
        _ => (
            MKINITRD_RH,
            "no image says which tool made it, and bootloader-config runs mkinitrd",
        ),
    };
    if has_package(packages, "dracut") {
        evidence.push(format!("dracut is installed too; {why}"));
    }

    let images: Vec<Value> = images
        .into_iter()
        .map(|(kernel, made_by)| {
            Obj::new()
                .set("kernel", kernel)
                .set("made_by", made_by)
                .build()
        })
        .collect();
    let found = Obj::new()
        .set("script", script)
        .set("initrdopts", initrdopts)
        .set("images", images)
        .build();
    Some((
        generator,
        vec![("mkinitrd_rh", found), ("evidence", evidence.into())],
    ))
}

/// The kernels that have both /boot/initrd-K.img and /boot/vmlinuz-K, each with
/// what made its image (`made_by`).  They are in the natural order of their
/// versions, whose last counts as the newest.
fn images(sys: &Sys, packages: &[Package]) -> Vec<(String, Option<&'static str>)> {
    // autorewritten
    let names = sys.list("/boot");
    let mut kernels: Vec<&str> = names
        .iter()
        .filter_map(|name| name.strip_prefix("initrd-")?.strip_suffix(".img"))
        .filter(|kernel| sys.is_file(&format!("/boot/vmlinuz-{kernel}")))
        .collect();
    // The list's own order is that of the whole names: 6.1.img is after
    // 6.1-rc1.img there.
    kernels.sort_by(|a, b| natural_cmp(a, b));
    kernels
        .into_iter()
        .map(|kernel| {
            let by = made_by(sys, packages, &format!("/boot/initrd-{kernel}.img"));
            (kernel.to_string(), by)
        })
        .collect()
}
