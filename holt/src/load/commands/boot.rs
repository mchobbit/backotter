//! The boot stage: the restored system made to start here.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::{Cmd, dq_escape, safe_target_subpath};
use super::efidirs::dir_has;
use super::grub::drakx_install_sh;
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::mounts_btrfs;
use crate::load::{RUN_DIR, shell_quote};
use crate::store::StoreSystem;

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
    Cmd::new(&[own_exe().as_str(), "log-copy", root, dir])
}

/// This bko-holt's own path, for the steps that run it again.
fn own_exe() -> String {
    std::env::current_exe().map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned())
}

/// A system with a boot stage of its own: what finds it in a layout, and
/// that stage.
type OwnBoot<'a> = (
    fn(&Value) -> Option<&Value>,
    fn(&mut Builder<'a>, &Value) -> Vec<Cmd>,
);

/// The restored system, as the boot stage goes by it.
struct System<'a> {
    /// Where it is mounted.
    t: &'a str,
    /// Its os-release ID.
    os: &'a str,
    loader: &'a str,
    uefi: bool,
    /// The source booted through shim (not that shim is installed: a Fedora
    /// whose entry boots grubx64.efi itself didn't).
    via_shim: bool,
    /// NixOS or Guix System (`crate::store`): their notes and paths.
    store: Option<&'static StoreSystem>,
    solus: bool,
}

impl System<'_> {
    fn is_pclinuxos(&self) -> bool {
        self.os == "pclinuxos"
    }
}

/// Where a UEFI GRUB is written.
struct EfiGrub {
    names: &'static crate::arch::Names,
    /// The ESP's mount point in the restored system.
    esp: String,
    /// The directory in EFI/.
    id: String,
    /// The one that a boot entry or the ESP says; ID is this system's own
    /// where a boot entry names one that is positively another system's
    /// (`PASSED_OVER`).
    picked: String,
    passed_over: bool,
    /// This system's directories by its names (`own_efi_dirs`).
    owns: Vec<String>,
    /// Its shim goes with it.
    via_shim: bool,
}

impl EfiGrub {
    /// The loader's path on the ESP.
    fn loader(&self) -> String {
        format!("EFI/{}/{}", self.id, self.names.grub)
    }

    /// This system's directories with ID, where GRUB is written, first.
    fn id_first(&self) -> Vec<String> {
        if self.owns[0].eq_ignore_ascii_case(&self.id) {
            return self.owns.clone();
        }
        let mut dirs = vec![self.id.clone()];
        dirs.extend(self.owns.iter().cloned());
        dirs
    }
}

/// What becomes of the loader at the EFI fallback path when GRUB is written.
struct Fallback {
    /// The loader that it is a copy of, another system's: it is kept.
    others: Option<String>,
    /// This system's directory.
    own: String,
    /// It is a copy of this GRUB on the source, and renewed with it.
    copy: bool,
    /// --reformat: it is renewed if the restored files compare equal.
    renew: bool,
    /// It surely gets this system's loader.
    written: bool,
}

/// The steps that keep LVM's devices file (RHEL, Fedora) of the system at T,
/// and put it back.  LVM run in the chroot (by dracut) would record the
/// rescue system's names for the PVs in it.
///
/// Kept only when no copy is kept yet (audit cmds2-5): a boot stage that
/// stopped or failed between the two leaves the chroot's rewrite in the tree,
/// and a run again keeps the first run's copy, not that.  The copy is made
/// under .new names and renamed, the parent's mtime last (it says the copy is
/// whole).  The put-back removes that first: a run again after a stop in
/// between takes the file from the tree, where it's back by then, never a copy
/// half gone.  Another restore's copy is gone before this stage's first step
/// (load/kept.rs).
fn lvm_devices_kept(t: &str) -> [Cmd; 2] {
    // autorewritten
    let (devices, lvm) = (
        shell_quote(&format!("{t}/etc/lvm/devices")),
        shell_quote(&format!("{t}/etc/lvm")),
    );
    let kept = format!("{RUN_DIR}/lvm-devices");
    let keep = format!(
        "[ ! -e {kept}.parent ] || exit 0; rm -rf {kept} {kept}.new {kept}.parent.new; [ ! -d {devices} ] || {{ cp -a {devices} {kept}.new && touch -r {lvm} {kept}.parent.new && mv {kept}.new {kept} && mv {kept}.parent.new {kept}.parent; }}"
    );
    let back = format!(
        "[ ! -d {kept} ] || {{ rm -rf {devices} && cp -a {kept} {devices} && touch -r {kept}.parent {lvm} && rm -f {kept}.parent && rm -rf {kept}; }}"
    );
    [
        Cmd::new(&["sh", "-c", &keep]).why(
            "the restored LVM devices file, kept (unless a boot stage that didn't end kept it)",
        ),
        Cmd::new(&["sh", "-c", &back]).why("the restored LVM devices file, put back"),
    ]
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
        // autorewritten
        let stage = self.boot_stage();
        // A disk that boots by BIOS too, whose BIOS boot code this stage
        // doesn't write (load/biosboot.rs): a WARNING.
        if self.fam.is_none() {
            self.bios_core_note(&stage);
        }
        let (mut first, mut out): (Vec<Cmd>, Vec<Cmd>) =
            stage.into_iter().partition(|c| c.key_step);
        first.push(Cmd::keys_wipe());
        first.extend(self.be_activate_cmds());
        first.extend(self.be_unmount_cmds());
        first.extend(self.tree_esp_unmount_cmds());
        first.extend(self.tree_esp_boot_efi_mount());
        let at = usize::from(out.first().is_some_and(Cmd::is_note));
        out.splice(at..at, first);
        out.append(&mut self.rules_later);
        out.extend(self.readonly_sets());
        out
    }

    fn boot_stage(&mut self) -> Vec<Cmd> {
        // autorewritten
        use crate::load::{
            abroot, deepin, easyos, gnomeos, kdelinux, nitrux, ostree, puppy, snapcore, steamos,
            tinyhat, transactional, zimaos,
        };
        if let Some(fam) = self.fam {
            return self.other_boot(fam);
        }
        let own: [OwnBoot<'_>; 13] = [
            (deepin::of, Builder::deepin_boot),
            (nitrux::of, Builder::nitrux_boot),
            (ostree::of, Builder::ostree_boot),
            (abroot::of, Builder::abroot_boot),
            (snapcore::of, Builder::snapcore_boot),
            (tinyhat::of, Builder::tinyhat_boot),
            (puppy::of, Builder::puppy_boot),
            (easyos::of, Builder::easyos_boot),
            (transactional::of, Builder::transactional_boot),
            (kdelinux::of, Builder::kdelinux_boot),
            (gnomeos::of, Builder::gnomeos_boot),
            (steamos::of, Builder::steamos_boot),
            (zimaos::of, Builder::zimaos_boot),
        ];
        let layout = self.layout;
        for (of, boot) in own {
            if let Some(system) = of(&layout.v) {
                return boot(self, system);
            }
        }
        self.common_boot()
    }

    /// The boot stage of a system that has none of its own.
    fn common_boot(&mut self) -> Vec<Cmd> {
        // autorewritten
        let (layout, opts) = (self.layout, self.opts);
        let t = opts.target.as_str();
        let id = layout.str_at(&["os", "id"]);
        let sys = System {
            t,
            os: id.unwrap_or_default(),
            loader: layout
                .str_at(&["boot", "loader", "name"])
                .unwrap_or("unknown"),
            uefi: layout.uefi(),
            via_shim: layout.v.bool_at(&["boot", "loader", "via_shim"]) == Some(true),
            store: crate::store::system(id),
            solus: self.solus_cbm(),
        };
        let mut out = self.keys_and_pools(t);
        // The target is mounted with the source's own options (dracut
        // records the root's in the initramfs it makes), so what this stage
        // reads gets its atime bumped: each file's atime, as the restore
        // set it, is kept here and put back at the end.
        out.extend(self.root_atime_remount(t));
        out.push(self.atimes_cmd(t, "if-missing"));
        let kept_at = out.len();
        out.extend(self.rewrite_cmd(false));
        let [keep_lvm_devices, lvm_devices_back] = lvm_devices_kept(t);
        out.push(keep_lvm_devices);
        for d in ["dev", "proc", "sys", "run"] {
            let (from, to) = (format!("/{d}"), format!("{t}/{d}"));
            out.push(Cmd::new(&["mount", "--rbind", "--make-rslave", &from, &to]));
        }
        self.initramfs_step(&sys, &mut out);
        self.loader_steps(&sys, &mut out);
        out.extend(self.biglinux_uncompressed(&sys));
        self.anduinos_snapshots_note(&sys);
        if sys.uefi && !opts.no_nvram {
            self.boot_entries(&sys, &mut out);
        }
        out.extend(self.rewrite_cmd(true));
        out.push(
            log_copy(t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system"),
        );
        if sys.store.is_none() {
            self.selinux_labels(t, kept_at, &mut out);
        }
        for d in ["run", "sys", "proc", "dev"] {
            out.push(Cmd::new(&["umount", "--recursive", &format!("{t}/{d}")]));
        }
        out.push(lvm_devices_back);
        // What grub-install and grub-mkconfig made anew in GRUB's directory
        // gets back the restored files' metadata (load/grubmeta.rs): after
        // the SELinux labels above, before the atimes.
        self.grub_meta_around(t, kept_at, &mut out);
        out.extend(self.boot_tail(t));
        out
    }

    /// The boot stage's first steps: the restored key files, and the pools'
    /// records of where they are.
    fn keys_and_pools(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)"
        ))];
        out.extend(self.restored_key_files(t));
        // A key file inside the restored tree must be the key the pool was
        // made with (load/zfsbootmenu.rs).
        out.extend(self.zfs_key_file_checks(t).into_iter().map(Cmd::key_step));
        out.extend(self.key_locations());
        let zfs = self.layout.v.at(&["storage", "zfs"]);
        let cache = zfs.and_then(|z| z.get("zpool_cache"));
        if cache.is_none_or(Value::is_null) {
            return out;
        }
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        for p in pools {
            // By the name it has here (`zname`), as in `key_locations`: the
            // target's pool is renamed when the rescue host has one of its
            // name, whose keylocation and cachefile aren't touched.
            let here = self.zname(p.get_str("name").unwrap_or_default());
            if self.pools.contains(&here) {
                let cache = format!("cachefile={t}/etc/zfs/zpool.cache");
                out.push(
                    Cmd::new(&["zpool", "set", &cache, &here])
                        .why("the restored system's zpool.cache names the new pool"),
                );
            }
        }
        out
    }

    /// The initramfs made again, or why not.
    fn initramfs_step(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let t = sys.t;
        let soplos = self.is_soplos();
        let refused = self.soplos_refused();
        if soplos && refused.is_none() {
            self.soplos_notes();
        }
        if let Some(why) = refused {
            self.problems.push(why);
        } else if let Some(why) = self.foreign_package_list() {
            self.problems.push(why);
        } else if self.truenas().is_some() {
            // Each boot environment's initrd came back with it (which
            // `truenas_boot_cmds`'s note says).
        } else if self.is_mocaccino() {
            // MocaccinoOS (load/mocaccino.rs): mocaccino-dracut's images.
            out.extend(self.mocaccino_initramfs(t));
        } else if sys.os == "gentoo" {
            self.gentoo_out_of_scope();
            out.extend(self.gentoo_initramfs(t));
        } else if sys.solus {
            // Solus: each kernel package ships its initrd, and
            // clr-boot-manager's copies came back with the ESP; one rebuilt
            // here would be host-only, and CBM would never copy it.
            self.notes.push("Solus: each kernel's initrd came prebuilt in its package (/usr/lib64/kernel/initrd-com.solus-project.*), and clr-boot-manager's copies of them came back with the ESP; nothing to rebuild".into());
        } else if sys.os == "slackware" {
            self.slackware_device_names();
            out.extend(self.slackware_initramfs(t));
        } else if let Some(store) = sys.store {
            let note = if sys.uefi {
                store.initramfs_uefi
            } else {
                store.initramfs_bios
            };
            self.notes.push(note.into());
        } else if self.mkinitrd_rh() {
            out.extend(self.mkinitrd_rh_initramfs(t));
        } else if self.mkinitrd_rh_images_of_dracut() {
            out.extend(self.dracut_initrd_images(t));
        } else if soplos
            && self.layout.str_at(&["boot", "initramfs", "generator"]) == Some("dracut")
        {
            out.extend(self.soplos_images(t));
        } else if let Some(why) = self.no_initramfs_generator() {
            self.problems.push(why);
        } else if let Some(step) = self.initramfs(t) {
            out.push(step);
        } else {
            self.notes.push("the initramfs came prebuilt with the kernel and was restored with it; nothing to rebuild".into());
        }
    }

    /// The boot loader installed again, or why not.
    fn loader_steps(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let (t, via_shim, gentoo) = (sys.t, sys.via_shim, sys.os == "gentoo");
        match (sys.loader, sys.uefi) {
            // A Soplos that load refuses (`initramfs_step` says why): no loader.
            _ if self.soplos_refused().is_some() => {}
            // Soplos's other two loaders (load/soplos.rs); its GRUB is Debian's.
            ("systemd-boot", true) | ("limine", _) if self.is_soplos() => {
                out.extend(self.soplos_loader(t, sys.loader));
            }
            // TrueNAS (load/truenas.rs): GRUB on every boot-pool disk, both
            // firmwares, each ESP, and the menu of every boot environment.
            _ if self.truenas().is_some() => out.extend(self.truenas_boot_cmds(t)),
            // Proxmox VE on ZFS root: proxmox-boot-tool owns the ESPs, which
            // nothing mounts and the archive doesn't hold; it rebuilds them
            // (docs/design/proxmox.md, decision 3), whatever the loader.
            _ if self.proxmox_boot().is_some() => out.extend(self.proxmox_boot_cmds(t, via_shim)),
            // ZFSBootMenu (load/zfsbootmenu.rs): no loader installed, its
            // images came back with the ESP; the initramfs step and the boot
            // entries are all it needs.
            ("zfsbootmenu", true) => out.extend(self.zfsbootmenu_boot_cmds()),
            _ if sys.solus => self.solus_loader(sys),
            // Gentoo through shim: grub-install would put an unsigned GRUB
            // where the signed one is.
            (loader, true) if gentoo && via_shim => {
                self.problems.push(format!("Gentoo through shim (Secure Boot, {loader}): bko-holt load would write an unsigned boot loader over the signed one, and doesn't support it"));
            }
            // Gentoo with Secure Boot on and no shim: the owner's own keys
            // (sbctl, installkernel's SECUREBOOT_SIGN_KEY) signed its
            // loader, and grub-install would put an unsigned one in its
            // place that the firmware won't start (GF1, D3).
            (loader, true)
                if gentoo && self.layout.v.bool_at(&["firmware", "secure_boot"]) == Some(true) =>
            {
                self.problems.push(format!("Gentoo with Secure Boot on and no shim ({loader} signed with the owner's own keys, as sbctl or SECUREBOOT_SIGN_KEY do): bko-holt load would write an unsigned boot loader that the firmware won't start under Secure Boot, and doesn't support it"));
            }
            ("grub", false) => match sys.store {
                Some(store) => self.store_bios_grub(t, store, out),
                None => self.bios_grub(sys, out),
            },
            ("grub", true) => self.uefi_grub(sys, out),
            ("systemd-boot", true) => self.systemd_boot(sys, out),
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
            ("lilo", false) => out.extend(self.lilo_cmds(t)),
            // Slackware's ELILO: elilo.efi, elilo.conf, the kernel and the
            // initrd are files on the ESP, restored with it; nothing is
            // installed.  A remade initrd is copied over the ESP's, as
            // eliloconfig copies it.
            ("elilo", true) => out.extend(self.elilo_cmds(t)),
            (other, uefi) => {
                let firmware = if uefi { "UEFI" } else { "BIOS" };
                let text =
                    format!("boot loader {other} ({firmware}) isn't one bko-holt load can install");
                self.coded(Problem::new(ProblemCode::Unsupported, text).with("what", other));
            }
        }
    }

    /// Solus (docs/design/solus.md, decision 4): clr-boot-manager's shim
    /// (bootloaderx64.efi), `MokManager`, systemd-boot (as grubx64.efi), every
    /// kernel and initrd it copied, and the entries came back with the ESP,
    /// at /boot; they hold no machine identity beyond the UUIDs format keeps.
    /// No bootctl install (an unsigned systemd-boot over the shim), no
    /// clr-boot-manager: only the boot entry is made (`solus_entry`).
    fn solus_loader(&mut self, sys: &System<'_>) {
        // autorewritten
        match (sys.loader, sys.uefi) {
            ("systemd-boot", true) => self.notes.extend([
                "Solus: clr-boot-manager's shim, MokManager, systemd-boot, kernels, initrds and loader entries are the restored ESP's; only the boot entry is made",
                "Solus: clr-boot-manager isn't run: in the rescue system LoaderDevicePartUUID names the rescue stick's ESP, and with --path it runs in image mode, which writes a plain systemd-boot over the shim at EFI/BOOT/BOOTX64.EFI; the restored system's next `eopkg up` runs `clr-boot-manager update` itself",
                "Solus: on other hardware with Secure Boot on, Solus's key must be enrolled again: solus-enroll-me.cer, at the ESP's root, from MokManager on the first boot",
            ].map(String::from)),
            (other, true) => self.problems.push(format!("Solus with clr-boot-manager: the dump found boot loader {other}, not its systemd-boot, so bko-holt load can't tell what to keep")),
            // clr-boot-manager's GRUB2 backend (docs/design/solus.md,
            // decision 2), which nothing here covers.
            (_, false) => self.problems.push("Solus on BIOS (clr-boot-manager's GRUB2 backend) isn't supported by bko-holt load; only UEFI Solus is".into()),
        }
    }

    /// NixOS's and Guix System's BIOS GRUB: grub.cfg is written by
    /// switch-to-configuration (guix system reconfigure), which would
    /// install GRUB on the source's device names (here, the rescue
    /// system's disks).  The restored grub.cfg names the filesystems
    /// by UUID (or label), which the new ones keep: only the boot
    /// code is installed.
    fn store_bios_grub(&mut self, t: &str, store: &StoreSystem, out: &mut Vec<Cmd>) {
        // autorewritten
        let devs = self.grub_bios_devices();
        if devs.is_empty() {
            self.problems
                .push("BIOS GRUB: no disk's MBR holds GRUB".into());
        }
        self.grub_mbr_left_out(&devs);
        if let Some(install) = store.grub_install {
            // NixOS's store keeps its GRUB, whose grub-install does it, the
            // newest in the store.
            let (pick, root) = (store.bios_grub_pick(t), shell_quote(t));
            for d in devs {
                let script = format!(
                    "{pick}; chroot {root} \"$g/{install}\" --target=i386-pc --boot-directory=/boot {}",
                    shell_quote(&d)
                );
                out.push(Cmd::new(&["sh", "-c", &script]).why(format!(
                    "{}'s GRUB; the restored grub.cfg stays",
                    store.store_name
                )));
            }
        } else {
            self.store_core_img(t, store, &devs, out);
        }
        self.notes.extend(store.bios_grub.map(String::from));
        self.check_store_grub_cfg(store);
    }

    /// Guix's store has no GRUB (guix system init ran the installer's, and a
    /// reconfigure's is garbage-collectable): the source's own boot.img and
    /// core.img, which grub-install left in /boot/grub/i386-pc and the restore
    /// brought back, are written to each of DEVS by the rescue system's
    /// grub-bios-setup, outside the chroot, which patches their sector
    /// addresses for it.
    fn store_core_img(
        &mut self,
        t: &str,
        store: &StoreSystem,
        devs: &[String],
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let (name, grub) = (store.name, self.grub_dir().to_string());
        let images = [("boot_img", "boot.img"), ("core_img", "core.img")];
        let missing: Vec<&str> = images
            .into_iter()
            .filter(|(k, _)| self.layout.v.bool_at(&["boot", "store", k]) == Some(false))
            .map(|(_, image)| image)
            .collect();
        if !missing.is_empty() {
            self.problems.push(format!(
                "{name}: the source's {grub}/i386-pc has no {}, which grub-install leaves there and bko-holt load writes to the new disk's MBR and BIOS boot partition (its store has no GRUB to install with)",
                missing.join(" or ")
            ));
        }
        self.problems.extend(self.store_core_img_moved(store));
        let dir = shell_quote(&format!("{t}{grub}/i386-pc"));
        for d in devs {
            let script = format!(
                "d={dir}; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ] || {{ echo \"$d: no boot.img or core.img (the source's, restored with /boot/grub) to write to {}\" >&2; exit 1; }}; grub-bios-setup --directory=\"$d\" {}",
                dq_escape(d),
                shell_quote(d)
            );
            out.push(Cmd::new(&["sh", "-c", &script]).why(format!(
                "{name}'s own boot.img and core.img, restored in {grub}/i386-pc; the rescue's grub-bios-setup writes them to the new disk"
            )));
        }
    }

    fn bios_grub(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let t = sys.t;
        let devs = self.grub_bios_devices();
        if devs.is_empty() {
            self.problems.push(
                "BIOS GRUB: no install device in debconf's grub-pc/install_devices or in any MBR"
                    .into(),
            );
        }
        self.grub_mbr_left_out(&devs);
        out.extend(devs.iter().map(|d| self.grub_bios_install(t, d)));
        // Only where debconf holds the answer (Debian and its
        // derivatives: dpkg's grub-pc asked it).  Arch, Fedora,
        // Chimera, Void and the rest have no debconf to go stale.
        let debconf = ["boot", "grub", "debconf", "grub-pc/install_devices"];
        if self.layout.str_at(&debconf).is_some() {
            self.notes.push("debconf's grub-pc/install_devices still names the source's disks; `dpkg-reconfigure grub-pc` on the restored system fixes it".into());
        }
        let drakx = [
            (
                sys.os == "mageia",
                "Mageia",
                "grub2-common",
                "decision 11 of docs/design/mageia.md",
            ),
            (
                sys.is_pclinuxos(),
                "PCLinuxOS",
                "grub2",
                "docs/design/pclinuxos.md",
            ),
        ];
        for (_, os, package, doc) in drakx.into_iter().filter(|(is_it, ..)| *is_it) {
            if let Some(d) = devs.first() {
                out.push(drakx_install_sh(t, d, os, package));
                self.notes.push(format!("{os}: /boot/grub2/install.sh, which {package}'s update runs again, names the disk GRUB went on, {d} here, by its /dev/disk/by-id name ({doc}); a USB disk, or one with no such name, leaves it naming the source's disk, which needs editing if the restored machine names that disk otherwise"));
            }
        }
        self.remake_grub_cfg(t, out);
    }

    fn uefi_grub(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let (t, via_shim) = (sys.t, sys.via_shim);
        // Not PCLinuxOS's, whatever via_shim says (docs/design/
        // pclinuxos.md): it has no shim.  Nor OpenMandriva's
        // (docs/design/openmandriva.md), the same way: no shim, its
        // grubx64.efi grub2-install's own image.
        let grub2_with_shim = self.grub_dir() == "/boot/grub2"
            && (via_shim || sys.os != "mageia")
            && !sys.is_pclinuxos()
            && !self.is_openmandriva();
        if self.anduinos_signed_grub(via_shim) {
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
            self.notes.push(self.anduinos_mok_note());
            for d in self.grub_core_partition_devices() {
                out.push(Cmd::new(&["chroot", t, "grub-install", "--target=i386-pc", &d]).why("the source's BIOS install beside the UEFI one: GRUB's core in the BIOS boot partition; the ESP isn't touched"));
            }
            self.remake_grub_cfg(t, out);
        } else if self.is_qubes() {
            // Qubes OS (load/qubes.rs): GRUB 2 without shim, Xen's menu.
            out.extend(self.qubes_boot_cmds(t, via_shim));
        } else if self.peppermint_grub().is_some() {
            // Peppermint OS (load/peppermint.rs): shim and GRUB at the
            // removable path only, as its installer put them, or a problem
            // when its GRUB can't be told from another system's on the ESP.
            out.extend(self.peppermint_grub_cmds(t));
        } else if grub2_with_shim {
            // GRUB 2 through shim (Fedora, Rocky, openSUSE Tumbleweed
            // and Leap): grub2-install refuses EFI on Fedora (it can't
            // keep Secure Boot), and openSUSE's shim-install would
            // rewrite the signed files; shim, the signed GRUB and
            // MokManager come back with the ESP.
            self.notes.push("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE): the ESP's shim and GRUB are the restored ones; only grub.cfg is remade".into());
            self.remake_grub_cfg(t, out);
        } else if let Some(store) = sys.store {
            self.store_uefi_grub(store, out);
        } else {
            self.grub_on_esp(sys, out);
        }
    }

    /// NixOS and Guix System on UEFI: nothing runs in the chroot.
    /// Their tools are in the store, found by PATH through
    /// /run/current-system, which the chroot doesn't have (its /run
    /// is the rescue system's).  Nor is anything needed:
    /// switch-to-configuration (guix system reconfigure) wrote the
    /// loader, its configuration and each generation's files, all
    /// files on the ESP, /boot and (Guix's kernels) the store,
    /// restored with them.  GRUB's EFI image finds /boot by its
    /// filesystem's UUID, which the new one keeps (as BIOS GRUB's
    /// grub.cfg does).  Only the boot entry is made (`efi_entries`).
    fn store_uefi_grub(&mut self, store: &StoreSystem, out: &mut Vec<Cmd>) {
        // autorewritten
        self.notes.push(store.uefi_grub.into());
        let grub = self.boot_names().grub;
        let image = self
            .esp_file(&format!("/{grub}"))
            .unwrap_or_else(|| format!("EFI/{}/{grub}", self.bootloader_id()));
        if store.efi_prefix_by_number {
            out.extend(self.store_grub_prefix(&image));
        }
        out.extend(self.store_removable(&image));
        self.check_store_grub_cfg(store);
    }

    /// GRUB written to the ESP by the restored system's grub-install, and its
    /// menu.
    fn grub_on_esp(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        if sys.os == "gentoo" {
            self.gentoo_no_esp_problem();
        }
        let grub = self.efi_grub(sys);
        self.without_shim_notes(sys, &grub);
        // Debian's and Ubuntu's grub-install put shim (the signed one
        // shim-signed installs) beside the signed GRUB, by default, where
        // the source booted through it.  Only into a directory of this
        // system's own (`own_efi_dirs`).
        if grub.owns.iter().any(|o| o.eq_ignore_ascii_case(&grub.id)) {
            self.grub_efi_written = Some((
                grub.esp.clone(),
                grub.id.clone(),
                grub.via_shim && self.grub_install_is_debians(),
            ));
        }
        let fallback = self.fallback(&grub);
        let written = fallback.written;
        let dirs = grub.id_first();
        let first = self.put_own_first(&dirs, written, grub.passed_over);
        if grub.passed_over {
            self.note_entry_passed_over(&grub.picked, written);
        }
        if self.is_vitruvian() {
            let warned = first.as_ref().is_some_and(|w| w.starts_with("WARNING"));
            self.vitruvian_notes(&grub, written, warned);
        }
        let id = &grub.id;
        self.notes.extend(self.maybe_vitruvian(id));
        self.notes.extend(self.gazelle_warning(id));
        self.notes.extend(self.gazelle_old_grub(&dirs, written));
        self.notes.extend(self.gazelle_start(&dirs, written));
        self.notes.extend(self.gazelle_stub_note(id));
        self.notes.extend(first);
        if !self.opts.removable {
            if let Some(other) = &fallback.others {
                self.others_fallback_notes(&grub, &fallback.own, other);
            }
            self.old_fallback_notes(&grub, &fallback);
        }
        self.grub_efi_steps(sys, &grub, &fallback, out);
        self.remake_grub_cfg(sys.t, out);
    }

    /// Gentoo with no ESP in the dump but one in fstab (/efi, say, which the
    /// boot that dumped didn't mount): /boot/efi would be the wrong place, and
    /// the backup has none of the ESP's files (GF1).
    fn gentoo_no_esp_problem(&mut self) {
        // autorewritten
        if self.grub_esp_at().is_some() {
            return;
        }
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        let esp = lines.find(|e| {
            e.get_str("type") == Some("vfat")
                && matches!(e.get_str("file"), Some("/efi" | "/boot/efi" | "/boot"))
        });
        if let Some(e) = esp {
            let file = e.get_str("file").unwrap_or_default();
            let spec = e.get_str("spec").unwrap_or_default();
            self.problems.push(format!("Gentoo: fstab mounts a vfat {file} ({spec}), but the dump has no ESP (nothing was mounted there): the backup has none of its files, and grub-install would go to the wrong place; mount {file}, dump and back up again"));
        }
    }

    /// Where the source had GRUB's ESP mounted.
    fn grub_esp_at(&self) -> Option<&str> {
        let esp = self.grub_esp();
        self.layout.str_at(&["boot", "esps", &esp, "mounted_at"])
    }

    /// Where GRUB goes on the ESP: the directory a boot entry or the ESP
    /// says, but this system's own (`own_efi_dirs`' first) where a boot entry
    /// names one that is positively another system's: the source was started
    /// from Debian's GRUB menu, say (user, 2026-12-14; docs/design/sparky.md).
    fn efi_grub(&self, sys: &System<'_>) -> EfiGrub {
        // autorewritten
        let esp = self.grub_esp_at().filter(|at| safe_target_subpath(at));
        let picked = self.bootloader_id();
        let owns = self.own_efi_dirs(&picked);
        let has_entry = self.entry_bootloader_id().is_some();
        let passed_over =
            !owns[0].eq_ignore_ascii_case(&picked) && has_entry && self.others_vendor_dir(&picked);
        // DECISION(grub-dir-of-this-system): GRUB goes to this system's own directory on
        // the ESP. Alternative: the one that the source's boot entry named, another
        // system's. User, 2026-12-14.
        let id = if passed_over { &owns[0] } else { &picked };
        let names = self.boot_names();
        // via_shim says how the source was started: of an entry
        // passed over, not whether EFI/ID has a shim to copy.  Nor
        // does it for V\OS, which has no shim: another system's
        // started it.
        // Nor where, with no entry, the ESP scan's directory gave way
        // to MX's or antiX's own.
        let gave_way = !has_entry && !self.found_bootloader_id().eq_ignore_ascii_case(id);
        let via_shim = if passed_over || gave_way || self.is_vitruvian() {
            dir_has(self.grub_esp_files(), id, &format!("/{}", names.shim))
        } else {
            sys.via_shim
        };
        EfiGrub {
            names,
            esp: esp.unwrap_or("/boot/efi").to_string(),
            id: id.clone(),
            passed_over,
            via_shim,
            picked,
            owns,
        }
    }

    /// The notes of the systems whose GRUB 2 has no shim: its grubx64.efi is
    /// grub2-install's own image.
    fn without_shim_notes(&mut self, sys: &System<'_>, grub: &EfiGrub) {
        // autorewritten
        let openmandriva = self.is_openmandriva();
        // (The system; what is said of the restored image, and of the boot
        // entry.)
        let (os, image, entry) = if sys.os == "mageia" {
            // Its prefix names /boot's partition by number
            // (docs/design/mageia.md, decision 5).  --no-nvram: the entry is
            // made by `efi_entries`, and install.sh's plain grub2-install, run
            // again by grub2-common's next update, makes it on the machine.
            (
                "Mageia",
                "the restored one's prefix names /boot's partition by its old number",
                "; the boot entry is made by efibootmgr",
            )
        } else if sys.is_pclinuxos() {
            // Its fallback copy is grub2-install's too, and install.sh's
            // plain grub2-install is run by grub2-efi's next update.
            (
                "PCLinuxOS",
                "the restored one's prefix names /boot's partition by its old number",
                ", without making a boot entry",
            )
        } else if openmandriva {
            // Lx ROME (docs/design/openmandriva.md, "Boot"): Calamares's
            // bootloader module ran grub2-install with
            // --bootloader-id=OpenMandriva_Lx_[GRUB] (the brackets are the
            // ID's; the argv takes them as they are, the printed plan quotes
            // them), and with /boot inside the LUKS1 root its image holds
            // `cryptomount -u` for that container (checked after,
            // `cryptomount_check`).  The fallback copy (installEFIFallback) is
            // renewed only where the source had it a copy of GRUB, as for any
            // other.
            (
                "OpenMandriva",
                "the restored one is the source's image, its prefix and any cryptomount as they were",
                "; the boot entry is made by efibootmgr",
            )
        } else {
            return;
        };
        let loader = grub.loader();
        self.notes.push(format!(
            "{os}: GRUB 2 without shim, so grub2-install writes {loader} again ({image}){entry}"
        ));
        if sys.via_shim && (sys.is_pclinuxos() || openmandriva) {
            self.notes.push(format!("{os}: the source booted through shim, which {os} doesn't have: grub2-install's {loader} is unsigned, so with Secure Boot on it must be signed again by hand"));
        }
    }

    /// What becomes of the fallback loader when GRUB is written.
    ///
    /// Ubuntu's grub-install writes the fallback path without being
    /// asked: over another system's loader too, the usual dual
    /// boot's, whether or not this one has a boot entry.  That
    /// one is kept (--no-extra-removable; user, 2026-12-14); one
    /// that is this system's, or a copy of nothing found, is
    /// written as ever.  This system's directory is ID, or
    /// the one its name says when ID, which a boot entry or the
    /// fallback gave, is another (and was not passed over);
    /// any other directory by one of its names may be its own
    /// too, so a copy of a loader there is not positively
    /// another's (`own_efi_dirs`).
    ///
    /// A fallback loader that's a copy of this GRUB (Alpine's
    /// setup-disk, Calamares's installEFIFallback) is GRUB as the
    /// source's grub-install made it: its embedded prefix names
    /// /boot's partition by its old number (`BackShot2`'s
    /// fail-002), and with --reformat it reads only the old type,
    /// so firmware that falls back to it would stop in grub
    /// rescue.  It's renewed with GRUB: when the dump's ESP
    /// inventory says it's a copy, always; with --reformat, also
    /// when the restored files compare equal.  (FAT finds EFI/BOOT
    /// in any case.)
    fn fallback(&self, grub: &EfiGrub) -> Fallback {
        // autorewritten
        let ubuntus = self.grub_install_is_ubuntus();
        let own = if ubuntus { &grub.owns[0] } else { &grub.id };
        let removable = self.opts.removable;
        // DECISION(other-systems-fallback-loader): another system's loader in EFI/BOOT is
        // kept, unless --removable. Alternative: write over it, as Ubuntu's grub-install
        // does. User, 2026-12-14.
        let others = if ubuntus && !removable {
            self.others_fallback(&grub.owns)
        } else {
            None
        };
        // Nor is another system's renewed as a copy of ID's GRUB,
        // when ID is that system's directory.
        let may_renew = !removable && others.is_none();
        let copy = may_renew && self.fallback_is_grub_copy(&grub.id);
        Fallback {
            own: own.clone(),
            copy,
            renew: may_renew && !copy && !self.opts.reformats.is_empty(),
            written: removable || copy || others.is_none() && self.grub_install_writes_fallback(),
            others,
        }
    }

    /// The notes for V\OS, whose installer's removable mode puts GRUB at the
    /// fallback path alone.  WRITTEN: that gets GRUB here; WARNED: a warning
    /// says already how it starts.
    fn vitruvian_notes(&mut self, grub: &EfiGrub, written: bool, warned: bool) {
        // autorewritten
        let EfiGrub { names, id, .. } = grub;
        let dirs = grub.id_first();
        if !dir_has(self.grub_esp_files(), id, &format!("/{}", names.grub)) {
            let fallback = if written {
                format!("the fallback {} is written with it", names.fallback)
            } else {
                self.fallback_kept(&dirs)
            };
            self.notes.push(format!("VitruvianOS: GRUB is written to EFI/{id}, where its installer puts it, though the dump lists no {} on the ESP; {fallback}", grub.loader()));
        }
        if !warned {
            self.notes.extend(self.vitruvian_start(&dirs, written));
        }
    }

    /// The notes for a fallback that is a copy of OTHER, another system's
    /// loader, and so is kept.  OWN: this system's directory.
    fn others_fallback_notes(&mut self, grub: &EfiGrub, own: &str, other: &str) {
        // autorewritten
        let id = &grub.id;
        let has_entry = self.entry_bootloader_id().is_some();
        if !own.eq_ignore_ascii_case(id) {
            let by = if has_entry {
                "which a boot entry of the source names"
            } else {
                "picked with no boot entry to say"
            };
            self.notes.push(format!("GRUB is written to EFI/{id}, {by}, though EFI/{own} is this system's by its name: if EFI/{id} is another system's, its loader there is overwritten; only the fallback in EFI/BOOT, a copy of {other}, is left as restored"));
        }
        // The source's entry is what started this system.
        if self.opts.no_nvram && has_entry {
            self.notes.push(format!("--no-nvram: no boot entry is made, and the fallback {} is a copy of {other}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/{id}'s loader (efibootmgr --create --loader), or give --removable (this system's loader at the fallback path, over the other's)", grub.names.fallback));
        }
    }

    /// What there is to say of a booting fallback that isn't renewed as a
    /// copy of GRUB.
    ///
    /// One that is a copy of another directory's
    /// loader (no boot entry, GRUB's directory not the one it
    /// copies: the stale-directory cost, docs/design/sparky.md)
    /// is left as restored, `renew` finding it unlike EFI/ID's
    /// GRUB: on a shared ESP it can be the other system's.
    /// Said; and when --reformat makes /boot's filesystem again,
    /// a problem, since if it is this system's old GRUB it reads
    /// only the old type.
    ///
    /// The problem only when the fallback is a copy of that
    /// directory's GRUB image, as grub-install or an installer's
    /// fallback copy makes it: a copy of its shim (Zorin's
    /// beside a Debian) is that system's, which --reformat of
    /// this one's filesystem doesn't break, and --removable
    /// would overwrite.  Even a GRUB copy can be another
    /// system's (the open item in docs/design/sparky.md).  No
    /// problem for a copy of EFI/ID's own GRUB where ID is the
    /// other system's directory (OWN isn't ID): the fallback
    /// kept is that system's, and the note is enough.
    ///
    /// One that Ubuntu's grub-install writes after all, a copy
    /// of a loader in a second directory by one of this system's
    /// names, isn't left: the note and the problem say so (it
    /// may still be another system's, a real Ubuntu's EFI/ubuntu
    /// beside elementary's EFI/elementary).
    ///
    /// A fallback that is a copy of no found directory's loader
    /// (nor Windows's) is left as restored too: a source whose
    /// GRUB lived only there (grub-install --removable), its
    /// pick a stale directory or none.  Under such a
    /// --reformat, said.
    fn old_fallback_notes(&mut self, grub: &EfiGrub, fallback: &Fallback) {
        // autorewritten
        let (id, file) = (&grub.id, grub.names.fallback);
        let overwritten = fallback.others.is_none() && self.grub_install_writes_fallback();
        // (V\OS's own directory is EFI/ID alone: `vitruvian_start` says how to
        // start it, and never to write over the other's loader.)
        let reformat_grub = self.reformat_reaches_grub() && !self.is_vitruvian();
        let Some((other, is_grub)) = self.unrenewed_fallback(&fallback.own) else {
            // Not said of a fallback that Ubuntu's grub-install writes by
            // default: that one isn't left.
            if reformat_grub && !overwritten && self.fallback_left_alone() {
                self.notes.push(format!("--reformat: the booting fallback {file} is no copy of EFI/{id}'s loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there"));
            }
            return;
        };
        self.notes.push(if overwritten {
            format!("the booting fallback {file} is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, and this system's grub-install (Ubuntu's) writes EFI/{id}'s loader to the fallback path too, by default (on a shared ESP the old one can be another system's)")
        } else {
            format!("the booting fallback {file} is a copy of EFI/{other}'s loader, not renewed: GRUB is written to EFI/{id}, and with no boot entry the firmware boots the fallback as restored (on a shared ESP it can be another system's)")
        });
        if reformat_grub && is_grub && self.unrenewed_fallback(id).is_some() {
            self.problems.push(if overwritten {
                format!("--reformat: the booting fallback {file} is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites with EFI/{id}'s loader by default: give --removable to say that it may (this system's loader at the fallback path, over EFI/{other}'s copy, then checked)")
            } else {
                format!("--reformat: the booting fallback {file} is a copy of EFI/{other}'s GRUB, not renewed; if it is this system's GRUB as it was, it reads /boot only as the old filesystem type and the firmware stops in grub rescue: give --removable (this system's GRUB at the fallback path, over EFI/{other}'s copy) or leave out --reformat")
            });
        }
    }

    /// The steps that write GRUB, and the fallback loader where it goes with
    /// that.
    ///
    /// --removable: Debian's grub-install writes the fallback
    /// path itself (--force-extra-removable, a Debian patch), and
    /// Ubuntu's 2.12 by default (its option is the opposite,
    /// --no-extra-removable), which the restored grub-install's
    /// --help says at load time (`debian_grub_removable`);
    /// upstream GRUB's refuses Debian's option (Alpine's, Arch's,
    /// Gentoo's), so its image is copied there after it
    /// (`BackShot2`'s fail-003).
    fn grub_efi_steps(
        &self,
        sys: &System<'_>,
        grub: &EfiGrub,
        fallback: &Fallback,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let t = sys.t;
        let EfiGrub {
            names,
            esp,
            id,
            via_shim,
            ..
        } = grub;
        let loader = format!("{t}{esp}/{}", grub.loader());
        let copy = format!("{t}{esp}/{}", names.fallback);
        let (q_loader, q_copy) = (shell_quote(&loader), shell_quote(&copy));
        // A yes stays until the fallback is renewed (load/kept.rs):
        // after grub-install the two differ, so a stage run again
        // after a stop there couldn't tell.  A no isn't kept: it is
        // still right then, but wrong where the ESP wasn't mounted.
        let is_grub = crate::load::kept::fallback_is_grub();
        if fallback.renew {
            let script = format!(
                "[ -e {is_grub} ] || [ ! -f {q_copy} ] || ! cmp -s {q_copy} {q_loader} || touch {is_grub}"
            );
            out.push(Cmd::new(&["sh", "-c", &script]).why("--reformat: is the fallback loader a copy of GRUB? (it is where a boot stage that didn't end found so)"));
        }
        let install = [
            "chroot",
            t,
            self.grub_tool("install"),
            &format!("--target={}", names.grub_efi_target),
            &format!("--efi-directory={esp}"),
            &format!("--bootloader-id={id}"),
            "--no-nvram",
        ]
        .map(str::to_string);
        let debians = self.grub_install_is_debians();
        out.push(if self.opts.removable && debians {
            self.debian_grub_removable(&install, t, esp, id, *via_shim)
        } else if let Some(other) = &fallback.others {
            self.grub_keep_fallback(&install, &fallback.own, other)
        } else {
            Cmd::new(&install)
        });
        if self.is_openmandriva() {
            out.extend(self.cryptomount_check(&loader, &grub.loader()));
        }
        if fallback.renew {
            let script =
                format!("[ ! -e {is_grub} ] || {{ cp {q_loader} {q_copy} && rm -f {is_grub}; }}");
            out.push(
                Cmd::new(&["sh", "-c", &script])
                    .why("--reformat: the fallback loader, a copy of GRUB, renewed with it"),
            );
        }
        if fallback.copy {
            out.push(Cmd::new(&["cp", &loader, &copy]).why(format!("the fallback loader, {}, a copy of GRUB on the source, renewed with it: the old one names /boot's partition as it was", names.fallback)));
        }
        if self.opts.removable && !debians {
            out.push(self.grub_removable_copy(t, esp, id, *via_shim));
        }
        out.extend(self.gazelle_stub(t, esp, id));
    }

    fn systemd_boot(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        // Through shim (openSUSE's sdbootutil): the ESP's shim, its
        // signed systemd-boot and the fallback came back with the ESP.
        // bootctl install would put an unsigned systemd-boot where shim
        // is the fallback, EFI/BOOT/BOOTX64.EFI.
        if sys.via_shim {
            self.notes.push("systemd-boot through shim: shim, systemd-boot and the loader entries are the restored ESP's; only the boot entries are made".into());
            return;
        }
        if let Some(note) = sys.store.and_then(|store| store.systemd_boot) {
            self.notes.push(note.into());
            let name = self.boot_names().systemd_boot;
            let image = self.esp_file(&format!("/{name}"));
            let image = image.unwrap_or_else(|| format!("EFI/systemd/{name}"));
            out.extend(self.store_removable(&image));
            return;
        }
        // Gentoo's bls and uki layouts keep /etc/kernel/entry-token
        // as the source had it (load/gentoo_bls.rs).
        out.push(self.gentoo_bootctl(sys.t).unwrap_or_else(|| {
            Cmd::new(&["chroot", sys.t, "bootctl", "install", "--no-variables"])
        }));
        out.extend(self.gen_systemd_boot(sys.t));
    }

    /// `BigLinux`'s installer ends with btrfs-fix: /boot and GRUB's files
    /// rewritten uncompressed, which the restore and this stage wrote
    /// through compress-force=zstd.  After the initramfs and grub.cfg.
    fn biglinux_uncompressed(&self, sys: &System<'_>) -> Vec<Cmd> {
        // autorewritten
        let on_btrfs = |dir: &str| self.fstab_type_of(dir).as_deref() == Some("btrfs");
        if sys.os != "biglinux" || !on_btrfs("/boot") {
            return Vec::new();
        }
        let dirs = ["/boot", "/usr/share/grub"].into_iter();
        dirs.filter(|d| on_btrfs(d))
            .map(|d| {
                let dir = format!("{}{d}", sys.t);
                Cmd::new(&["btrfs", "filesystem", "defragment", "--nocomp", "-r", &dir]).why(
                    format!("{d} uncompressed, as BigLinux's installer leaves it (its btrfs-fix)"),
                )
            })
            .collect()
    }

    /// `AnduinOS`'s Disk Snapshots Manager (decision 6): a note only.
    fn anduinos_snapshots_note(&mut self, sys: &System<'_>) {
        let manager = ["boot", "packages", "anduinos-btrfs-snapshots-manager"];
        if sys.os == "anduinos"
            && self.layout.str_at(&manager).is_some()
            && !self.layout.arr(&["storage", "btrfs"]).is_empty()
        {
            self.notes.push("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID, which a restore can't keep (the subvolumes are made anew), so its snapshot list and Factory Reset may need re-pointing at the restored snapshots".into());
        }
    }

    fn boot_entries(&mut self, sys: &System<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        out.extend(self.efi_entries());
        if sys.os == "slackware" && sys.loader == "elilo" {
            out.extend(self.elilo_entry());
        }
        if sys.solus {
            out.extend(self.solus_entry());
        }
        if self.is_qubes() && sys.loader == "grub" {
            out.extend(self.qubes_entry());
        }
    }

    /// `SELinux` labels: the restore kept every file's; what this stage
    /// wrote (initramfs images, grub.cfg, the log, bootctl's
    /// /etc/kernel/entry-token) gets the policy's, and so does what
    /// had another in /boot and /etc/kernel.  What was restored there
    /// without a label is left without one (load/nolabel.rs, which notes
    /// what that is at `KEPT_AT`).
    fn selinux_labels(&self, t: &str, kept_at: usize, out: &mut Vec<Cmd>) {
        // autorewritten
        out.push(
            Cmd::new(&[
                "chroot",
                t,
                "sh",
                "-c",
                "[ -f /etc/selinux/config ] || exit 0; . /etc/selinux/config; [ \"${SELINUX:-disabled}\" != disabled ] || exit 0; f=/etc/selinux/${SELINUXTYPE:-targeted}/contexts/files/file_contexts; [ ! -f \"$f\" ] || ! command -v setfiles >/dev/null || { [ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles \"$f\" /boot /var/log/bko-holt \"$@\"; }",
            ])
            .why("SELinux labels for the files the boot stage wrote"),
        );
        self.no_label_around(t, &["/boot", "/etc/kernel"], kept_at, out);
        out.extend(self.mount_point_labels());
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
        // autorewritten
        let groups = self.bare_mount_points();
        if groups.is_empty() {
            return None;
        }
        let shown = |p: &str| format!("\"$r\"{}", shell_quote(p));
        let mut script = format!("{SELINUX_SETFILES_GATE}r={RUN_DIR}/mount-points");
        for (on, places) in &groups {
            let at = if on == "/" {
                "\"$r\"".into()
            } else {
                shown(on)
            };
            let places: Vec<String> = places.iter().map(|p| shown(p)).collect();
            script.push_str(&format!("; mkdir -p {at} && mount --bind {} {at} || exit 1; setfiles -r \"$r\" \"$f\" {}; s=$?; umount {at}; [ $s = 0 ] || exit $s", shell_quote(on), places.join(" ")));
        }
        Some(Cmd::new(&["chroot", &self.opts.target, "sh", "-c", &script]).why("SELinux labels for the mount points load made, which the mounts hide from the restore"))
    }

    /// The mount points for `mount_point_labels`: each filesystem's own, with
    /// those directly on it, shallowest first.
    fn bare_mount_points(&self) -> Vec<(String, Vec<String>)> {
        // autorewritten
        const WITHOUT_XATTRS: [&str; 6] = ["vfat", "msdos", "exfat", "ntfs", "ntfs3", "fuseblk"];
        let target = self.opts.target.trim_end_matches('/');
        // Not under the chroot's own /dev, /proc, /sys and /run, which
        // hide the restored ones (and TrueNAS's other boot environments
        // at /run/bko-be: load's mounts, not the system's).
        let shows = |p: &str| {
            let hidden = ["/dev", "/proc", "/sys", "/run"];
            !hidden.iter().any(|d| crate::load::shared::under_dir(p, d))
        };
        let dirs = self.mount_points.iter();
        let places = dirs.filter_map(|d| d.strip_prefix(target));
        let mut places: Vec<&str> = places
            .map(|p| if p.is_empty() { "/" } else { p })
            .filter(|p| shows(p))
            .collect();
        places.sort_unstable();
        places.dedup();
        let is_below =
            |p: &str, on: &str| p != on && (on == "/" || p.starts_with(&format!("{on}/")));
        let mounted = places.iter().filter(|p| **p != "/").filter_map(|p| {
            let holders = places.iter().filter(|on| is_below(p, on));
            Some((*holders.max_by_key(|on| on.len())?, *p))
        });
        // The places where others were hidden may be bare too.
        let moved = self.moved_dirs.iter().filter(|d| d.bare && shows(&d.at));
        let moved = moved.map(|d| (d.on.as_str(), d.at.as_str()));
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (on, place) in mounted.chain(moved) {
            let ty = self.fstab_type_of(on);
            if ty.is_some_and(|ty| WITHOUT_XATTRS.contains(&ty.as_str())) {
                continue;
            }
            match groups.iter_mut().find(|(g, _)| g == on) {
                Some((_, places)) => places.push(place.to_string()),
                None => groups.push((on.to_string(), vec![place.to_string()])),
            }
        }
        groups.sort_by_key(|(on, _)| {
            if on == "/" {
                0
            } else {
                on.matches('/').count()
            }
        });
        groups
    }

    /// `bko-holt rewrite` for --reformat (rewrite.rs): first the restored
    /// files that name the old filesystems, before the initramfs and the
    /// loader are made from them; with CHECK, at the end, the initramfs read
    /// back for the new type's module, and what's left of the old type listed.
    fn rewrite_cmd(&self, check: bool) -> Option<Cmd> {
        // autorewritten
        let opts = self.opts;
        if opts.reformats.is_empty() {
            return None;
        }
        let mut argv = vec![
            own_exe(),
            "rewrite".into(),
            opts.layout.clone(),
            opts.target.clone(),
        ];
        argv.extend(check.then(|| "--check".into()));
        for (mount, ty) in &opts.reformats {
            argv.extend(["--reformat".into(), format!("{mount}={ty}")]);
        }
        Some(Cmd::new(&argv).why(if check {
            "--reformat: the initramfs has the new type's module; what's left of the old type, listed"
        } else {
            "--reformat: fstab and the kernel command lines for the new filesystem"
        }))
    }

    /// How every Linux boot stage ends (ostree's too, load/ostree.rs): the
    /// atimes put back, then the read-only btrfs subvolumes made so.
    pub(crate) fn boot_tail(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        // Last but for read-only flags: nothing may read the tree after this.
        // (touch can't put an atime back on a read-only subvolume.)
        let mut out = vec![self.atimes_cmd(t, "restore")];
        let layout = self.layout;
        for fs in layout.arr(&["storage", "btrfs"]) {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            let subs = self.read_only_subvolumes(uuid, fs);
            // The top level's own ro (docs/design/steamos.md, S3): last, once
            // the subvolumes under it are done.
            let top_ro = fs.bool_at(&["top_level", "readonly"]) == Some(true);
            if subs.is_empty() && !top_ro {
                continue;
            }
            let Some(dev) = self.btrfs_dev(uuid, Some(fs)) else {
                continue;
            };
            let top = btrfs_top(uuid);
            let read_only =
                |at: &str| Cmd::new(&["btrfs", "property", "set", "-ts", at, "ro", "true"]);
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
            out.extend(subs.iter().map(|p| read_only(&format!("{top}/{p}"))));
            if top_ro {
                out.push(
                    read_only(&top)
                        .why("the top level (subvolume 5) read-only, as the source's was"),
                );
            }
            out.push(Cmd::new(&["umount", &top]));
        }
        out
    }

    /// The read-only subvolumes of the btrfs FS (UUID) that the boot stage
    /// makes so: not those that aren't made, nor those that the restore stage
    /// did.
    fn read_only_subvolumes(&self, uuid: &str, fs: &Value) -> Vec<String> {
        // autorewritten
        let plan = self.btrfs.get(uuid);
        let subs = fs.arr_at(&["subvolumes"]).iter();
        subs.filter(|v| v.get_bool("readonly") == Some(true))
            .filter(|v| self.not_made_kind(fs, v).is_none())
            .filter_map(|v| v.get_str("path"))
            .map(|p| p.trim_start_matches("<FS_TREE>/"))
            .filter(|p| !plan.is_some_and(|plan| plan.is_shared(p)))
            .map(str::to_string)
            .collect()
    }

    /// The type of the filesystem fstab mounts `dir` (an absolute path) on:
    /// its deepest mount at or above it.  As the line has it (`auto` too), but
    /// for a btrfs's.
    fn fstab_type_of(&self, dir: &str) -> Option<String> {
        // autorewritten
        let holds = |file: &str| {
            file == "/"
                || dir == file
                || dir.starts_with(&format!("{}/", file.trim_end_matches('/')))
        };
        let lines = self.layout.arr(&["storage", "fstab"]).iter();
        let mounts = lines.filter(|e| !self.is_gone(e)).filter_map(|e| {
            let ty = if mounts_btrfs(&self.layout.v, e) {
                "btrfs"
            } else {
                e.get_str("type")?
            };
            Some((e.get_str("file")?, ty))
        });
        let holders = mounts.filter(|(file, ty)| *ty != "swap" && holds(file));
        let (_, ty) = holders.max_by_key(|(file, _)| file.len())?;
        Some(ty.to_string())
    }
}
