//! The boot stage: the restored system made to start here.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::{Cmd, dq_escape, safe_target_subpath};
use super::efidirs::dir_has;
use super::grub::drakx_install_sh;
use super::names::s;
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::mounts_btrfs;
use crate::load::{RUN_DIR, shell_quote};

/// The start of a script run in the restored system's chroot that labels
/// with its `SELinux` policy: it exits 0 unless `SELinux` is enabled there, and
/// has setfiles and the policy's `file_contexts`, which it leaves in $f.
pub(super) const SELINUX_SETFILES_GATE: &str = "[ -f /etc/selinux/config ] || exit 0; . /etc/selinux/config; [ \"${SELINUX:-disabled}\" != disabled ] || exit 0; f=/etc/selinux/${SELINUXTYPE:-targeted}/contexts/files/file_contexts; [ -f \"$f\" ] && command -v setfiles >/dev/null || exit 0; ";

/// `bko-holt log-copy ROOT DIR` (logcopy.rs): this restore's log, from
/// `RUN_DIR/log`, into DIR (`/var/log/bko-holt`) of the restored system
/// whose root is ROOT, made from outside the chroot by bko-holt itself: a
/// link on the way is followed inside ROOT, as a chroot would, and what is
/// in the log's place is replaced, never written through (ext-audit 003).
/// A ROOT with a link on its way is refused, and a DIR that leads into
/// ROOT's /dev, /proc, /sys or /run (the rescue host's own while this
/// stage binds them in) gets no copy.
pub(crate) fn log_copy(root: &str, dir: &str) -> Cmd {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    Cmd::new(&[exe.as_str(), "log-copy", root, dir])
}

impl Builder<'_> {
    /// `OpenMandriva` Lx ROME (docs/design/openmandriva.md): no shim, GRUB 2
    /// as grub2-install wrote it, dracut over libarchive's bsdcpio.
    pub(crate) fn is_openmandriva(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("openmandriva")
    }

    /// The boot stage: the inactive boot environments the restore filled
    /// unmounted first (`load/zfs_be.rs`), and the held-back readonly=on set
    /// last, whatever the system.
    ///
    /// The key steps (`Cmd::key_step`: the restored key files' keyslots,
    /// GELI's setkey, the ZFS key file checks) come first, after the
    /// stage's first note, then `Cmd::keys_wipe`, then the rest: every key
    /// file is gone before anything from the restored system runs
    /// (holt-json.md's open question 25, approved 2026-12-10 by the user).
    pub(super) fn boot(&mut self) -> Vec<Cmd> {
        let stage = self.boot_stage();
        // A disk that boots by BIOS too, whose BIOS boot code this stage
        // doesn't write (load/biosboot.rs): a WARNING.
        if self.fam.is_none() {
            self.bios_core_note(&stage);
        }
        let (keys, mut out): (Vec<Cmd>, Vec<Cmd>) = stage.into_iter().partition(|c| c.key_step);
        let at = usize::from(out.first().is_some_and(Cmd::is_note));
        let mut first = keys;
        first.push(Cmd::keys_wipe());
        first.extend(self.be_activate_cmds());
        first.extend(self.be_unmount_cmds());
        first.extend(self.tree_esp_unmount_cmds());
        first.extend(self.tree_esp_boot_efi_mount());
        out.splice(at..at, first);
        out.append(&mut self.rules_later);
        out.extend(self.readonly_sets());
        out
    }

    fn boot_stage(&mut self) -> Vec<Cmd> {
        if let Some(fam) = self.fam {
            return self.other_boot(fam);
        }
        if let Some(d) = crate::load::deepin::of(&self.layout.v) {
            return self.deepin_boot(&d.clone());
        }
        if let Some(n) = crate::load::nitrux::of(&self.layout.v) {
            return self.nitrux_boot(&n.clone());
        }
        if let Some(o) = crate::load::ostree::of(&self.layout.v) {
            return self.ostree_boot(&o.clone());
        }
        if let Some(a) = crate::load::abroot::of(&self.layout.v) {
            return self.abroot_boot(&a.clone());
        }
        if let Some(sc) = crate::load::snapcore::of(&self.layout.v) {
            return self.snapcore_boot(&sc.clone());
        }
        if let Some(th) = crate::load::tinyhat::of(&self.layout.v) {
            return self.tinyhat_boot(&th.clone());
        }
        if let Some(pp) = crate::load::puppy::of(&self.layout.v) {
            return self.puppy_boot(&pp.clone());
        }
        if let Some(e) = crate::load::easyos::of(&self.layout.v) {
            return self.easyos_boot(&e.clone());
        }
        if let Some(x) = crate::load::transactional::of(&self.layout.v) {
            return self.transactional_boot(&x.clone());
        }
        if let Some(k) = crate::load::kdelinux::of(&self.layout.v) {
            return self.kdelinux_boot(&k.clone());
        }
        if let Some(g) = crate::load::gnomeos::of(&self.layout.v) {
            return self.gnomeos_boot(&g.clone());
        }
        if let Some(st) = crate::load::steamos::of(&self.layout.v) {
            return self.steamos_boot(&st.clone());
        }
        if let Some(z) = crate::load::zimaos::of(&self.layout.v) {
            return self.zimaos_boot(&z.clone());
        }
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        out.push(Cmd::note(format!("refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)")));
        out.extend(self.restored_key_files(&t));
        // A key file inside the restored tree must be the key the pool was
        // made with (load/zfsbootmenu.rs).
        out.extend(self.zfs_key_file_checks(&t).into_iter().map(Cmd::key_step));
        // Translate dataset pool prefixes through self.zname() so a renamed
        // target pool (when the rescue host already has a pool of the same
        // name) never touches the host pool's keylocation or cachefile.
        out.extend(self.key_locations());
        for p in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let here = self.zname(&s(p, "name").unwrap_or_default());
            if self.pools.contains(&here)
                && !self
                    .layout
                    .v
                    .at(&["storage", "zfs", "zpool_cache"])
                    .is_none_or(Value::is_null)
            {
                out.push(
                    Cmd::new(&[
                        "zpool",
                        "set",
                        &format!("cachefile={t}/etc/zfs/zpool.cache"),
                        &here,
                    ])
                    .why("the restored system's zpool.cache names the new pool"),
                );
            }
        }
        // The target is mounted with the source's own options (dracut
        // records the root's in the initramfs it makes), so what this stage
        // reads gets its atime bumped: each file's atime, as the restore
        // set it, is kept here and put back at the end.
        out.extend(self.root_atime_remount(&t));
        out.push(self.atimes_cmd(&t, "if-missing"));
        let kept_at = out.len();
        out.extend(self.rewrite_cmd(false));
        // LVM's devices file (RHEL, Fedora): LVM run in the chroot (by dracut)
        // would record the rescue system's names for the PVs in it; it's
        // put back as restored when the chroot's work is done.  Kept only
        // when no copy is kept yet (audit cmds2-5): a boot stage that
        // stopped or failed between the two leaves the chroot's rewrite in
        // the tree, and a run again keeps the first run's copy, not that.
        // The copy is made under .new names and renamed, the parent's
        // mtime last (it says the copy is whole).  The put-back removes
        // that first: a run again after a stop in between takes the file
        // from the tree, where it's back by then, never a copy half gone.
        // Another restore's copy is gone before this stage's first step
        // (load/kept.rs).
        let devdir = format!("{t}/etc/lvm/devices");
        let (qdevdir, qlvm) = (shell_quote(&devdir), shell_quote(&format!("{t}/etc/lvm")));
        let kept = format!("{RUN_DIR}/lvm-devices");
        out.push(Cmd::new(&["sh", "-c", &format!("[ ! -e {kept}.parent ] || exit 0; rm -rf {kept} {kept}.new {kept}.parent.new; [ ! -d {qdevdir} ] || {{ cp -a {qdevdir} {kept}.new && touch -r {qlvm} {kept}.parent.new && mv {kept}.new {kept} && mv {kept}.parent.new {kept}.parent; }}")]).why("the restored LVM devices file, kept (unless a boot stage that didn't end kept it)"));
        let lvm_devices_back =
            Cmd::new(&["sh", "-c", &format!("[ ! -d {kept} ] || {{ rm -rf {qdevdir} && cp -a {kept} {qdevdir} && touch -r {kept}.parent {qlvm} && rm -f {kept}.parent && rm -rf {kept}; }}")]).why("the restored LVM devices file, put back");
        for d in ["dev", "proc", "sys", "run"] {
            out.push(Cmd::new(&[
                "mount",
                "--rbind",
                "--make-rslave",
                &format!("/{d}"),
                &format!("{t}/{d}"),
            ]));
        }
        // NixOS and Guix System (crate::store): their notes and paths.
        let store = crate::store::system(self.layout.str_at(&["os", "id"]));
        let gentoo = self.layout.str_at(&["os", "id"]) == Some("gentoo");
        let slackware = self.layout.str_at(&["os", "id"]) == Some("slackware");
        let mageia = self.layout.str_at(&["os", "id"]) == Some("mageia");
        let pclinuxos = self.is_pclinuxos();
        let openmandriva = self.is_openmandriva();
        let solus = self.solus_cbm();
        let truenas = self.truenas().is_some();
        if let Some(why) = self.foreign_package_list() {
            self.problems.push(why);
        } else if truenas {
            // Each boot environment's initrd came back with it (the truenas
            // arm's note says so).
        } else if self.is_mocaccino() {
            // MocaccinoOS (load/mocaccino.rs): mocaccino-dracut's images.
            let cmds = self.mocaccino_initramfs(&t);
            out.extend(cmds);
        } else if gentoo {
            self.gentoo_out_of_scope();
            let cmds = self.gentoo_initramfs(&t);
            out.extend(cmds);
        } else if solus {
            // Solus: each kernel package ships its initrd, and
            // clr-boot-manager's copies came back with the ESP; one rebuilt
            // here would be host-only, and CBM would never copy it.
            self.notes.push("Solus: each kernel's initrd came prebuilt in its package (/usr/lib64/kernel/initrd-com.solus-project.*), and clr-boot-manager's copies of them came back with the ESP; nothing to rebuild".into());
        } else if slackware {
            self.slackware_device_names();
            let cmds = self.slackware_initramfs(&t);
            out.extend(cmds);
        } else if store.is_none() && self.mkinitrd_rh() {
            let cmds = self.mkinitrd_rh_initramfs(&t);
            out.extend(cmds);
        } else if store.is_none() && self.mkinitrd_rh_images_of_dracut() {
            let cmds = self.dracut_initrd_images(&t);
            out.extend(cmds);
        } else if let Some(why) = self.no_initramfs_generator().filter(|_| store.is_none()) {
            self.problems.push(why);
        } else {
            match self.initramfs(&t) {
                _ if store.is_some() && self.layout.uefi() => self.notes.push(store.map_or("", |s| s.initramfs_uefi).into()),
                _ if store.is_some() => self.notes.push(store.map_or("", |s| s.initramfs_bios).into()),
                Some(c) => out.push(c),
                None => self.notes.push("the initramfs came prebuilt with the kernel and was restored with it; nothing to rebuild".into()),
            }
        }
        let loader = self
            .layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("unknown")
            .to_string();
        let uefi = self.layout.uefi();
        let via_shim = self
            .layout
            .v
            .at(&["boot", "loader", "via_shim"])
            .and_then(Value::as_bool)
            == Some(true);
        let secure_boot = self
            .layout
            .v
            .at(&["firmware", "secure_boot"])
            .and_then(Value::as_bool)
            == Some(true);
        match (loader.as_str(), uefi) {
            // Proxmox VE on ZFS root: proxmox-boot-tool owns the ESPs, which
            // nothing mounts and the archive doesn't hold; it rebuilds them
            // (docs/design/proxmox.md, decision 3), whatever the loader.
            // TrueNAS (load/truenas.rs): GRUB on every boot-pool disk, both
            // firmwares, each ESP, and the menu of every boot environment.
            _ if truenas => {
                let cmds = self.truenas_boot_cmds(&t);
                out.extend(cmds);
            }
            _ if self.proxmox_boot().is_some() => {
                let cmds = self.proxmox_boot_cmds(&t, via_shim);
                out.extend(cmds);
            }
            // ZFSBootMenu (load/zfsbootmenu.rs): no loader installed, its
            // images came back with the ESP; the initramfs step above and
            // efi_entries below are all it needs.
            ("zfsbootmenu", true) => {
                let cmds = self.zfsbootmenu_boot_cmds();
                out.extend(cmds);
            }
            // Gentoo through shim: grub-install would put an unsigned GRUB
            // where the signed one is.
            // Solus (docs/design/solus.md, decision 4): clr-boot-manager's
            // shim (bootloaderx64.efi), MokManager, systemd-boot (as
            // grubx64.efi), every kernel and initrd it copied, and the
            // entries came back with the ESP, at /boot; they hold no machine
            // identity beyond the UUIDs format keeps.  No bootctl install
            // (an unsigned systemd-boot over the shim), no clr-boot-manager:
            // only the boot entry is made (efi_entries, solus_entry).
            ("systemd-boot", true) if solus => {
                self.notes.push("Solus: clr-boot-manager's shim, MokManager, systemd-boot, kernels, initrds and loader entries are the restored ESP's; only the boot entry is made".into());
                self.notes.push("Solus: clr-boot-manager isn't run: in the rescue system LoaderDevicePartUUID names the rescue stick's ESP, and with --path it runs in image mode, which writes a plain systemd-boot over the shim at EFI/BOOT/BOOTX64.EFI; the restored system's next `eopkg up` runs `clr-boot-manager update` itself".into());
                self.notes.push("Solus: on other hardware with Secure Boot on, Solus's key must be enrolled again: solus-enroll-me.cer, at the ESP's root, from MokManager on the first boot".into());
            }
            (other, true) if solus => {
                self.problems.push(format!("Solus with clr-boot-manager: the dump found boot loader {other}, not its systemd-boot, so bko-holt load can't tell what to keep"));
            }
            // BIOS: clr-boot-manager's GRUB2 backend (docs/design/solus.md,
            // decision 2), which nothing here covers.
            (_, false) if solus => {
                self.problems.push("Solus on BIOS (clr-boot-manager's GRUB2 backend) isn't supported by bko-holt load; only UEFI Solus is".into());
            }
            (_, true) if gentoo && via_shim => {
                self.problems.push(format!("Gentoo through shim (Secure Boot, {loader}): bko-holt load would write an unsigned boot loader over the signed one, and doesn't support it"));
            }
            // Gentoo with Secure Boot on and no shim: the owner's own keys
            // (sbctl, installkernel's SECUREBOOT_SIGN_KEY) signed its
            // loader, and grub-install would put an unsigned one in its
            // place that the firmware won't start (GF1, D3).
            (_, true) if gentoo && secure_boot => {
                self.problems.push(format!("Gentoo with Secure Boot on and no shim ({loader} signed with the owner's own keys, as sbctl or SECUREBOOT_SIGN_KEY do): bko-holt load would write an unsigned boot loader that the firmware won't start under Secure Boot, and doesn't support it"));
            }
            // NixOS and Guix System: grub.cfg is written by
            // switch-to-configuration (guix system reconfigure), which would
            // install GRUB on the source's device names (here, the rescue
            // system's disks).  The restored grub.cfg names the filesystems
            // by UUID (or label), which the new ones keep: only the boot
            // code is installed.  NixOS's store keeps its GRUB, whose
            // grub-install does it, the newest in the store.  Guix's has
            // none (guix system init ran the installer's, and a
            // reconfigure's is garbage-collectable): the source's own
            // boot.img and core.img, which grub-install left in
            // /boot/grub/i386-pc and the restore brought back, are written
            // to each disk by the rescue system's grub-bios-setup, outside
            // the chroot, which patches their sector addresses for it.
            ("grub", false) if store.is_some() => {
                if let Some(st) = store {
                    let devs = self.grub_bios_devices();
                    if devs.is_empty() {
                        self.problems
                            .push("BIOS GRUB: no disk's MBR holds GRUB".into());
                    }
                    self.grub_mbr_left_out(&devs);
                    let qt = shell_quote(&t);
                    match st.grub_install {
                        Some(install) => {
                            let pick = st.bios_grub_pick(&t);
                            for d in devs {
                                let qd = shell_quote(&d);
                                out.push(Cmd::new(&["sh", "-c", &format!("{pick}; chroot {qt} \"$g/{install}\" --target=i386-pc --boot-directory=/boot {qd}")]).why(format!("{}'s GRUB; the restored grub.cfg stays", st.store_name)));
                            }
                        }
                        None => {
                            let dir = format!("{t}{}/i386-pc", self.grub_dir());
                            let missing: Vec<&str> = ["boot_img", "core_img"]
                                .into_iter()
                                .filter(|k| {
                                    self.layout
                                        .v
                                        .at(&["boot", "store", k])
                                        .and_then(Value::as_bool)
                                        == Some(false)
                                })
                                .collect();
                            if !missing.is_empty() {
                                self.problems.push(format!(
                                "{}: the source's {}/i386-pc has no {}, which grub-install leaves there and bko-holt load writes to the new disk's MBR and BIOS boot partition (its store has no GRUB to install with)",
                                st.name,
                                self.grub_dir(),
                                missing.iter().map(|k| k.replace('_', ".")).collect::<Vec<_>>().join(" or ")
                            ));
                            }
                            if let Some(why) = self.store_core_img_moved(st) {
                                self.problems.push(why);
                            }
                            let q = shell_quote(&dir);
                            for d in devs {
                                let (qd, ed) = (shell_quote(&d), dq_escape(&d));
                                out.push(
                                Cmd::new(&[
                                    "sh",
                                    "-c",
                                    &format!("d={q}; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ] || {{ echo \"$d: no boot.img or core.img (the source's, restored with /boot/grub) to write to {ed}\" >&2; exit 1; }}; grub-bios-setup --directory=\"$d\" {qd}"),
                                ])
                                .why(format!("{}'s own boot.img and core.img, restored in {}/i386-pc; the rescue's grub-bios-setup writes them to the new disk", st.name, self.grub_dir())),
                            );
                            }
                        }
                    }
                    if let Some(n) = st.bios_grub {
                        self.notes.push(n.into());
                    }
                    self.check_store_grub_cfg(st);
                }
            }
            ("grub", false) => {
                let devs = self.grub_bios_devices();
                if devs.is_empty() {
                    self.problems.push("BIOS GRUB: no install device in debconf's grub-pc/install_devices or in any MBR".into());
                }
                self.grub_mbr_left_out(&devs);
                for d in devs {
                    out.push(self.grub_bios_install(&t, &d));
                }
                // Only where debconf holds the answer (Debian and its
                // derivatives: dpkg's grub-pc asked it).  Arch, Fedora,
                // Chimera, Void and the rest have no debconf to go stale.
                if self
                    .layout
                    .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
                    .is_some()
                {
                    self.notes.push("debconf's grub-pc/install_devices still names the source's disks; `dpkg-reconfigure grub-pc` on the restored system fixes it".into());
                }
                if mageia {
                    if let Some(d) = self.grub_bios_devices().first() {
                        out.push(drakx_install_sh(&t, d, "Mageia", "grub2-common"));
                        self.notes.push(format!("Mageia: /boot/grub2/install.sh, which grub2-common's update runs again, names the disk GRUB went on, {d} here, by its /dev/disk/by-id name (decision 11 of docs/design/mageia.md); a USB disk, or one with no such name, leaves it naming the source's disk, which needs editing if the restored machine names that disk otherwise"));
                    }
                }
                if pclinuxos {
                    if let Some(d) = self.grub_bios_devices().first() {
                        out.push(drakx_install_sh(&t, d, "PCLinuxOS", "grub2"));
                        self.notes.push(format!("PCLinuxOS: /boot/grub2/install.sh, which grub2's update runs again, names the disk GRUB went on, {d} here, by its /dev/disk/by-id name (docs/design/pclinuxos.md); a USB disk, or one with no such name, leaves it naming the source's disk, which needs editing if the restored machine names that disk otherwise"));
                    }
                }
                self.remake_grub_cfg(&t, &mut out);
            }
            // AnduinOS's own GRUB, signed on the machine with its MOK, behind
            // shim (docs/design/anduinos.md, decision 3): shim, MokManager
            // and the signed GRUB come back with the ESP.  Its grub-install
            // is plain GRUB's and would write an unsigned image over the
            // signed one, so only grub.cfg is remade.  Without shim or a
            // MOK (BIOS, a GRUB booted directly, Ubuntu's signed GRUB from
            // before 2.0.5) it's Ubuntu's, below.  Its erase-disk install
            // is a BIOS install too (a BIOS boot partition, and
            // grub-install --target=i386-pc): that's made again, since the
            // i386-pc target writes only the MBR, the BIOS boot partition
            // and /boot/grub/i386-pc, never the ESP.
            ("grub", true) if self.anduinos_signed_grub(via_shim) => {
                self.notes.push(self.anduinos_mok_note());
                for d in self.grub_core_partition_devices() {
                    out.push(Cmd::new(&["chroot", &t, "grub-install", "--target=i386-pc", &d]).why("the source's BIOS install beside the UEFI one: GRUB's core in the BIOS boot partition; the ESP isn't touched"));
                }
                self.remake_grub_cfg(&t, &mut out);
            }
            // Qubes OS (load/qubes.rs): GRUB 2 without shim, Xen's menu.
            ("grub", true) if self.is_qubes() => {
                let cmds = self.qubes_boot_cmds(&t, via_shim);
                out.extend(cmds);
            }
            // Peppermint OS (load/peppermint.rs): shim and GRUB at the
            // removable path only, as its installer put them, or a problem
            // when its GRUB can't be told from another system's on the ESP.
            ("grub", true) if self.peppermint_grub().is_some() => {
                let cmds = self.peppermint_grub_cmds(&t);
                out.extend(cmds);
            }
            // Not PCLinuxOS's, whatever via_shim says (docs/design/
            // pclinuxos.md): it has no shim, and via_shim says how the
            // source booted, not that shim is installed (a Fedora whose
            // entry boots grubx64.efi itself is false, and stays here).
            // Nor OpenMandriva's (docs/design/openmandriva.md), the same way:
            // no shim, its grubx64.efi grub2-install's own image.
            ("grub", true)
                if self.grub_dir() == "/boot/grub2"
                    && (via_shim || !mageia)
                    && !pclinuxos
                    && !openmandriva =>
            {
                // GRUB 2 through shim (Fedora, Rocky, openSUSE Tumbleweed
                // and Leap): grub2-install refuses EFI on Fedora (it can't
                // keep Secure Boot), and openSUSE's shim-install would
                // rewrite the signed files; shim, the signed GRUB and
                // MokManager come back with the ESP.
                self.notes.push("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE): the ESP's shim and GRUB are the restored ones; only grub.cfg is remade".into());
                self.remake_grub_cfg(&t, &mut out);
            }
            // NixOS and Guix System on UEFI: nothing runs in the chroot.
            // Their tools are in the store, found by PATH through
            // /run/current-system, which the chroot doesn't have (its /run
            // is the rescue system's).  Nor is anything needed:
            // switch-to-configuration (guix system reconfigure) wrote the
            // loader, its configuration and each generation's files, all
            // files on the ESP, /boot and (Guix's kernels) the store,
            // restored with them.  GRUB's EFI image finds /boot by its
            // filesystem's UUID, which the new one keeps (as BIOS GRUB's
            // grub.cfg does, above).  Only the boot entry is made
            // (efi_entries, below).
            ("grub", true) if store.is_some() => {
                if let Some(st) = store {
                    self.notes.push(st.uefi_grub.into());
                    let g = self.boot_names().grub;
                    let img = self
                        .esp_file(&format!("/{g}"))
                        .unwrap_or_else(|| format!("EFI/{}/{g}", self.bootloader_id()));
                    if st.efi_prefix_by_number {
                        out.extend(self.store_grub_prefix(&img));
                    }
                    out.extend(self.store_removable(&img));
                    self.check_store_grub_cfg(st);
                }
            }
            ("grub", true) => {
                // Gentoo with no ESP in the dump but one in fstab (/efi,
                // say, which the boot that dumped didn't mount): /boot/efi
                // would be the wrong place, and the backup has none of the
                // ESP's files (GF1).
                if gentoo
                    && self
                        .layout
                        .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                        .is_none()
                {
                    if let Some(e) = self.layout.arr(&["storage", "fstab"]).iter().find(|e| {
                        s(e, "type").as_deref() == Some("vfat")
                            && matches!(
                                s(e, "file").as_deref(),
                                Some("/efi" | "/boot/efi" | "/boot")
                            )
                    }) {
                        let (file, spec) = (
                            s(e, "file").unwrap_or_default(),
                            s(e, "spec").unwrap_or_default(),
                        );
                        self.problems.push(format!("Gentoo: fstab mounts a vfat {file} ({spec}), but the dump has no ESP (nothing was mounted there): the backup has none of its files, and grub-install would go to the wrong place; mount {file}, dump and back up again"));
                    }
                }
                let esp = self
                    .layout
                    .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                    .filter(|m| safe_target_subpath(m))
                    .unwrap_or("/boot/efi")
                    .to_string();
                // The directory a boot entry or the ESP says, but this
                // system's own (OWNS's first) where a boot entry names one
                // that is positively another system's: the source was
                // started from Debian's GRUB menu, say (user, 2026-12-14;
                // docs/design/sparky.md).
                let picked = self.bootloader_id();
                let mut owns = self.own_efi_dirs(&picked);
                let passed_over = !owns[0].eq_ignore_ascii_case(&picked)
                    && self.entry_bootloader_id().is_some()
                    && self.others_vendor_dir(&picked);
                // DECISION(grub-dir-of-this-system): GRUB goes to this system's own directory on
                // the ESP. Alternative: the one that the source's boot entry named, another
                // system's. User, 2026-12-14.
                let id = if passed_over {
                    owns[0].clone()
                } else {
                    picked.clone()
                };
                // For `put_own_first`: ID, where GRUB is written, first.
                let first_owns: Vec<String> = if owns[0].eq_ignore_ascii_case(&id) {
                    owns.clone()
                } else {
                    std::iter::once(id.clone())
                        .chain(owns.iter().cloned())
                        .collect()
                };
                let n = self.boot_names();
                // Mageia's GRUB 2 (no shim; its grubx64.efi is grub2-install's
                // own image, whose prefix names /boot's partition by number,
                // docs/design/mageia.md, decision 5) comes here too, by its
                // grub2-* names.  --no-nvram: the entry is made below, and
                // install.sh's plain grub2-install, run again by
                // grub2-common's next update, makes it on the machine.
                if mageia {
                    self.notes.push(format!("Mageia: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one's prefix names /boot's partition by its old number); the boot entry is made by efibootmgr", n.grub));
                }
                // PCLinuxOS's the same way: its grubx64.efi and its fallback
                // copy are grub2-install's, and install.sh's plain
                // grub2-install is run by grub2-efi's next update.
                if pclinuxos {
                    self.notes.push(format!("PCLinuxOS: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one's prefix names /boot's partition by its old number), without making a boot entry", n.grub));
                    if via_shim {
                        self.notes.push(format!("PCLinuxOS: the source booted through shim, which PCLinuxOS doesn't have: grub2-install's EFI/{id}/{} is unsigned, so with Secure Boot on it must be signed again by hand", n.grub));
                    }
                }
                // OpenMandriva Lx ROME's the same way (docs/design/
                // openmandriva.md, "Boot"): Calamares's bootloader module ran
                // grub2-install with --bootloader-id=OpenMandriva_Lx_[GRUB]
                // (the brackets are the ID's; the argv takes them as they
                // are, the printed plan quotes them), and with /boot inside
                // the LUKS1 root its image holds `cryptomount -u` for that
                // container (checked after, `cryptomount_check`).  The entry
                // is made below by efibootmgr; the fallback copy
                // (installEFIFallback) is renewed only where the source had
                // it a copy of GRUB, as for any other.
                let cryptomount = if openmandriva {
                    self.notes.push(format!("OpenMandriva: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one is the source's image, its prefix and any cryptomount as they were); the boot entry is made by efibootmgr", n.grub));
                    if via_shim {
                        self.notes.push(format!("OpenMandriva: the source booted through shim, which OpenMandriva doesn't have: grub2-install's EFI/{id}/{} is unsigned, so with Secure Boot on it must be signed again by hand", n.grub));
                    }
                    self.cryptomount_check(
                        &format!("{t}{esp}/EFI/{id}/{}", n.grub),
                        &format!("EFI/{id}/{}", n.grub),
                    )
                } else {
                    None
                };
                // via_shim says how the source was started: of an entry
                // passed over, not whether EFI/ID has a shim to copy.  Nor
                // does it for V\OS, which has no shim: another system's
                // started it.
                // Nor where, with no entry, the ESP scan's directory gave way
                // to MX's or antiX's own.
                let vitruvian = self.is_vitruvian();
                let gave_way = self.entry_bootloader_id().is_none()
                    && !self.found_bootloader_id().eq_ignore_ascii_case(&id);
                let via_shim = if passed_over || vitruvian || gave_way {
                    dir_has(self.grub_esp_files(), &id, &format!("/{}", n.shim))
                } else {
                    via_shim
                };
                let a = vec![
                    "chroot".to_string(),
                    t.clone(),
                    self.grub_tool("install").into(),
                    format!("--target={}", n.grub_efi_target),
                    format!("--efi-directory={esp}"),
                    format!("--bootloader-id={id}"),
                    "--no-nvram".into(),
                ];
                // Debian's and Ubuntu's grub-install put shim (the signed
                // one shim-signed installs) beside the signed GRUB, by
                // default, where the source booted through it.  Only into
                // a directory of this system's own (`own_efi_dirs`).
                if owns.iter().any(|o| o.eq_ignore_ascii_case(&id)) {
                    self.grub_efi_written = Some((
                        esp.clone(),
                        id.clone(),
                        via_shim && self.grub_install_is_debians(),
                    ));
                }
                // --removable: Debian's grub-install writes the fallback
                // path itself (--force-extra-removable, a Debian patch), and
                // Ubuntu's 2.12 by default (its option is the opposite,
                // --no-extra-removable), which the restored grub-install's
                // --help says at load time (debian_grub_removable());
                // upstream GRUB's refuses Debian's option (Alpine's, Arch's,
                // Gentoo's), so its image is copied there after it
                // (BackShot2's fail-003).
                let debian = self.grub_install_is_debians();
                // A fallback loader that's a copy of this GRUB (Alpine's
                // setup-disk, Calamares's installEFIFallback) is GRUB as the
                // source's grub-install made it: its embedded prefix names
                // /boot's partition by its old number (BackShot2's
                // fail-002), and with --reformat it reads only the old type,
                // so firmware that falls back to it would stop in grub
                // rescue.  It's renewed with GRUB: when the dump's ESP
                // inventory says it's a copy, always; with --reformat, also
                // when the restored files compare equal.  (FAT finds EFI/BOOT
                // in any case.)
                let (fallback, loader) = (
                    format!("{t}{esp}/{}", n.fallback),
                    format!("{t}{esp}/EFI/{id}/{}", n.grub),
                );
                let (qfb, qld) = (shell_quote(&fallback), shell_quote(&loader));
                // Ubuntu's grub-install writes the fallback path without being
                // asked: over another system's loader too, the usual dual
                // boot's, whether or not this one has a boot entry.  That
                // one is kept (--no-extra-removable; user, 2026-12-14); one
                // that is this system's, or a copy of nothing found, is
                // written as ever.  This system's directory (OWN) is ID, or
                // the one its name says when ID, which a boot entry or the
                // fallback gave, is another (and was not passed over, above);
                // any other directory by one of its names may be its own
                // too, so a copy of a loader there is not positively
                // another's (`own_efi_dirs`).
                if !self.grub_install_is_ubuntus() {
                    owns = vec![id.clone()];
                }
                let own = owns[0].clone();
                // DECISION(other-systems-fallback-loader): another system's loader in EFI/BOOT is
                // kept, unless --removable. Alternative: write over it, as Ubuntu's grub-install
                // does. User, 2026-12-14.
                let others = if self.opts.removable || !self.grub_install_is_ubuntus() {
                    None
                } else {
                    self.others_fallback(&owns)
                };
                // Nor is another system's renewed as a copy of ID's GRUB,
                // when ID is that system's directory.
                let copy =
                    !self.opts.removable && others.is_none() && self.fallback_is_grub_copy(&id);
                let renew = !self.opts.reformats.is_empty()
                    && !self.opts.removable
                    && others.is_none()
                    && !copy;
                let written = self.opts.removable
                    || copy
                    || (others.is_none() && self.grub_install_writes_fallback());
                let first = self.put_own_first(&first_owns, written, passed_over);
                if passed_over {
                    self.note_entry_passed_over(&picked, written);
                }
                if vitruvian {
                    // Its installer's removable mode puts GRUB at the
                    // fallback path alone.
                    if !dir_has(self.grub_esp_files(), &id, &format!("/{}", n.grub)) {
                        let fb = if written {
                            format!("the fallback {} is written with it", n.fallback)
                        } else {
                            self.fallback_kept(&first_owns)
                        };
                        self.notes.push(format!("VitruvianOS: GRUB is written to EFI/{id}, where its installer puts it, though the dump lists no EFI/{id}/{} on the ESP; {fb}", n.grub));
                    }
                    if !first.as_ref().is_some_and(|w| w.starts_with("WARNING")) {
                        let start = self.vitruvian_start(&first_owns, written);
                        self.notes.extend(start);
                    }
                }
                self.notes.extend(self.maybe_vitruvian(&id));
                self.notes.extend(self.gazelle_warning(&id));
                self.notes
                    .extend(self.gazelle_old_grub(&first_owns, written));
                self.notes.extend(self.gazelle_start(&first_owns, written));
                self.notes.extend(self.gazelle_stub_note(&id));
                self.notes.extend(first);
                // A booting fallback that is a copy of another directory's
                // loader (no boot entry, GRUB's directory not the one it
                // copies: the stale-directory cost, docs/design/sparky.md)
                // is left as restored, `renew` finding it unlike EFI/ID's
                // GRUB: on a shared ESP it can be the other system's.
                // Said; and when --reformat makes /boot's filesystem again,
                // a problem, since if it is this system's old GRUB it reads
                // only the old type.
                //
                // The problem only when the fallback is a copy of that
                // directory's GRUB image, as grub-install or an installer's
                // fallback copy makes it: a copy of its shim (Zorin's
                // beside a Debian) is that system's, which --reformat of
                // this one's filesystem doesn't break, and --removable
                // would overwrite.  Even a GRUB copy can be another
                // system's (the open item in docs/design/sparky.md).  No
                // problem for a copy of EFI/ID's own GRUB where ID is the
                // other system's directory (OWN isn't ID): the fallback
                // kept is that system's, and the note is enough.
                //
                // One that Ubuntu's grub-install writes after all, a copy
                // of a loader in a second directory by one of this system's
                // names, isn't left: the note and the problem say so (it
                // may still be another system's, a real Ubuntu's EFI/ubuntu
                // beside elementary's EFI/elementary).
                //
                // A fallback that is a copy of no found directory's loader
                // (nor Windows's) is left as restored too: a source whose
                // GRUB lived only there (grub-install --removable), its
                // pick a stale directory or none.  Under such a
                // --reformat, said.
                let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
                if !self.opts.removable {
                    let fb = n.fallback;
                    if let Some(other) = &others {
                        if !own.eq_ignore_ascii_case(&id) {
                            let by = if self.entry_bootloader_id().is_some() {
                                "which a boot entry of the source names"
                            } else {
                                "picked with no boot entry to say"
                            };
                            self.notes.push(format!("GRUB is written to EFI/{id}, {by}, though EFI/{own} is this system's by its name: if EFI/{id} is another system's, its loader there is overwritten; only the fallback in EFI/BOOT, a copy of {other}, is left as restored"));
                        }
                        // The source's entry is what started this system.
                        if self.opts.no_nvram && self.entry_bootloader_id().is_some() {
                            self.notes.push(format!("--no-nvram: no boot entry is made, and the fallback {fb} is a copy of {other}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/{id}'s loader (efibootmgr --create --loader), or give --removable (this system's loader at the fallback path, over the other's)"));
                        }
                    }
                    let overwritten = others.is_none() && self.grub_install_writes_fallback();
                    if let Some((other, grub_copy)) = self.unrenewed_fallback(&own) {
                        self.notes.push(if overwritten {
                            format!("the booting fallback {fb} is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, and this system's grub-install (Ubuntu's) writes EFI/{id}'s loader to the fallback path too, by default (on a shared ESP the old one can be another system's)")
                        } else {
                            format!("the booting fallback {fb} is a copy of EFI/{other}'s loader, not renewed: GRUB is written to EFI/{id}, and with no boot entry the firmware boots the fallback as restored (on a shared ESP it can be another system's)")
                        });
                        // (V\OS's own directory is EFI/ID alone:
                        // `vitruvian_start` says how to start it, and never
                        // to write over the other's loader.)
                        if grub_copy
                            && !vitruvian
                            && reformat_grub
                            && self.unrenewed_fallback(&id).is_some()
                        {
                            self.problems.push(if overwritten {
                                format!("--reformat: the booting fallback {fb} is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites with EFI/{id}'s loader by default: give --removable to say that it may (this system's loader at the fallback path, over EFI/{other}'s copy, then checked)")
                            } else {
                                format!("--reformat: the booting fallback {fb} is a copy of EFI/{other}'s GRUB, not renewed; if it is this system's GRUB as it was, it reads /boot only as the old filesystem type and the firmware stops in grub rescue: give --removable (this system's GRUB at the fallback path, over EFI/{other}'s copy) or leave out --reformat")
                            });
                        }
                    } else if reformat_grub
                        && !vitruvian
                        && !overwritten
                        && self.fallback_left_alone()
                    {
                        // Not said of a fallback Ubuntu's grub-install
                        // writes by default: that one isn't left.
                        self.notes.push(format!("--reformat: the booting fallback {fb} is no copy of EFI/{id}'s loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there"));
                    }
                }
                // A yes stays until the fallback is renewed (load/kept.rs):
                // after grub-install the two differ, so a stage run again
                // after a stop there couldn't tell.  A no isn't kept: it is
                // still right then, but wrong where the ESP wasn't mounted.
                let is_grub = crate::load::kept::fallback_is_grub();
                if renew {
                    out.push(Cmd::new(&["sh", "-c", &format!("[ -e {is_grub} ] || [ ! -f {qfb} ] || ! cmp -s {qfb} {qld} || touch {is_grub}")]).why("--reformat: is the fallback loader a copy of GRUB? (it is where a boot stage that didn't end found so)"));
                }
                if self.opts.removable && debian {
                    out.push(self.debian_grub_removable(&a, &t, &esp, &id, via_shim));
                } else if let Some(other) = &others {
                    out.push(self.grub_keep_fallback(&a, &own, other));
                } else {
                    out.push(Cmd {
                        argv: a,
                        ..Cmd::default()
                    });
                }
                out.extend(cryptomount);
                if renew {
                    out.push(
                        Cmd::new(&[
                            "sh",
                            "-c",
                            &format!(
                                "[ ! -e {is_grub} ] || {{ cp {qld} {qfb} && rm -f {is_grub}; }}"
                            ),
                        ])
                        .why("--reformat: the fallback loader, a copy of GRUB, renewed with it"),
                    );
                }
                if copy {
                    out.push(Cmd::new(&["cp", &loader, &fallback]).why(format!("the fallback loader, {}, a copy of GRUB on the source, renewed with it: the old one names /boot's partition as it was", n.fallback)));
                }
                if self.opts.removable && !debian {
                    out.push(self.grub_removable_copy(&t, &esp, &id, via_shim));
                }
                out.extend(self.gazelle_stub(&t, &esp, &id));
                self.remake_grub_cfg(&t, &mut out);
            }
            // Through shim (openSUSE's sdbootutil): the ESP's shim, its
            // signed systemd-boot and the fallback came back with the ESP.
            // bootctl install would put an unsigned systemd-boot where shim
            // is the fallback, EFI/BOOT/BOOTX64.EFI.
            ("systemd-boot", true)
                if self
                    .layout
                    .v
                    .at(&["boot", "loader", "via_shim"])
                    .and_then(Value::as_bool)
                    == Some(true) =>
            {
                self.notes.push("systemd-boot through shim: shim, systemd-boot and the loader entries are the restored ESP's; only the boot entries are made".into());
            }
            ("systemd-boot", true) if store.is_some_and(|s| s.systemd_boot.is_some()) => {
                self.notes.push(
                    store
                        .and_then(|s| s.systemd_boot)
                        .unwrap_or_default()
                        .into(),
                );
                let sd = self.boot_names().systemd_boot;
                let img = self
                    .esp_file(&format!("/{sd}"))
                    .unwrap_or_else(|| format!("EFI/systemd/{sd}"));
                out.extend(self.store_removable(&img));
            }
            ("systemd-boot", true) => {
                // Gentoo's bls and uki layouts keep /etc/kernel/entry-token
                // as the source had it (load/gentoo_bls.rs).
                let c = self.gentoo_bootctl(&t).unwrap_or_else(|| {
                    Cmd::new(&["chroot", &t, "bootctl", "install", "--no-variables"])
                });
                out.push(c);
                if let Some(c) = self.gen_systemd_boot(&t) {
                    out.push(c);
                }
            }
            // Limine on UEFI is files on the ESP (its EFI binary,
            // limine.conf), restored with it; only the boot entries are made.
            ("limine", true) => self.notes.push(
                "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"
                    .into(),
            ),
            // rEFInd through shim: PikaOS doesn't, and nothing here keeps
            // shim's MOK enrolment of rEFInd's key.
            ("refind", true) if via_shim => {
                self.problems.push("rEFInd through shim (Secure Boot): bko-holt load keeps only an unsigned rEFInd's files, and doesn't support it".into());
            }
            // rEFInd (PikaOS) is files too: its binary, drivers, theme and
            // refind.conf in EFI/refind and EFI/BOOT, restored with the ESP,
            // and refind_linux.conf with /boot.  refind-install isn't run: it
            // would rewrite refind.conf and make its own boot entry.
            ("refind", true) => {
                self.notes.push("rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install".into());
                self.check_refind_uuids();
            }
            // Slackware's LILO (docs/design/slackware.md): lilo writes the
            // MBR and its map file of the kernels' sectors, which the
            // restore moved, so it runs again after the initrd step;
            // `lilo -t` first, so a lilo.conf it can't use stops the stage
            // before the MBR is written.
            ("lilo", false) => {
                let cmds = self.lilo_cmds(&t);
                out.extend(cmds);
            }
            // Slackware's ELILO: elilo.efi, elilo.conf, the kernel and the
            // initrd are files on the ESP, restored with it; nothing is
            // installed.  A remade initrd is copied over the ESP's, as
            // eliloconfig copies it.
            ("elilo", true) => {
                let cmds = self.elilo_cmds(&t);
                out.extend(cmds);
            }
            (other, _) => self.coded(
                Problem::new(
                    ProblemCode::Unsupported,
                    format!(
                        "boot loader {other} ({}) isn't one bko-holt load can install",
                        if uefi { "UEFI" } else { "BIOS" }
                    ),
                )
                .with("what", other),
            ),
        }
        // BigLinux's installer ends with btrfs-fix: /boot and GRUB's files
        // rewritten uncompressed, which the restore and this stage wrote
        // through compress-force=zstd.  After the initramfs and grub.cfg.
        if self.layout.str_at(&["os", "id"]) == Some("biglinux")
            && self.fstab_type_of("/boot").as_deref() == Some("btrfs")
        {
            for d in ["/boot", "/usr/share/grub"]
                .into_iter()
                .filter(|d| self.fstab_type_of(d).as_deref() == Some("btrfs"))
            {
                out.push(
                    Cmd::new(&[
                        "btrfs",
                        "filesystem",
                        "defragment",
                        "--nocomp",
                        "-r",
                        &format!("{t}{d}"),
                    ])
                    .why(format!(
                        "{d} uncompressed, as BigLinux's installer leaves it (its btrfs-fix)"
                    )),
                );
            }
        }
        // AnduinOS's Disk Snapshots Manager (decision 6): a note only.
        if self.layout.str_at(&["os", "id"]) == Some("anduinos")
            && self
                .layout
                .str_at(&["boot", "packages", "anduinos-btrfs-snapshots-manager"])
                .is_some()
            && !self.layout.arr(&["storage", "btrfs"]).is_empty()
        {
            self.notes.push("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID, which a restore can't keep (the subvolumes are made anew), so its snapshot list and Factory Reset may need re-pointing at the restored snapshots".into());
        }
        if uefi && !self.opts.no_nvram {
            out.extend(self.efi_entries());
            if slackware && loader == "elilo" {
                out.extend(self.elilo_entry());
            }
            if solus {
                out.extend(self.solus_entry());
            }
            if self.is_qubes() && loader == "grub" {
                out.extend(self.qubes_entry());
            }
        }
        out.extend(self.rewrite_cmd(true));
        out.push(
            log_copy(&t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system"),
        );
        if store.is_none() {
            // The restore kept every file's SELinux label; what this stage
            // wrote (initramfs images, grub.cfg, the log, bootctl's
            // /etc/kernel/entry-token) gets the policy's, and so does what
            // had another in /boot and /etc/kernel.  What was restored there
            // without a label is left without one (load/nolabel.rs).
            out.push(
                Cmd::new(&[
                    "chroot",
                    &t,
                    "sh",
                    "-c",
                    "[ -f /etc/selinux/config ] || exit 0; . /etc/selinux/config; [ \"${SELINUX:-disabled}\" != disabled ] || exit 0; f=/etc/selinux/${SELINUXTYPE:-targeted}/contexts/files/file_contexts; [ ! -f \"$f\" ] || ! command -v setfiles >/dev/null || { [ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles \"$f\" /boot /var/log/bko-holt \"$@\"; }",
                ])
                .why("SELinux labels for the files the boot stage wrote"),
            );
            self.no_label_around(&t, &["/boot", "/etc/kernel"], kept_at, &mut out);
            out.extend(self.mount_point_labels());
        }
        for d in ["run", "sys", "proc", "dev"] {
            out.push(Cmd::new(&["umount", "--recursive", &format!("{t}/{d}")]));
        }
        out.push(lvm_devices_back);
        // What grub-install and grub-mkconfig made anew in GRUB's directory
        // gets back the restored files' metadata (load/grubmeta.rs): after
        // the SELinux labels above, before the atimes.
        self.grub_meta_around(&t, kept_at, &mut out);
        out.extend(self.boot_tail(&t));
        out
    }

    /// `SELinux` labels for the mount points the mount stage made (`BackShot1`,
    /// Leap 16): the backup reads through the mounts, so the directory
    /// under each one was mkdir'd bare and the restore never reached it,
    /// and early boot (systemd-modules-load, systemd-sysctl) hit AVC
    /// denials on the unlabeled /usr/local and /var before their subvolumes
    /// mounted.  Each filesystem holding mount points is bound, not
    /// recursively, at RUN_DIR/mount-points + its own path, so those directories
    /// show bare at their logical paths, and setfiles -r labels them from
    /// the policy as the installer had them (they're empty: nothing below
    /// them is touched).  Not under a filesystem without xattrs (an ESP),
    /// nor under /dev, /proc, /sys or /run.
    fn mount_point_labels(&self) -> Option<Cmd> {
        let t = self.opts.target.trim_end_matches('/');
        // Not under the chroot's own /dev, /proc, /sys and /run, which
        // hide the restored ones (and TrueNAS's other boot environments
        // at /run/bko-be: load's mounts, not the system's).
        let shows = |p: &str| {
            !["/dev", "/proc", "/sys", "/run"]
                .iter()
                .any(|d| p == *d || p.starts_with(&format!("{d}/")))
        };
        let mut mps: Vec<String> = self
            .mount_points
            .iter()
            .filter_map(|d| d.strip_prefix(t))
            .map(|p| {
                if p.is_empty() {
                    "/".to_string()
                } else {
                    p.to_string()
                }
            })
            .filter(|p| shows(p))
            .collect();
        mps.sort();
        mps.dedup();
        let under = |p: &str, m: &str| p != m && (p == "/" || m.starts_with(&format!("{p}/")));
        let on = mps.iter().filter(|m| *m != "/").filter_map(|m| {
            let p = mps.iter().filter(|p| under(p, m)).max_by_key(|p| p.len())?;
            Some((p, m))
        });
        // (filesystem's mount point, the mount points directly on it), shallowest first.
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        // The places where others were hidden may be bare too.
        let moved = self.moved_dirs.iter().filter(|d| d.bare && shows(&d.at));
        for (p, m) in on.chain(moved.map(|d| (&d.on, &d.at))) {
            if self.fstab_type_of(p).is_some_and(|ty| {
                matches!(
                    ty.as_str(),
                    "vfat" | "msdos" | "exfat" | "ntfs" | "ntfs3" | "fuseblk"
                )
            }) {
                continue;
            }
            match groups.iter_mut().find(|(g, _)| g == p) {
                Some((_, v)) => v.push(m.clone()),
                None => groups.push((p.clone(), vec![m.clone()])),
            }
        }
        if groups.is_empty() {
            return None;
        }
        groups.sort_by_key(|(p, _)| if p == "/" { 0 } else { p.matches('/').count() });
        let mut script = format!("{SELINUX_SETFILES_GATE}r={RUN_DIR}/mount-points");
        for (p, ms) in &groups {
            let at = if p == "/" {
                "\"$r\"".to_string()
            } else {
                format!("\"$r\"{}", shell_quote(p))
            };
            let paths: Vec<String> = ms
                .iter()
                .map(|m| format!("\"$r\"{}", shell_quote(m)))
                .collect();
            script.push_str(&format!("; mkdir -p {at} && mount --bind {} {at} || exit 1; setfiles -r \"$r\" \"$f\" {}; s=$?; umount {at}; [ $s = 0 ] || exit $s", shell_quote(p), paths.join(" ")));
        }
        Some(Cmd::new(&["chroot", &self.opts.target, "sh", "-c", &script]).why("SELinux labels for the mount points load made, which the mounts hide from the restore"))
    }

    /// `bko-holt rewrite` for --reformat (rewrite.rs): first the restored
    /// files that name the old filesystems, before the initramfs and the
    /// loader are made from them; with CHECK, at the end, the initramfs read
    /// back for the new type's module, and what's left of the old type listed.
    fn rewrite_cmd(&self, check: bool) -> Option<Cmd> {
        if self.opts.reformats.is_empty() {
            return None;
        }
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let mut a = vec![
            exe,
            "rewrite".into(),
            self.opts.layout.clone(),
            self.opts.target.clone(),
        ];
        if check {
            a.push("--check".into());
        }
        for (m, ty) in &self.opts.reformats {
            a.push("--reformat".into());
            a.push(format!("{m}={ty}"));
        }
        let why = if check {
            "--reformat: the initramfs has the new type's module; what's left of the old type, listed"
        } else {
            "--reformat: fstab and the kernel command lines for the new filesystem"
        };
        Some(Cmd {
            argv: a,
            why: Some(why.into()),
            ..Cmd::default()
        })
    }

    /// How every Linux boot stage ends (ostree's too, load/ostree.rs): the
    /// atimes put back, then the read-only btrfs subvolumes made so.
    pub(crate) fn boot_tail(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        // Last but for read-only flags: nothing may read the tree after this.
        out.push(self.atimes_cmd(t, "restore"));
        // Read-only btrfs subvolumes: set now that the restore filled them,
        // and after the atimes are put back (touch can't on a read-only one).
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let plan = self.btrfs.get(&uuid).cloned().unwrap_or_default();
            let ro: Vec<String> = fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|v| v.get("readonly").and_then(Value::as_bool) == Some(true))
                .filter(|v| self.not_made_kind(&fs, v).is_none()) // not made
                .filter_map(|v| {
                    s(v, "path").map(|p| p.trim_start_matches("<FS_TREE>/").to_string())
                })
                .filter(|p| !plan.is_shared(p)) // the restore stage did those
                .collect();
            // The top level's own ro (docs/design/steamos.md, S3): last, once
            // the subvolumes under it are done.
            let top_ro = fs.at(&["top_level", "readonly"]).and_then(Value::as_bool) == Some(true);
            if ro.is_empty() && !top_ro {
                continue;
            }
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let top = btrfs_top(&uuid);
            // The format stage makes TOP only for a btrfs with subvolumes
            // (SteamOS's rootfs has none), and a fresh rescue boot before
            // --only boot has none of it.
            if top_ro {
                out.push(Cmd::new(&["mkdir", "-p", &top]));
            }
            out.push(Cmd::new(&[
                "mount",
                "-t",
                "btrfs",
                "-o",
                "subvolid=5",
                &dev,
                &top,
            ]));
            for p in ro {
                out.push(Cmd::new(&[
                    "btrfs",
                    "property",
                    "set",
                    "-ts",
                    &format!("{top}/{p}"),
                    "ro",
                    "true",
                ]));
            }
            if top_ro {
                out.push(
                    Cmd::new(&["btrfs", "property", "set", "-ts", &top, "ro", "true"])
                        .why("the top level (subvolume 5) read-only, as the source's was"),
                );
            }
            out.push(Cmd::new(&["umount", &top]));
        }
        out
    }

    /// The type of the filesystem fstab mounts `dir` (an absolute path) on:
    /// its deepest mount at or above it.  As the line has it (`auto` too), but
    /// for a btrfs's.
    fn fstab_type_of(&self, dir: &str) -> Option<String> {
        self.layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| !self.is_gone(e))
            .filter_map(|e| {
                let is_btrfs = mounts_btrfs(&self.layout.v, e);
                let ty = is_btrfs.then(|| "btrfs".to_string());
                Some((s(e, "file")?, ty.or_else(|| s(e, "type"))?))
            })
            .filter(|(f, ty)| {
                ty != "swap"
                    && (f == "/"
                        || dir == f
                        || dir.starts_with(&format!("{}/", f.trim_end_matches('/'))))
            })
            .max_by_key(|(f, _)| f.len())
            .map(|(_, ty)| ty)
    }
}
