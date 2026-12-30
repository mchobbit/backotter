//! The initramfs made again, by the restored system's own tool.

use super::Builder;
use super::cmd::Cmd;
use super::names::s;
use super::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_EACH_KERNEL_TAB,
    DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, DRACUT_REBUILD_RESUME, KAOS_DRACUT,
    OPENMAMBA_DRACUT_EACH_KERNEL, OPENMAMBA_DRACUT_EACH_KERNEL_TAB, UPDATE_INITRAMFS_RESUME,
};
use crate::json::Value;
use crate::load::shell_quote;

impl Builder<'_> {
    /// Why an old dump's package list can't be the source's (r2bugreport-4):
    /// before `boot.package_db`, dump read dpkg's database whenever there was
    /// one, then pacman's, before rpm's, so a Fedora, openSUSE or Mageia
    /// with dpkg or pacman installed recorded that list, without its
    /// kernel, initramfs generator and boot packages, and the boot stage
    /// would remake the wrong initramfs or none.  Such a list is known by
    /// what it lacks: every name an rpm database of the family records
    /// (`RPM_FAMILY_PACKAGES`), its GRUB 2, shim, SELinux policy, dracut and
    /// kernels alike; an rpm list has some of them even where its kernel
    /// flavour is one an old dump didn't record (openSUSE's
    /// kernel-default-base, EL's kernel-64k-core, Mageia's
    /// kernel-linus-latest).  Left out: PCLinuxOS and Qubes OS, a dump that
    /// has `boot.package_db`, and an empty list load gave dracut (layout.rs,
    /// `dracut_for_an_empty_list`; the user, 2026-12-22): that one names no
    /// other package manager's packages and is planned, with a note.  Nor is
    /// one meant that isn't there: a dump that couldn't read rpm's database
    /// has none, and found the generator by its program.  ostree and
    /// transactional-update systems take their own boot stage, which remakes
    /// no initramfs.
    pub(super) fn foreign_package_list(&self) -> Option<String> {
        use crate::load::layout::ASSUMED;
        if self.layout.v.at(&["boot", "package_db"]).is_some()
            || self.layout.v.at(&["boot", "initramfs", ASSUMED]).is_some()
        {
            return None;
        }
        let id = self.layout.str_at(&["os", "id"])?;
        if !matches!(
            id,
            "fedora"
                | "ultramarine"
                | "nobara"
                | "rocky"
                | "almalinux"
                | "centos"
                | "rhel"
                | "opensuse-tumbleweed"
                | "opensuse-microos"
                | "opensuse-leap"
                | "aeon"
                | "mageia"
        ) {
            return None;
        }
        let packages = self.layout.v.at(&["boot", "packages"])?;
        if crate::boot::RPM_FAMILY_PACKAGES
            .iter()
            .any(|k| packages.get(k).is_some())
        {
            return None;
        }
        Some(format!(
            "the dump's package list (boot.packages) has none of the packages an rpm database of {id} lists (GRUB 2's, shim's, selinux-policy-targeted, dracut, a kernel): an older bko-holt's dump read it from another package manager's database (dpkg's or pacman's, installed beside rpm's), so the boot stage can't tell how to remake the initramfs; dump the source again with this bko-holt"
        ))
    }

    /// Why no initramfs is remade, when the dump names no generator
    /// bko-holt load knows: update-initramfs runs only where the source has
    /// it (initramfs-tools, or the dump's `update_initramfs`), never as a
    /// guess that fails half-way through the boot stage.
    pub(super) fn no_initramfs_generator(&self) -> Option<String> {
        let i = self
            .layout
            .v
            .at(&["boot", "initramfs"])
            .filter(|i| i.get("generator").is_some())?;
        let generator = s(i, "generator");
        let known = match generator.as_deref() {
            Some(
                "prebuilt" | "mkinitcpio" | "dracut" | "mkinitfs" | "booster" | "initramfs-tools",
            ) => true,
            None | Some("tiny-initramfs") => i.get("update_initramfs") == Some(&Value::Bool(true)),
            Some(_) => false,
        };
        (!known).then(|| {
            format!(
                "no initramfs generator bko-holt load knows ({}), and the source has no update-initramfs: the initramfs can't be made again, so the restored images would stay as the source's",
                match (generator, self.layout.v.at(&["boot", "packages"])) {
                    (Some(g), _) => format!("the dump says {g}"),
                    (None, Some(Value::Obj(p))) if p.is_empty() => "the dump's package list is empty".to_string(),
                    _ => match self.layout.str_at(&["boot", "packages_error"]) {
                        Some(why) => format!("the dump couldn't read the package list: {why}"),
                        None => "the dump found none".to_string(),
                    },
                }
            )
        })
    }

    /// The mkinitfs features the disks restored onto need (load/mkinitfs.rs).
    fn mkinitfs_features(&self) -> Vec<&'static str> {
        crate::load::mkinitfs::features_of(
            self.layout
                .disks
                .iter()
                .filter_map(|d| self.names.mapping.target_of(&d.name)),
        )
    }

    /// Every initramfs remade by the source's own generator; None for one
    /// that came prebuilt with its kernel (`AerynOS`).
    pub(super) fn initramfs(&self, t: &str) -> Option<Cmd> {
        Some(
            match self.layout.str_at(&["boot", "initramfs", "generator"]) {
                Some("prebuilt") => return None,
                // KaOS: linux's pacman hook remakes both images Limine boots
                // (KAOS_DRACUT); it picks dracut or mkinitcpio itself, as on
                // the source.
                Some("dracut" | "mkinitcpio")
                    if self.layout.str_at(&["os", "id"]) == Some("kaos") =>
                {
                    Cmd::new(&["chroot", t, "sh", "-c", KAOS_DRACUT])
                }
                // openmamba: host-only, each kernel's image named, as its
                // installer and kernel package run dracut
                // (OPENMAMBA_DRACUT_EACH_KERNEL).
                Some("dracut") if self.layout.str_at(&["os", "id"]) == Some("openmamba") => {
                    if self.has_crypttab() {
                        Cmd::new(&["chroot", t, "sh", "-c", OPENMAMBA_DRACUT_EACH_KERNEL_TAB])
                            .warns()
                    } else {
                        Cmd::new(&["chroot", t, "sh", "-c", OPENMAMBA_DRACUT_EACH_KERNEL])
                    }
                }
                Some("mkinitcpio") => Cmd::new(&["chroot", t, "mkinitcpio", "-P"]),
                // EndeavourOS with GRUB (eos-dracut) and Garuda
                // (garuda-dracut-support) both name each initramfs after its
                // kernel's package (/boot/initramfs-linux.img,
                // initramfs-linux-garuda.img), which dracut's own choice of path
                // would miss; their dracut-rebuild builds them, with fallbacks.
                // With a swap device, the resume module kept (DRACUT_REBUILD_RESUME).
                Some("dracut")
                    if ["eos-dracut", "garuda-dracut-support"]
                        .iter()
                        .any(|p| self.layout.str_at(&["boot", "packages", *p]).is_some()) =>
                {
                    match self.swap_device() {
                        true => Cmd::new(&["chroot", t, "sh", "-c", DRACUT_REBUILD_RESUME]),
                        false => Cmd::new(&["chroot", t, "dracut-rebuild"]),
                    }
                }
                // OpenMandriva: lsinitrd can't read its images (bsdcpio).
                Some("dracut") if self.is_openmandriva() => {
                    Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL_BSDTAR])
                }
                Some("dracut") if self.has_crypttab() => {
                    Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL_TAB]).warns()
                }
                Some("dracut") => Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL]),
                // Alpine (load/mkinitfs.rs): with the disk driver a target needs.
                Some("mkinitfs") => crate::load::mkinitfs::initramfs(t, &self.mkinitfs_features()),
                // PikaOS: what booster's own update-initramfs runs for each
                // kernel, without its dpkg-trigger and backup paths; host-only
                // as booster.yaml says, from the chroot's /sys (this machine's).
                // The same guard as dracut's loop.
                Some("booster") => Cmd::new(&[
                    "chroot",
                    t,
                    "sh",
                    "-c",
                    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; k=${k##*/}; booster build --force --kernel-version \"$k\" \"/boot/booster.img-$k\" || exit; n=$((n + 1)); done; [ \"$n\" -gt 0 ]",
                ]),
                // initramfs-tools picked the resume device itself (RESUME unset
                // or auto, a swap device to pick): UPDATE_INITRAMFS_RESUME.
                Some("initramfs-tools")
                    if self.swap_device()
                        && self
                            .layout
                            .str_at(&["boot", "initramfs", "resume"])
                            .is_none_or(|r| r == "auto") =>
                {
                    self.crypt_swaps_view(
                        t,
                        Cmd::new(&["chroot", t, "sh", "-c", UPDATE_INITRAMFS_RESUME]),
                    )
                }
                // A LUKS swap in crypttab: its line in the images kept too
                // (CRYPT_SWAPS_VIEW); none, update-initramfs as it is.
                Some("initramfs-tools") => self.crypt_swaps_view(
                    t,
                    Cmd::new(&["chroot", t, "update-initramfs", "-u", "-k", "all"]),
                ),
                _ => Cmd::new(&["chroot", t, "update-initramfs", "-u", "-k", "all"]),
            },
        )
    }

    /// initramfs-tools' command INNER, run inside `CRYPT_SWAPS_VIEW` when
    /// the source has a LUKS swap in crypttab (`luks_swaps`): the
    /// restored images' line for it stays in the remade ones.  Without
    /// one, INNER as it is.  The script looks for a name device-mapper
    /// escapes by the name its node has (`dm_escaped`).
    fn crypt_swaps_view(&self, t: &str, inner: Cmd) -> Cmd {
        let names = self.luks_swaps();
        if names.is_empty() {
            return inner;
        }
        let nodes = names
            .iter()
            .map(|n| (n, crate::sys::dm_escaped(n)))
            .filter(|(n, node)| *n != node)
            .map(|(n, node)| format!("({}) x={};; ", shell_quote(n), shell_quote(&node)))
            .collect::<Vec<_>>()
            .concat();
        let mut view = CRYPT_SWAPS_VIEW.to_string();
        if !nodes.is_empty() {
            view = view.replace(
                "$(readlink -f \"/dev/mapper/$x\")",
                &format!("$(case $x in {nodes}esac; readlink -f \"/dev/mapper/$x\")"),
            );
        }
        let mut argv: Vec<String> = ["sh", "-c", &view, "sh", t]
            .iter()
            .map(ToString::to_string)
            .collect();
        argv.extend(names.iter().cloned());
        argv.push("--".into());
        argv.extend(inner.argv);
        Cmd {
            argv,
            why: Some(format!(
                "initramfs-tools: {} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, \
                 from RESUME, else from /proc/swaps, where the source had its swap on and this chroot has none\n\
                 so the restored images are read first (unmkinitramfs), and each of these whose line they have is shown in the chroot's /proc/swaps \
                 (a file of the rescue's bound over it) while the initramfs is remade, then taken away; nothing is turned on or written on the target\n\
                 a remade image set without that line is a warning",
                names.join(", ")
            )),
            warns: true,
            ..inner
        }
    }

    /// The crypttab names of the source's LUKS containers that hold a swap
    /// directly (Calamares's encrypted swap, `luks-UUID`): what an
    /// initramfs-tools image may unlock as its resume device.  Each is
    /// opened under that name by assemble.  A swap LV in a volume group
    /// on LUKS isn't one: its container is the PV's.
    fn luks_swaps(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in self.layout.arr(&["storage", "dm_devices"]) {
            let luks = d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                && d.at(&["dm", "crypt_type"])
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.starts_with("LUKS"));
            if !luks || d.at(&["content", "type"]).and_then(Value::as_str) != Some("swap") {
                continue;
            }
            let Some(dm_name) = d.at(&["dm", "dm_name"]).and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = self
                .layout
                .crypttab_entry(dm_name, d.at(&["dm", "luks_uuid"]).and_then(Value::as_str))
                .and_then(|e| s(e, "name"))
            else {
                continue;
            };
            if crate::sys::safe_dev_name(&name)
                && !name.starts_with('-')
                && !name.chars().any(char::is_whitespace)
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
        out
    }

    /// Whether the source's crypttab has a line.
    pub(crate) fn has_crypttab(&self) -> bool {
        !self.layout.arr(&["storage", "crypttab"]).is_empty()
    }

    /// The dracut for one kernel and one image: PLAIN's script, or TAB's for
    /// a source with a crypttab, whose warnings the terminal gets too
    /// (`dracut_tab_warn`!).
    pub(crate) fn dracut_one(&self, t: &str, plain: &str, tab: &str, k: &str, image: &str) -> Cmd {
        let one = |script: &str| Cmd::new(&["chroot", t, "sh", "-c", script, "sh", k, image]);
        if self.has_crypttab() {
            one(tab).warns()
        } else {
            one(plain)
        }
    }

    /// Whether the source's fstab swaps on a device (not a swap file: what
    /// initramfs-tools' resume hook and dracut's resume module look for).
    fn swap_device(&self) -> bool {
        self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            s(e, "type").as_deref() == Some("swap")
                && s(e, "spec").is_some_and(|sp| !sp.starts_with('/') || sp.starts_with("/dev/"))
        })
    }

    /// A source that hibernates into a swap file (`resume_offset`= on its
    /// kernel command line, a swap file in `storage.swaps`): the restore
    /// writes the file anew, at another physical offset, and the command
    /// line comes back as it was, so the restored system refuses to
    /// hibernate (systemd finds no swap at that offset; the kernel neither)
    /// until it is set to the new one.  Said, not rewritten (audit
    /// rewrite-5): nothing is lost, hibernation just stops working.
    pub(super) fn resume_offset_note(&mut self) {
        let Some(off) = self
            .layout
            .v
            .at(&["boot", "cmdline", "storage", "resume_offset"])
            .filter(|x| !x.is_null())
            // Older holt kept /proc/cmdline's newline on the last word.
            .map(|x| {
                x.as_str()
                    .map_or_else(|| x.compact(), |v| v.trim().to_string())
            })
        else {
            return;
        };
        let files: Vec<String> = self
            .layout
            .arr(&["storage", "swaps"])
            .iter()
            .filter(|sw| s(sw, "type").as_deref() == Some("file"))
            .filter_map(|sw| s(sw, "file"))
            .collect();
        if files.is_empty() {
            return;
        }
        let f = &files[0];
        self.notes.push(format!(
            "hibernation: the source hibernates into its swap file ({}; resume_offset={off} on its kernel command line), which the restore writes anew at another offset, so the restored system won't hibernate until resume_offset= is set to the new one: `btrfs inspect-internal map-swapfile -r {f}` on btrfs, or the first physical_offset `filefrag -v {f}` gives on ext4 or XFS, then in the boot loader's command line (and the initramfs's own resume configuration, if it has one)",
            files.join(", ")
        ));
    }

    /// What Gentoo's support leaves out, said at plan time rather than at
    /// run time or not at all (docs/design/gentoo-finish.md, GF1 and D4): a
    /// ZFS root (dracut and the generic ZFS path, untested) and split-usr
    /// (`boot.gentoo.split_usr`; the boot stage's os-prober bind fails on
    /// it) are refused; a musl CHOST is noted as untested.
    pub(super) fn gentoo_out_of_scope(&mut self) {
        if self.layout.arr(&["storage", "mounts"]).iter().any(|m| {
            s(m, "target").as_deref() == Some("/") && s(m, "fstype").as_deref() == Some("zfs")
        }) {
            self.problems.push("Gentoo on a ZFS root isn't supported by bko-holt load (its plan would be dracut and the generic ZFS path, which no Gentoo has been tested on)".into());
        }
        if self
            .layout
            .v
            .at(&["boot", "gentoo", "split_usr"])
            .and_then(Value::as_bool)
            == Some(true)
        {
            self.problems.push("Gentoo with split /usr (/bin isn't a link into /usr) isn't supported by bko-holt load: only merged-usr, the 23.0 profiles' layout".into());
        }
        if let Some(c) = self
            .layout
            .str_at(&["boot", "gentoo", "chost"])
            .filter(|c| c.contains("-linux-musl"))
        {
            self.notes.push(format!("Gentoo on musl (CHOST {c}): untested; bko-holt load plans it as it plans a glibc Gentoo"));
        }
    }

    /// Gentoo's initramfs step (docs/design/gentoo.md, decisions 2, 3 and
    /// 6): installkernel's generator as the dump read it, with bko-holt's
    /// own commands and no Portage or Python in the chroot.  dracut makes
    /// each kernel's image under the name installkernel gives it
    /// (/boot/initramfs-K.img), named on the command line: left to itself,
    /// dracut 112 could pick /efi/MACHINE-ID/K/initrd or
    /// /lib/modules/K/initrd.  Its host-only image keeps what the restored
    /// one had and the rescue system's chroot can't show it (the modules,
    /// the resume module and resume=; and its mode and owner, which dracut's
    /// umask would make 0600: `DRACUT_ONE_IMAGE_KEEP_MODE`).  `none` makes nothing.  ugrd
    /// remakes its own (load/ugrd.rs, GF7).  Everything else is
    /// refused by name: genkernel, a unified kernel image, an
    /// installkernel layout other than grub or compat, an image at
    /// /lib/modules/K/initrd (but not the one the package's install put
    /// there beside a kept generic UKI: `gentoo_uki_initrd_kept`).
    /// installkernel's .old copies come back with /boot as they were.
    pub(super) fn gentoo_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let ik = self
            .layout
            .v
            .at(&["boot", "initramfs", "installkernel"])
            .filter(|v| !v.is_null())
            .cloned();
        if let Some(ik) = &ik {
            let conf = s(ik, "conf").unwrap_or_else(|| "install.conf".into());
            match s(ik, "uki_generator").as_deref() {
                None | Some("" | "none") => {}
                Some(u) => self.problems.push(format!("Gentoo: {conf} says uki_generator={u}; bko-holt load doesn't make unified kernel images")),
            }
            match s(ik, "layout").as_deref() {
                // bls and uki: systemd-boot's (load/gentoo_bls.rs, GF5, GF8).
                Some("grub" | "compat" | "bls" | "uki") => {}
                Some(l) => self.problems.push(format!("Gentoo: {conf} says layout={l}; bko-holt load supports only installkernel's grub and compat layouts (the kernels and their images in /boot), and its bls and uki layouts with systemd-boot")),
                None => self.problems.push(format!("Gentoo: {conf} names no layout; bko-holt load supports only installkernel's grub and compat layouts (the kernels and their images in /boot), and its bls and uki layouts with systemd-boot")),
            }
        }
        for k in self
            .layout
            .arr(&["boot", "initramfs", "lib_modules_initrd"])
            .to_vec()
        {
            let k = k.as_str().unwrap_or_default();
            if self.gentoo_uki_initrd_kept(k) {
                self.notes.push(format!("Gentoo: kernel {k}'s initramfs at /lib/modules/{k}/initrd is what Gentoo's kernel install puts there with a prebuilt generic UKI: it came back from the backup as it was, and nothing is remade"));
                continue;
            }
            self.problems.push(self.gentoo_uki_initrd_unclear(k).unwrap_or_else(|| format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one")));
        }
        // systemd-boot's layouts, bls and uki: the kernels on the ESP, not
        // in /boot (load/gentoo_bls.rs; the prebuilt generic-uki is the
        // one unified kernel image kept, GF8).
        if let Some(l @ ("bls" | "uki")) = ik.as_ref().and_then(|ik| s(ik, "layout")).as_deref() {
            out.extend(self.gentoo_sd_layouts(t, l));
            return out;
        }
        // A dump without the field (no boot.initramfs.generator) recorded
        // nothing about /boot or dracut: said as that, not as "unknown".
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .map(str::to_string);
        match generator.as_deref() {
            None => self.problems.push("Gentoo: the dump records no initramfs generator (no boot.initramfs.generator): bko-holt load can't tell whether the kernels have an initramfs or what made it, and remakes only dracut's (or none); dump the source again with this bko-holt".into()),
            Some("dracut") => {
                // Kernels with an initramfs in /boot, remade or not: one whose
                // modules are missing keeps its restored image, with a note.
                let mut with_image = 0;
                for k in self.layout.arr(&["boot", "kernels", "installed"]).to_vec() {
                    let Some(v) = s(&k, "version") else { continue };
                    if k.get("dir").is_some_and(|d| !d.is_null()) || k.get("initrd_bytes").is_none_or(Value::is_null) {
                        continue;
                    }
                    with_image += 1;
                    if k.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                        self.notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so dracut can't remake its initramfs; the restored one stays"));
                        continue;
                    }
                    let image = format!("/boot/initramfs-{v}.img");
                    out.push(self.dracut_one(t, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, &v, &image)
                        .why(format!("kernel {v}'s initramfs, by the name installkernel gives it, with the restored image's modules, resume, mode and owner")));
                }
                if with_image == 0 {
                    self.problems.push("Gentoo: the initramfs generator is dracut, but no kernel in /boot has an initramfs to remake".into());
                }
            }
            Some("none") => {
                // Kernels with an image in /boot anyway (installkernel's
                // initrd_generator=none, the images another tool's): said
                // as seen, not "they boot without one" (GF1).
                let with_image: Vec<String> = self
                    .layout
                    .arr(&["boot", "kernels", "installed"])
                    .iter()
                    .filter(|k| k.get("dir").is_none_or(Value::is_null) && k.get("initrd_bytes").is_some_and(|b| !b.is_null()))
                    .filter_map(|k| s(k, "version"))
                    .collect();
                if with_image.is_empty() {
                    self.notes.push("Gentoo: no initramfs generator (installkernel's initrd_generator=none, or no initramfs in /boot): nothing is made, and the kernels boot without one, as on the source".into());
                } else {
                    self.notes.push(format!("Gentoo: installkernel's initrd_generator=none, but /boot still has an initramfs for {}: nothing is made, and the restored images stay as they were (grub-mkconfig still lists them)", with_image.join(", ")));
                }
            }
            Some("ugrd") => out.extend(self.gentoo_ugrd(t)),
            Some("genkernel") => self.problems.push("Gentoo: the initramfs is genkernel's; bko-holt load remakes only dracut's (or none)".into()),
            // The dump's fallback when /boot has images, no install.conf
            // names their generator, and neither genkernel nor dracut is
            // installed (GF1): a dracut image in their place would be
            // another thing, and there is no dracut to make it.
            Some("unknown") => self.problems.push("Gentoo: /boot has initramfs images, but no installkernel install.conf names their generator and neither dracut nor genkernel is installed: bko-holt load can't tell what made them (a hand-made cpio, better-initramfs, ugrd without installkernel?) and remakes only dracut's (or none)".into()),
            Some(other) => self.problems.push(format!("Gentoo: initramfs generator {other} isn't one bko-holt load can run (only dracut, or none)")),
        }
        let old: Vec<String> = self
            .layout
            .arr(&["boot", "kernels", "old_copies"])
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if !old.is_empty() {
            self.notes.push(format!("Gentoo: installkernel's .old copies in /boot ({}) came back as they were: grub-mkconfig lists them, and this stage doesn't remake them", old.join(", ")));
        }
        out
    }
}
