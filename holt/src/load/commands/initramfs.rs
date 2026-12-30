//! The initramfs made again, by the restored system's own tool.

use super::Builder;
use super::cmd::Cmd;
use super::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_EACH_KERNEL_TAB,
    DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, DRACUT_REBUILD_RESUME, KAOS_DRACUT,
    OPENMAMBA_DRACUT_EACH_KERNEL, OPENMAMBA_DRACUT_EACH_KERNEL_TAB, UPDATE_INITRAMFS_RESUME,
};
use crate::json::Value;
use crate::load::shell_quote;

/// The os-release ids of the systems whose packages are in an rpm database.
const RPM_IDS: [&str; 12] = [
    "fedora",
    "ultramarine",
    "nobara",
    "rocky",
    "almalinux",
    "centos",
    "rhel",
    "opensuse-tumbleweed",
    "opensuse-microos",
    "opensuse-leap",
    "aeon",
    "mageia",
];

/// `PikaOS`: what booster's own update-initramfs runs for each
/// kernel, without its dpkg-trigger and backup paths; host-only
/// as booster.yaml says, from the chroot's /sys (this machine's).
/// The same guard as dracut's loop.
const BOOSTER_EACH_KERNEL: &str = "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; k=${k##*/}; booster build --force --kernel-version \"$k\" \"/boot/booster.img-$k\" || exit; n=$((n + 1)); done; [ \"$n\" -gt 0 ]";

/// SCRIPT, run by a shell of the restored system at T, with ARGS (its $0
/// first).
fn chroot_sh(t: &str, script: &str, args: &[&str]) -> Cmd {
    Cmd::new(&[&["chroot", t, "sh", "-c", script], args].concat())
}

impl Builder<'_> {
    /// Why an old dump's package list can't be the source's (r2bugreport-4):
    /// before `boot.package_db`, dump read dpkg's database whenever there was
    /// one, then pacman's, before rpm's, so a Fedora, openSUSE or Mageia
    /// with dpkg or pacman installed recorded that list, without its
    /// kernel, initramfs generator and boot packages, and the boot stage
    /// would remake the wrong initramfs or none.  Such a list is known by
    /// what it lacks: every name an rpm database of the family records
    /// (`RPM_FAMILY_PACKAGES`), its GRUB 2, shim, `SELinux` policy, dracut and
    /// kernels alike; an rpm list has some of them even where its kernel
    /// flavour is one an old dump didn't record (openSUSE's
    /// kernel-default-base, EL's kernel-64k-core, Mageia's
    /// kernel-linus-latest).  Left out: `PCLinuxOS` and Qubes OS, a dump that
    /// has `boot.package_db`, and an empty list load gave dracut (layout.rs,
    /// `dracut_for_an_empty_list`; the user, 2026-12-22): that one names no
    /// other package manager's packages and is planned, with a note.  Nor is
    /// one meant that isn't there: a dump that couldn't read rpm's database
    /// has none, and found the generator by its program.  ostree and
    /// transactional-update systems take their own boot stage, which remakes
    /// no initramfs.
    pub(super) fn foreign_package_list(&self) -> Option<String> {
        // autorewritten
        use crate::load::layout::ASSUMED;
        let boot = |path: &[&str]| self.layout.v.at(&[&["boot"], path].concat());
        if boot(&["package_db"]).is_some() || boot(&["initramfs", ASSUMED]).is_some() {
            return None;
        }
        let id = self.layout.str_at(&["os", "id"])?;
        let packages = boot(&["packages"])?;
        let mut rpm_names = crate::boot::RPM_FAMILY_PACKAGES.iter();
        if !RPM_IDS.contains(&id) || rpm_names.any(|name| packages.get(name).is_some()) {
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
        // autorewritten
        let initramfs = self.layout.v.at(&["boot", "initramfs"])?;
        initramfs.get("generator")?;
        let generator = initramfs.get_str("generator");
        let known = match generator {
            Some(
                "prebuilt" | "mkinitcpio" | "dracut" | "mkinitfs" | "booster" | "initramfs-tools",
            ) => true,
            None | Some("tiny-initramfs") => initramfs.get_bool("update_initramfs") == Some(true),
            Some(_) => false,
        };
        if known {
            return None;
        }
        let packages = self.layout.v.at(&["boot", "packages"]);
        let none_listed = packages
            .and_then(Value::as_object)
            .is_some_and(Vec::is_empty);
        let why = if let Some(name) = generator {
            format!("the dump says {name}")
        } else if none_listed {
            "the dump's package list is empty".to_string()
        } else if let Some(error) = self.layout.str_at(&["boot", "packages_error"]) {
            format!("the dump couldn't read the package list: {error}")
        } else {
            "the dump found none".to_string()
        };
        Some(format!(
            "no initramfs generator bko-holt load knows ({why}), and the source has no update-initramfs: the initramfs can't be made again, so the restored images would stay as the source's"
        ))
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
        // autorewritten
        let update_initramfs = Cmd::new(&["chroot", t, "update-initramfs", "-u", "-k", "all"]);
        let step = match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("prebuilt") => return None,
            // KaOS: linux's pacman hook remakes both images Limine boots
            // (KAOS_DRACUT); it picks dracut or mkinitcpio itself, as on
            // the source.
            Some("dracut" | "mkinitcpio") if self.layout.str_at(&["os", "id"]) == Some("kaos") => {
                chroot_sh(t, KAOS_DRACUT, &[])
            }
            Some("mkinitcpio") => Cmd::new(&["chroot", t, "mkinitcpio", "-P"]),
            Some("dracut") => self.dracut(t),
            // Alpine (load/mkinitfs.rs): with the disk driver a target needs.
            Some("mkinitfs") => crate::load::mkinitfs::initramfs(t, &self.mkinitfs_features()),
            Some("booster") => chroot_sh(t, BOOSTER_EACH_KERNEL, &[]),
            Some("initramfs-tools") => {
                // It picked the resume device itself (RESUME unset or auto, a
                // swap device to pick): UPDATE_INITRAMFS_RESUME.
                let resume = self.layout.str_at(&["boot", "initramfs", "resume"]);
                let picks = resume.is_none_or(|r| r == "auto") && self.swap_device();
                let update = if picks {
                    chroot_sh(t, UPDATE_INITRAMFS_RESUME, &[])
                } else {
                    update_initramfs
                };
                self.crypt_swaps_view(t, update)
            }
            _ => update_initramfs,
        };
        Some(step)
    }

    /// Every initramfs remade by the source's dracut.
    fn dracut(&self, t: &str) -> Cmd {
        // autorewritten
        let has_package = |p: &str| self.layout.str_at(&["boot", "packages", p]).is_some();
        let (plain, tab) = if self.layout.str_at(&["os", "id"]) == Some("openmamba") {
            // openmamba: host-only, each kernel's image named, as its
            // installer and kernel package run dracut.
            (
                OPENMAMBA_DRACUT_EACH_KERNEL,
                OPENMAMBA_DRACUT_EACH_KERNEL_TAB,
            )
        } else if has_package("eos-dracut") || has_package("garuda-dracut-support") {
            // EndeavourOS with GRUB (eos-dracut) and Garuda
            // (garuda-dracut-support) both name each initramfs after its
            // kernel's package (/boot/initramfs-linux.img,
            // initramfs-linux-garuda.img), which dracut's own choice of path
            // would miss; their dracut-rebuild builds them, with fallbacks.
            // With a swap device, the resume module kept.
            return if self.swap_device() {
                chroot_sh(t, DRACUT_REBUILD_RESUME, &[])
            } else {
                Cmd::new(&["chroot", t, "dracut-rebuild"])
            };
        } else if self.is_openmandriva() {
            // OpenMandriva: lsinitrd can't read its images (bsdcpio).
            return chroot_sh(t, DRACUT_EACH_KERNEL_BSDTAR, &[]);
        } else {
            (DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_TAB)
        };
        if self.has_crypttab() {
            chroot_sh(t, tab, &[]).warns()
        } else {
            chroot_sh(t, plain, &[])
        }
    }

    /// initramfs-tools' command INNER, run inside `CRYPT_SWAPS_VIEW` when
    /// the source has a LUKS swap in crypttab (`luks_swaps`): the
    /// restored images' line for it stays in the remade ones.  Without
    /// one, INNER as it is.  The script looks for a name device-mapper
    /// escapes by the name its node has (`dm_escaped`).
    fn crypt_swaps_view(&self, t: &str, inner: Cmd) -> Cmd {
        // autorewritten
        let names = self.luks_swaps();
        if names.is_empty() {
            return inner;
        }
        let escaped = names.iter().filter_map(|name| {
            let node = crate::sys::dm_escaped(name);
            let case = format!("({}) x={};; ", shell_quote(name), shell_quote(&node));
            (node != *name).then_some(case)
        });
        let nodes: String = escaped.collect();
        let mut view = CRYPT_SWAPS_VIEW.to_string();
        if !nodes.is_empty() {
            view = view.replace(
                "$(readlink -f \"/dev/mapper/$x\")",
                &format!("$(case $x in {nodes}esac; readlink -f \"/dev/mapper/$x\")"),
            );
        }
        let why = format!(
            "initramfs-tools: {} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, \
             from RESUME, else from /proc/swaps, where the source had its swap on and this chroot has none\n\
             so the restored images are read first (unmkinitramfs), and each of these whose line they have is shown in the chroot's /proc/swaps \
             (a file of the rescue's bound over it) while the initramfs is remade, then taken away; nothing is turned on or written on the target\n\
             a remade image set without that line is a warning",
            names.join(", ")
        );
        let mut argv = ["sh", "-c", &view, "sh", t].map(str::to_string).to_vec();
        argv.extend(names);
        argv.push("--".into());
        argv.extend(inner.argv);
        Cmd {
            argv,
            why: Some(why),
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
        // autorewritten
        let mut out: Vec<String> = Vec::new();
        for device in self.layout.arr(&["storage", "dm_devices"]) {
            let is_luks = device.str_at(&["dm", "target"]) == Some("crypt")
                && device
                    .str_at(&["dm", "crypt_type"])
                    .is_some_and(|c| c.starts_with("LUKS"));
            if !is_luks || device.str_at(&["content", "type"]) != Some("swap") {
                continue;
            }
            let Some(dm_name) = device.str_at(&["dm", "dm_name"]) else {
                continue;
            };
            let uuid = device.str_at(&["dm", "luks_uuid"]);
            let entry = self.layout.crypttab_entry(dm_name, uuid);
            let Some(name) = entry.and_then(|e| e.get_str("name")) else {
                continue;
            };
            let safe = crate::sys::safe_dev_name(name)
                && !name.starts_with('-')
                && !name.contains(char::is_whitespace);
            if safe && !out.iter().any(|n| n == name) {
                out.push(name.to_string());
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
        let args = ["sh", k, image];
        if self.has_crypttab() {
            chroot_sh(t, tab, &args).warns()
        } else {
            chroot_sh(t, plain, &args)
        }
    }

    /// Whether the source's fstab swaps on a device (not a swap file: what
    /// initramfs-tools' resume hook and dracut's resume module look for).
    fn swap_device(&self) -> bool {
        let on_device = |spec: &str| !spec.starts_with('/') || spec.starts_with("/dev/");
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        lines.any(|e| e.get_str("type") == Some("swap") && e.get_str("spec").is_some_and(on_device))
    }

    /// A source that hibernates into a swap file (`resume_offset`= on its
    /// kernel command line, a swap file in `storage.swaps`): the restore
    /// writes the file anew, at another physical offset, and the command
    /// line comes back as it was, so the restored system refuses to
    /// hibernate (systemd finds no swap at that offset; the kernel neither)
    /// until it is set to the new one.  Said, not rewritten (audit
    /// rewrite-5): nothing is lost, hibernation just stops working.
    pub(super) fn resume_offset_note(&mut self) {
        // autorewritten
        let offset = ["boot", "cmdline", "storage", "resume_offset"];
        let Some(offset) = self.layout.v.at(&offset).filter(|v| !v.is_null()) else {
            return;
        };
        // Older holt kept /proc/cmdline's newline on the last word.
        let offset = offset
            .as_str()
            .map_or_else(|| offset.compact(), |v| v.trim().to_string());
        let swaps = self.layout.arr(&["storage", "swaps"]).iter();
        let files: Vec<&str> = swaps
            .filter(|swap| swap.get_str("type") == Some("file"))
            .filter_map(|swap| swap.get_str("file"))
            .collect();
        let Some(first) = files.first() else {
            return;
        };
        self.notes.push(format!(
            "hibernation: the source hibernates into its swap file ({}; resume_offset={offset} on its kernel command line), which the restore writes anew at another offset, so the restored system won't hibernate until resume_offset= is set to the new one: `btrfs inspect-internal map-swapfile -r {first}` on btrfs, or the first physical_offset `filefrag -v {first}` gives on ext4 or XFS, then in the boot loader's command line (and the initramfs's own resume configuration, if it has one)",
            files.join(", ")
        ));
    }

    /// What Gentoo's support leaves out, said at plan time rather than at
    /// run time or not at all (docs/design/gentoo-finish.md, GF1 and D4): a
    /// ZFS root (dracut and the generic ZFS path, untested) and split-usr
    /// (`boot.gentoo.split_usr`; the boot stage's os-prober bind fails on
    /// it) are refused; a musl CHOST is noted as untested.
    pub(super) fn gentoo_out_of_scope(&mut self) {
        // autorewritten
        let layout = self.layout;
        let mut mounts = layout.arr(&["storage", "mounts"]).iter();
        if mounts.any(|m| m.get_str("target") == Some("/") && m.get_str("fstype") == Some("zfs")) {
            self.problems.push("Gentoo on a ZFS root isn't supported by bko-holt load (its plan would be dracut and the generic ZFS path, which no Gentoo has been tested on)".into());
        }
        if layout.v.bool_at(&["boot", "gentoo", "split_usr"]) == Some(true) {
            self.problems.push("Gentoo with split /usr (/bin isn't a link into /usr) isn't supported by bko-holt load: only merged-usr, the 23.0 profiles' layout".into());
        }
        let chost = layout.str_at(&["boot", "gentoo", "chost"]);
        if let Some(c) = chost.filter(|c| c.contains("-linux-musl")) {
            self.notes.push(format!("Gentoo on musl (CHOST {c}): untested; bko-holt load plans it as it plans a glibc Gentoo"));
        }
    }

    /// Gentoo's initramfs step (docs/design/gentoo.md, decisions 2, 3 and
    /// 6): installkernel's generator as the dump read it, with bko-holt's
    /// own commands and no Portage or Python in the chroot.  `none` makes
    /// nothing.  ugrd remakes its own (load/ugrd.rs, GF7).  Everything else is
    /// refused by name: genkernel, a unified kernel image, an
    /// installkernel layout other than grub or compat, an image at
    /// /lib/modules/K/initrd (but not the one the package's install put
    /// there beside a kept generic UKI: `gentoo_uki_initrd_kept`).
    /// installkernel's .old copies come back with /boot as they were.
    pub(super) fn gentoo_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        let installkernel = layout.v.at(&["boot", "initramfs", "installkernel"]);
        let installkernel = installkernel.filter(|v| !v.is_null());
        if let Some(installkernel) = installkernel {
            self.gentoo_installkernel_problems(installkernel);
        }
        self.gentoo_lib_modules_initrds();
        // systemd-boot's layouts, bls and uki: the kernels on the ESP, not
        // in /boot (load/gentoo_bls.rs; the prebuilt generic-uki is the
        // one unified kernel image kept, GF8).
        if let Some(l @ ("bls" | "uki")) = installkernel.and_then(|ik| ik.get_str("layout")) {
            return self.gentoo_sd_layouts(t, l).into_iter().collect();
        }
        let mut out = Vec::new();
        match layout.str_at(&["boot", "initramfs", "generator"]) {
            // The dump recorded nothing about /boot or dracut: said as that,
            // not as "unknown".
            None => self.problems.push("Gentoo: the dump records no initramfs generator (no boot.initramfs.generator): bko-holt load can't tell whether the kernels have an initramfs or what made it, and remakes only dracut's (or none); dump the source again with this bko-holt".into()),
            Some("dracut") => out = self.gentoo_dracut(t),
            Some("none") => self.gentoo_no_generator_note(),
            Some("ugrd") => out.extend(self.gentoo_ugrd(t)),
            Some("genkernel") => self.problems.push("Gentoo: the initramfs is genkernel's; bko-holt load remakes only dracut's (or none)".into()),
            // The dump's fallback when /boot has images, no install.conf
            // names their generator, and neither genkernel nor dracut is
            // installed (GF1): a dracut image in their place would be
            // another thing, and there is no dracut to make it.
            Some("unknown") => self.problems.push("Gentoo: /boot has initramfs images, but no installkernel install.conf names their generator and neither dracut nor genkernel is installed: bko-holt load can't tell what made them (a hand-made cpio, better-initramfs, ugrd without installkernel?) and remakes only dracut's (or none)".into()),
            Some(other) => self.problems.push(format!("Gentoo: initramfs generator {other} isn't one bko-holt load can run (only dracut, or none)")),
        }
        let old = layout.arr(&["boot", "kernels", "old_copies"]).iter();
        let old: Vec<&str> = old.filter_map(Value::as_str).collect();
        if !old.is_empty() {
            self.notes.push(format!("Gentoo: installkernel's .old copies in /boot ({}) came back as they were: grub-mkconfig lists them, and this stage doesn't remake them", old.join(", ")));
        }
        out
    }

    /// What installkernel's own configuration asks for that load doesn't do.
    fn gentoo_installkernel_problems(&mut self, installkernel: &Value) {
        // autorewritten
        let conf = installkernel.get_str("conf").unwrap_or("install.conf");
        let uki = installkernel.get_str("uki_generator").unwrap_or_default();
        if !matches!(uki, "" | "none") {
            self.problems.push(format!("Gentoo: {conf} says uki_generator={uki}; bko-holt load doesn't make unified kernel images"));
        }
        let says = match installkernel.get_str("layout") {
            // bls and uki: systemd-boot's (load/gentoo_bls.rs, GF5, GF8).
            Some("grub" | "compat" | "bls" | "uki") => return,
            Some(other) => format!("says layout={other}"),
            None => "names no layout".to_string(),
        };
        self.problems.push(format!("Gentoo: {conf} {says}; bko-holt load supports only installkernel's grub and compat layouts (the kernels and their images in /boot), and its bls and uki layouts with systemd-boot"));
    }

    /// The kernels with an initramfs at /lib/modules/K/initrd: kept, or a
    /// problem.
    fn gentoo_lib_modules_initrds(&mut self) {
        // autorewritten
        let layout = self.layout;
        for k in layout.arr(&["boot", "initramfs", "lib_modules_initrd"]) {
            let k = k.as_str().unwrap_or_default();
            if self.gentoo_uki_initrd_kept(k) {
                self.notes.push(format!("Gentoo: kernel {k}'s initramfs at /lib/modules/{k}/initrd is what Gentoo's kernel install puts there with a prebuilt generic UKI: it came back from the backup as it was, and nothing is remade"));
                continue;
            }
            let unclear = self.gentoo_uki_initrd_unclear(k);
            self.problems.push(unclear.unwrap_or_else(|| format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one")));
        }
    }

    /// Gentoo's kernels with an initramfs in /boot, each with its version.
    fn gentoo_boot_images(&self) -> Vec<(&Value, &str)> {
        let is_null = |k: &Value, key: &str| k.get(key).is_none_or(Value::is_null);
        let kernels = self.layout.arr(&["boot", "kernels", "installed"]).iter();
        kernels
            .filter(|k| is_null(k, "dir") && !is_null(k, "initrd_bytes"))
            .filter_map(|k| Some((k, k.get_str("version")?)))
            .collect()
    }

    /// dracut makes each kernel's image under the name installkernel gives it
    /// (/boot/initramfs-K.img), named on the command line: left to itself,
    /// dracut 112 could pick /efi/MACHINE-ID/K/initrd or
    /// /lib/modules/K/initrd.  Its host-only image keeps what the restored
    /// one had and the rescue system's chroot can't show it (the modules,
    /// the resume module and resume=; and its mode and owner, which dracut's
    /// umask would make 0600: `DRACUT_ONE_IMAGE_KEEP_MODE`).  A kernel whose
    /// modules are missing keeps its restored image, with a note.
    fn gentoo_dracut(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let (mut out, mut notes) = (Vec::new(), Vec::new());
        let images = self.gentoo_boot_images();
        let none = images.is_empty();
        for (kernel, v) in images {
            if kernel.get_bool("modules_installed") != Some(true) {
                notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so dracut can't remake its initramfs; the restored one stays"));
                continue;
            }
            let (plain, tab) = (DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB);
            let step = self.dracut_one(t, plain, tab, v, &format!("/boot/initramfs-{v}.img"));
            out.push(step.why(format!("kernel {v}'s initramfs, by the name installkernel gives it, with the restored image's modules, resume, mode and owner")));
        }
        self.notes.extend(notes);
        if none {
            self.problems.push("Gentoo: the initramfs generator is dracut, but no kernel in /boot has an initramfs to remake".into());
        }
        out
    }

    /// Kernels with an image in /boot anyway (installkernel's
    /// `initrd_generator=none`, the images another tool's) are said as seen,
    /// not "they boot without one" (GF1).
    fn gentoo_no_generator_note(&mut self) {
        // autorewritten
        let images = self.gentoo_boot_images().into_iter();
        let versions: Vec<&str> = images.map(|(_, version)| version).collect();
        let note = if versions.is_empty() {
            "Gentoo: no initramfs generator (installkernel's initrd_generator=none, or no initramfs in /boot): nothing is made, and the kernels boot without one, as on the source".to_string()
        } else {
            format!(
                "Gentoo: installkernel's initrd_generator=none, but /boot still has an initramfs for {}: nothing is made, and the restored images stay as they were (grub-mkconfig still lists them)",
                versions.join(", ")
            )
        };
        self.notes.push(note);
    }
}
