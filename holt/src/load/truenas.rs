//! `load`'s boot stage for `TrueNAS` Community Edition 25.10
//! (docs/design/truenas.md, decision 5).  It does what `truenas_install`
//! does on a fresh install, less what only matters when unpacking an image.
//! It works in the chroot of the active boot environment (BE), with
//! boot-pool/grub at /boot/grub (`load/zfs_be.rs`'s legacy mounts):
//!
//! 1. bootfs is the source's already (format sets it, as for any pool);
//! 2. no initramfs is made: each BE's initrd came back with it, and none
//!    names a disk (cachefile=none, the pool is imported by name);
//! 3. `grub-install --target=i386-pc` on every disk with a boot-pool vdev,
//!    whatever firmware this machine booted with: `TrueNAS` installs GRUB
//!    for both;
//! 4. each ESP of those disks, which format made again with the source's
//!    volume ID and label: mounted at /boot/efi, `grub-install
//!    --target=x86_64-efi --bootloader-id=debian`, GRUB's image copied to
//!    the removable-media path EFI/boot/bootx64.efi, unmounted;
//! 5. `update-grub` once: `TrueNAS`'s `10_truenas_linux` lists every BE under
//!    boot-pool/ROOT, the active one first;
//! 6. the source's NVRAM entries (`efi_entries`, unless --no-nvram);
//! 7. last, the readonly=on that was held back (`load/zfs_be.rs`).
//!
//! `truenas_boot_cmds` makes steps 3 to 5, `Builder`'s other parts the rest.
//!
//! The pool must keep the name boot-pool, which the GRUB script names, and
//! only `TrueNAS` 25.10 is supported.

use super::commands::{Builder, Cmd, part_node};
use super::layout::Disk;
use super::shell_quote;
use crate::json::Value;
use crate::parttable::ESP;
use crate::zfs_be::TRUENAS_POOL;

impl Builder<'_> {
    /// boot.truenas, when the source is `TrueNAS`.
    pub(crate) fn truenas(&self) -> Option<&Value> {
        self.layout
            .v
            .at(&["boot", "truenas"])
            .filter(|v| v.as_object().is_some())
    }

    /// Refuses `TrueNAS`'s boot-pool under another name: the pool NAME would
    /// be HERE on this system, which has a pool NAME already.
    pub(crate) fn truenas_pool_name(&mut self, name: &str, here: &str) {
        if self.truenas().is_some() && name == TRUENAS_POOL && here != name {
            self.problems.push(format!("TrueNAS: {TRUENAS_POOL} can't be renamed (its GRUB script names it), but a pool of that name is imported here; export it (or restore from another rescue system) first"));
        }
    }

    /// Steps 3 to 5 of the boot stage, in the chroot at T, and the plan's
    /// notes on them.  What is refused doesn't end the plan: it still shows
    /// the steps for the other disks.
    pub(crate) fn truenas_boot_cmds(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        self.problems
            .extend(unsupported_release(layout.str_at(&["os", "product"])));
        // Each disk by its name: of two with one name (a damaged dump), that's
        // the first.
        let disks: Vec<&Disk> = layout
            .disks
            .iter()
            .filter(|d| in_boot_pool(d))
            .filter_map(|d| layout.disk(&d.name))
            .collect();
        if disks.is_empty() {
            self.problems.push(format!("TrueNAS: no disk of the layout holds a {TRUENAS_POOL} vdev, so there's nowhere to install GRUB"));
        }
        let mut out = Vec::new();
        let (mut disks_done, mut esps_done) = (0, 0);
        for disk in disks {
            let name = &disk.name;
            let Some(target) = self.names.mapping.target_of(name) else {
                self.problems.push(format!("TrueNAS: {name} holds a {TRUENAS_POOL} vdev but has no target, so GRUB can't be installed on it"));
                continue;
            };
            let node = format!("/dev/{target}");
            out.push(
                Cmd::new(&["chroot", t, "grub-install", "--target=i386-pc", &node])
                    .why(format!("{name}: GRUB's BIOS core in its BIOS boot partition, as TrueNAS installs it on every boot disk")),
            );
            disks_done += 1;
            let esps = disk
                .parts
                .iter()
                .filter(|p| p.ptype.eq_ignore_ascii_case(ESP));
            for esp in esps {
                if esp.content.get_str("type") != Some("vfat") {
                    self.notes.push(format!("TrueNAS: {} (the ESP of {name}) holds no FAT file system on the source; left as it is", esp.name));
                    continue;
                }
                let node = part_node(layout, disk, target, esp.number);
                out.extend(esp_cmds(t, &esp.name, &node));
                esps_done += 1;
            }
        }
        self.remake_grub_cfg(t, &mut out);
        self.notes.push(summary(
            layout.arr(&["boot", "truenas", "bes"]),
            disks_done,
            esps_done,
        ));
        self.notes.push(
            "TrueNAS: each boot environment's initrd came back with it; none is rebuilt".into(),
        );
        out
    }
}

/// Why load refuses PRODUCT, the dump's os.product; None for `TrueNAS` 25.10
/// and its point releases.
fn unsupported_release(product: Option<&str>) -> Option<String> {
    let Some(product) = product else {
        return Some("TrueNAS: the dump names no TrueNAS release (/etc/version wasn't read); bko-holt load supports TrueNAS 25.10 only".into());
    };
    let supported = product == "TrueNAS 25.10" || product.starts_with("TrueNAS 25.10.");
    (!supported).then(|| {
        format!("TrueNAS: the source is {product}; bko-holt load supports TrueNAS 25.10 only")
    })
}

/// Whether DISK holds a boot-pool vdev, on the whole disk or in a partition.
fn in_boot_pool(disk: &Disk) -> bool {
    let is_vdev = |content: &Value| {
        // The pool's name; a vdev's label is that too.
        let pool = content
            .get_str("pool_name")
            .or_else(|| content.get_str("label"));
        content.get_str("type") == Some("zfs_member") && pool == Some(TRUENAS_POOL)
    };
    is_vdev(&disk.content) || disk.parts.iter().any(|p| is_vdev(&p.content))
}

/// Step 4 for one ESP, NAME on the source and NODE here: GRUB installed to it
/// from the chroot at T.
///
/// `TrueNAS`'s BEs have no /boot/efi.  One made for the mount goes again after
/// it; a mark in load's run directory says that this stage made it.
fn esp_cmds(t: &str, name: &str, node: &str) -> Vec<Cmd> {
    // autorewritten
    let efi = format!("{t}/boot/efi");
    let made = format!("{}/truenas-boot-efi-made", super::RUN_DIR);
    let (efi_word, made_word) = (shell_quote(&efi), shell_quote(&made));
    let make = format!("[ -d {efi_word} ] || {{ mkdir {efi_word} && : > {made_word}; }}");
    let take_away = format!("[ ! -f {made_word} ] || {{ rmdir {efi_word} && rm {made_word}; }}");
    vec![
        Cmd::new(&["sh", "-c", &make])
            .why("its mount point, made only if the BE hasn't one (TrueNAS's haven't)"),
        Cmd::new(&["mount", "-t", "vfat", node, &efi]).why(format!(
            "{name}: the ESP, mounted only while GRUB is installed to it (as truenas_install does)"
        )),
        Cmd::new(&[
            "chroot",
            t,
            "grub-install",
            "--target=x86_64-efi",
            "--efi-directory=/boot/efi",
            "--bootloader-id=debian",
            "--recheck",
            "--no-floppy",
            "--no-nvram",
        ]),
        Cmd::new(&["mkdir", "-p", &format!("{efi}/EFI/boot")]),
        Cmd::new(&[
            "cp",
            &format!("{efi}/EFI/debian/grubx64.efi"),
            &format!("{efi}/EFI/boot/bootx64.efi"),
        ])
        .why("the removable-media path too, as TrueNAS installs it"),
        Cmd::new(&["umount", &efi]),
        Cmd::new(&["sh", "-c", &take_away])
            .why("the mount point taken away again when this stage made it"),
    ]
}

/// The note on what came back: BES (boot.truenas's), and GRUB on so many
/// DISKS and ESPS.
fn summary(bes: &[Value], disks: usize, esps: usize) -> String {
    // autorewritten
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let active = bes
        .iter()
        .find(|be| be.get_bool("active") == Some(true))
        .and_then(|be| be.get_str("version").or_else(|| be.get_str("name")))
        .unwrap_or("unknown");
    let and_esps = match esps {
        0 => String::new(),
        n => format!(" and {n} ESP{}", plural(n)),
    };
    format!(
        "TrueNAS: {} boot environment{} restored (active {active}); GRUB reinstalled on {disks} disk{}{and_esps}, its menu rebuilt",
        bes.len(),
        plural(bes.len()),
        plural(disks),
    )
}
