//! The other boot loaders: a store system's GRUB, rEFInd, Solus's
//! clr-boot-manager, Proxmox's boot tool and Debian's systemd-boot.

use super::Builder;
use super::cmd::{Cmd, safe_target_subpath};
use super::efientries::efi_dedupe;
use super::mount::mount_options;
use super::names::s;
use crate::json::Value;
use crate::load::layout::TableKind;
use crate::load::shell_quote;

impl Builder<'_> {
    /// `AnduinOS` with its own GRUB on the ESP, signed with the machine's MOK:
    /// the dump found the MOK beside anduinos-grub (boot.loader.mok), or the
    /// firmware booted shim and anduinos-grub is installed.
    /// Solus's ESP mounted at /boot in the target, as it was when the dump
    /// was made (boot.esps' `mounted_at` /boot, `in_fstab` false), with its
    /// mount's options; fstab has no line for it.
    pub(super) fn solus_esp_mount(&mut self) -> Vec<(String, Cmd)> {
        let target = self.opts.target.clone();
        let esp = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .find(|e| s(e, "mounted_at").as_deref() == Some("/boot"))
            .and_then(|e| s(e, "device"));
        let Some(src) = esp else {
            self.problems.push("Solus: no ESP was mounted at /boot when the dump was made, so the restore has nowhere to put the kernels and the loader".into());
            return Vec::new();
        };
        let Some(dev) = self.names.dev(&src) else {
            self.problems
                .push(format!("Solus: its ESP {src} (at /boot) isn't restored"));
            return Vec::new();
        };
        let opts = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target").as_deref() == Some("/boot"))
            .and_then(|m| s(m, "options"))
            .map_or_else(|| "defaults".into(), |o| mount_options(&o));
        self.notes.push(format!("Solus: its ESP {src} is mounted at /boot for the restore, though fstab has no line for it (clr-boot-manager mounts it when it needs it)"));
        vec![(
            "/boot".into(),
            Cmd::new(&[
                "mount",
                "-t",
                "vfat",
                "-o",
                &opts,
                &dev,
                &format!("{target}/boot"),
            ]),
        )]
    }

    pub(super) fn solus_cbm(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("solus")
            && self.layout.str_at(&["boot", "loader", "manager"]) == Some(crate::boot::CBM)
    }

    /// Solus's boot entry, as clr-boot-manager makes it ("Solus Linux
    /// Bootloader", its shim \EFI\com.solus-project\bootloaderx64.efi on
    /// the ESP that holds it), when `efi_entries` made none for that shim: a
    /// source booted from the fallback path (blank NVRAM) has none.  Last,
    /// so that it comes first in `BootOrder`.
    pub(super) fn solus_entry(&mut self) -> Vec<Cmd> {
        let shim = crate::boot::CBM_SHIM;
        let loader = format!("\\{}", shim.replace('/', "\\"));
        let order: Vec<String> = self
            .layout
            .v
            .at(&["boot", "efi", "boot_order"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let on_layout = |part: &str| {
            self.layout
                .disks
                .iter()
                .any(|d| d.parts.iter().any(|p| p.name == part))
        };
        let made = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .any(|e| {
                s(e, "number").is_some_and(|n| order.contains(&n))
                    && s(e, "file").is_some_and(|f| {
                        f.replace('/', "\\")
                            .trim_start_matches('\\')
                            .eq_ignore_ascii_case(&loader[1..])
                    })
                    && e.at(&["partition", "device"])
                        .and_then(Value::as_str)
                        .is_some_and(on_layout)
            });
        if made {
            return Vec::new();
        }
        let holds = |esp: &Value| {
            esp.at(&["contents", "files"])
                .and_then(Value::as_array)
                .is_some_and(|f| {
                    f.iter().any(|f| {
                        f.get("path")
                            .and_then(Value::as_str)
                            .is_some_and(|p| p.eq_ignore_ascii_case(shim))
                    })
                })
        };
        let Some(part) = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .find(|e| holds(e))
            .and_then(|e| s(e, "device"))
        else {
            self.problems.push(format!("Solus: no ESP in the dump holds clr-boot-manager's shim, {shim}, so there's nothing to boot"));
            return Vec::new();
        };
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|p| p.name == part)
                .map(|p| (d.name.clone(), p.number))
        }) else {
            self.notes.push(format!(
                "Solus: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        vec![
            efi_dedupe(&format!("/dev/{tgt}"), num, &loader),
            Cmd::new(&["efibootmgr", "--quiet", "--create", "--disk", &format!("/dev/{tgt}"), "--part", &num.to_string(), "--label", crate::boot::CBM_ENTRY, "--loader", &loader])
                .why("Solus: the boot entry clr-boot-manager makes (the source's NVRAM had none for its shim)"),
        ]
    }

    /// `boot.proxmox_boot`, when the source's ESPs are proxmox-boot-tool's.
    pub(super) fn proxmox_boot(&self) -> Option<&Value> {
        self.layout
            .v
            .at(&["boot", "proxmox_boot"])
            .filter(|v| !v.is_null())
    }

    /// The source devices of the ESPs that proxmox-boot-tool keeps in
    /// systemd-boot mode: `init` runs bootctl install on each, which makes
    /// its own boot entry for it.
    pub(super) fn proxmox_systemd_boot_esps(&self) -> Vec<String> {
        let Some(pb) = self.proxmox_boot() else {
            return Vec::new();
        };
        pb.get("esps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| s(e, "mode").as_deref() == Some("systemd-boot"))
            .filter_map(|e| s(e, "device"))
            .collect()
    }

    /// Proxmox VE's ESPs, rebuilt by their owner (docs/design/proxmox.md,
    /// decisions 3-5): format made each with its volume ID, so
    /// /etc/kernel/proxmox-boot-uuids is still true; in the chroot,
    /// `proxmox-boot-tool init` on each in the list's order, by the
    /// source's mode (not by this machine's firmware, as `reinit` would),
    /// then one `refresh` (every kernel, initrd and loader entry on every
    /// ESP, the pin and manual kernels honoured), then the list written back
    /// as it was.  Only Proxmox VE 9 and systemd-boot mode are supported:
    /// GRUB's modes (BIOS, or EFI, through shim or not) are written but
    /// refused, not tested.
    pub(super) fn proxmox_boot_cmds(&mut self, t: &str, via_shim: bool) -> Vec<Cmd> {
        let pb = self.proxmox_boot().cloned().unwrap_or(Value::Null);
        let mut out = Vec::new();
        match self.layout.str_at(&["os", "product"]) {
            Some(p) if p.strip_prefix("Proxmox VE ").and_then(|v| v.split('.').next()) == Some("9") => {}
            Some(p) => self.problems.push(format!("Proxmox: the source is {p}; bko-holt load rebuilds proxmox-boot-tool's ESPs on Proxmox VE 9 only")),
            None => self.problems.push("Proxmox: proxmox-boot-tool keeps the source's ESPs, but the dump names no Proxmox VE release (pve-manager isn't installed); bko-holt load rebuilds them on Proxmox VE 9 only".into()),
        }
        if via_shim {
            self.problems.push("Proxmox through shim (Secure Boot, signed GRUB on each ESP): bko-holt load doesn't support it (not tested)".into());
        }
        let uuids: Vec<String> = pb
            .get("uuids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|u| u.as_str().map(str::to_string))
            .collect();
        if uuids.is_empty() {
            self.problems.push(format!("Proxmox: {} lists no ESP, so proxmox-boot-tool has nothing to rebuild and the restored system wouldn't boot", crate::boot::PROXMOX_BOOT_UUIDS));
        }
        let esps = pb
            .get("esps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut modes: Vec<String> = Vec::new();
        for u in &uuids {
            let e = esps
                .iter()
                .find(|e| s(e, "uuid").as_deref() == Some(u.as_str()));
            let Some(dev) = e.and_then(|e| s(e, "device")) else {
                self.problems.push(format!("Proxmox: {} lists ESP {u}, which no partition on the source has; proxmox-boot-tool couldn't rebuild it", crate::boot::PROXMOX_BOOT_UUIDS));
                continue;
            };
            if self.names.dev(&dev).is_none() {
                self.problems.push(format!("Proxmox: ESP {u} is {dev}, which this layout doesn't make; proxmox-boot-tool couldn't rebuild it"));
                continue;
            }
            let mode = e.and_then(|e| s(e, "mode"));
            let mut a = vec![
                "proxmox-boot-tool".to_string(),
                "init".into(),
                format!("/dev/disk/by-uuid/{u}"),
            ];
            match mode.as_deref() {
                Some("systemd-boot") => {}
                Some(m @ ("grub-efi" | "grub-bios")) => {
                    a.push("grub".into());
                    self.problems.push(format!("Proxmox: ESP {u} ({dev}) is in proxmox-boot-tool's GRUB mode ({m}); bko-holt load supports only its systemd-boot mode (GRUB's isn't tested)"));
                }
                _ => {
                    self.problems.push(format!("Proxmox: the dump doesn't say ESP {u} ({dev})'s proxmox-boot-tool mode (its files couldn't be read)"));
                    continue;
                }
            }
            let m = mode.unwrap_or_default();
            if !modes.contains(&m) {
                modes.push(m.clone());
            }
            let why = format!(
                "ESP {u} ({dev}): made again by proxmox-boot-tool, in its {m} mode as on the source"
            );
            // --no-nvram: bootctl install (in init) would make its boot
            // entry.  With efivarfs merely unmounted, systemd 257's bootctl
            // --graceful still fails ("Failed to create EFI Boot variable
            // entry: No such file or directory", HoltTest1 pve6-1..4), so
            // init runs over an empty tmpfs in efivarfs' place, in a mount
            // namespace of its own: its writes land there and are thrown
            // away, the machine's NVRAM untouched.  If the tmpfs can't be
            // mounted, init doesn't run (it would write the real NVRAM).
            out.push(if self.opts.no_nvram {
                let cmd = format!("mount -t tmpfs -o mode=0755 bko-novars {}/sys/firmware/efi/efivars && exec chroot {} {}", shell_quote(t), shell_quote(t), a.iter().map(|x| shell_quote(x)).collect::<Vec<_>>().join(" "));
                Cmd::new(&["unshare", "--mount", "--propagation", "private", "sh", "-c", &cmd]).why(format!("{why}; --no-nvram: over an empty tmpfs in place of the EFI variables, in a mount namespace of its own"))
            } else {
                let mut argv = vec!["chroot".to_string(), t.to_string()];
                argv.extend(a);
                Cmd { argv, why: Some(why), ..Cmd::default() }
            });
        }
        out.push(
            Cmd::new(&["chroot", t, "proxmox-boot-tool", "refresh"]).why(
                "every kernel, initrd and loader entry onto every ESP, as a kernel update does",
            ),
        );
        let list: String = uuids.iter().map(|u| format!("{u}\n")).collect();
        out.push(
            Cmd::write_file(&format!("{t}{}", crate::boot::PROXMOX_BOOT_UUIDS), list)
                .why("proxmox-boot-tool's list of ESPs as the source had it (init adds to it)"),
        );
        let n = out.len() - 2;
        self.notes.push(format!(
            "Proxmox: proxmox-boot-tool rebuilt {n} ESP{} ({}); their old content isn't in the archive",
            if n == 1 { "" } else { "s" },
            if modes.is_empty() { "none".to_string() } else { modes.join(", ") }
        ));
        out
    }

    /// Chimera's systemd-boot entries, remade as its kernel hook
    /// (/usr/lib/kernel.d/99-gen-systemd-boot.sh) remakes them: one per
    /// kernel in /boot and a recovery one, named by /etc/kernel/entry-token.
    /// The command line is /etc/default/systemd-boot's and
    /// systemd-boot-cmdline's, restored; root= is theirs when they have one,
    /// else kernel-root-detect's, from what / is mounted from in the chroot
    /// (the target's root, by PARTUUID, /dev/mapper name or UUID), never the
    /// rescue system's /proc/cmdline.  Its exit status 1 is "made nothing"
    /// (disabled, or bootctl says systemd-boot isn't installed), which the
    /// hook doesn't count as failing: the restored ESP's entries stay.
    /// Other systems with systemd-boot write their entries with
    /// kernel-install or their own tools, and they came back with the ESP.
    pub(super) fn gen_systemd_boot(&self, t: &str) -> Option<Cmd> {
        if self.layout.str_at(&["os", "id"]) != Some("chimera")
            || self
                .layout
                .str_at(&["boot", "packages", "systemd-boot"])
                .is_none()
        {
            return None;
        }
        Some(
            Cmd::new(&[
                "chroot",
                t,
                "sh",
                "-c",
                "gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo 'gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay' >&2; r=0; }; exit \"$r\"",
            ])
            .why("the boot entries, for the restored kernels and root (Chimera's gen-systemd-boot, as its kernel hook runs it)")
            .warns(),
        )
    }

    /// A store system (NixOS, Guix System) with --removable: the ESP's
    /// loader image `img` (a path on the ESP) is copied to the fallback
    /// path, EFI/BOOT/BOOTX64.EFI (BOOTAA64.EFI on ARM64), unless the
    /// restored ESP has one (bootctl install, which NixOS runs, writes it).
    /// Nothing runs in the chroot.
    /// A store system's UEFI GRUB image, kept as restored, with its prefix
    /// set to /boot's partition (/'s, without a /boot) by its number in the
    /// layout (`bko-holt grub-prefix`, load/grubprefix.rs): the source's
    /// grub-install, with the ESP on /boot's disk, named that partition by
    /// number in the image ("(,gpt3)/boot/grub", Guix's), and a layout
    /// that numbers it otherwise would leave GRUB in rescue mode
    /// (`BackShot2`'s guix15 cases).  IMG, and the fallback loader only when
    /// the dump's ESP inventory says it is a copy of IMG (`same_as)`: on a
    /// shared ESP the fallback can be another system's GRUB, whose prefix
    /// names that system's partition, and is left as restored.  (Without
    /// one, --removable copies IMG there after this.)  Each is left as it is
    /// when it names the same number already, names no partition by number,
    /// or isn't GRUB.  Nothing when /boot isn't a partition on the ESP's disk
    /// (LUKS, LVM, RAID: grub-install searched for it instead).
    pub(super) fn store_grub_prefix(&mut self, img: &str) -> Vec<Cmd> {
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let dev = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
                .and_then(|m| s(m, "device"))
        });
        let Some(dev) = dev else { return Vec::new() };
        let esp_dev = self
            .layout
            .str_at(&["boot", "esps", &self.grub_esp(), "device"])
            .map(str::to_string);
        let found = self
            .layout
            .disks
            .iter()
            .find_map(|d| d.parts.iter().find(|p| p.name == dev).map(|p| (d, p)));
        let Some((disk, part)) = found else {
            return Vec::new();
        };
        if !esp_dev.is_some_and(|e| disk.parts.iter().any(|p| p.name == e)) {
            return Vec::new();
        }
        let kind = match disk.table.as_ref().map(|t| &t.kind) {
            Some(TableKind::Gpt) => "gpt",
            Some(TableKind::Mbr) => "msdos",
            None => return Vec::new(),
        };
        let esp = format!(
            "{}{}",
            self.opts.target,
            self.layout
                .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                .filter(|m| safe_target_subpath(m))
                .unwrap_or("/boot")
                .trim_end_matches('/')
        );
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let n = self.boot_names();
        let at = format!("{kind}{}", part.number);
        let mut argv = vec![
            exe,
            "grub-prefix".into(),
            at.clone(),
            format!("{esp}/{img}"),
        ];
        let copy = self.esp_files_same(n.fallback, img);
        if copy {
            argv.push(format!("{esp}/{}", n.fallback));
        }
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        vec![Cmd::new(&argv).why(format!(
            "the restored GRUB image's prefix names /boot/grub's partition by number (it was made on the ESP's own disk): set to {dev}'s, ({at}); left as it is where it names that already"
        ))]
    }

    /// Why the source's BIOS core.img, which a store system without GRUB
    /// in its store (Guix) gets back as it is (grub-bios-setup writes it
    /// unchanged but for its sector addresses), wouldn't find /boot/grub on
    /// this layout: the dump's `boot.store.core_img_part` is the partition its
    /// prefix names by number ("gpt3" of "(,gpt3)/@/boot/grub"), and the
    /// layout numbers /boot's file system (/'s, without a /boot) otherwise.
    /// Its prefix is in the LZMA-compressed part, which load can't rebuild
    /// (grub-mkimage with the store's GRUB, gone; and the Reed-Solomon
    /// redundancy after it): GRUB would stop in grub rescue, so load
    /// refuses.  None when the numbers agree, or the dump doesn't say.
    pub(super) fn store_core_img_moved(&self, st: &crate::store::StoreSystem) -> Option<String> {
        let want = self
            .layout
            .str_at(&["boot", "store", "core_img_part"])?
            .to_string();
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let (target, dev) = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
                .and_then(|m| s(m, "device"))
                .map(|d| (*t, d))
        })?;
        let (disk, part) = self
            .layout
            .disks
            .iter()
            .find_map(|d| d.parts.iter().find(|p| p.name == dev).map(|p| (d, p)))?;
        let kind = match disk.table.as_ref().map(|t| &t.kind) {
            Some(TableKind::Gpt) => "gpt",
            Some(TableKind::Mbr) => "msdos",
            None => return None,
        };
        let at = format!("{kind}{}", part.number);
        (at != want).then(|| {
            format!(
                "{}: the source's BIOS core.img, which bko-holt load writes back as it is (the store has no GRUB to make another), finds /boot/grub by partition number, (,{want}), and this layout makes {target}'s file system {dev}, {at}: GRUB would stop in grub rescue. Keep it {want}; bko-holt load can't remake a Guix core.img",
                st.name
            )
        })
    }

    pub(super) fn store_removable(&self, img: &str) -> Vec<Cmd> {
        if !self.opts.removable {
            return Vec::new();
        }
        let esp = format!(
            "{}{}",
            self.opts.target,
            self.layout
                .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                .filter(|m| safe_target_subpath(m))
                .unwrap_or("/boot")
                .trim_end_matches('/')
        );
        let (src, dir) = (
            shell_quote(&format!("{esp}/{img}")),
            shell_quote(&format!("{esp}/EFI/BOOT")),
        );
        let f = self.boot_names().fallback_file;
        vec![
            Cmd::new(&[
                "sh",
                "-c",
                &format!("[ -e {dir}/{f} ] || {{ mkdir -p {dir} && cp {src} {dir}/{f}; }}"),
            ])
            .why("--removable: the ESP's loader at the fallback path too"),
        ]
    }

    /// `refind_linux.conf` (`boot.refind.linux_conf`) is kept as restored, so
    /// every root=UUID= and rd.luks.name=UUID=NAME (or rd.luks.uuid=) in it
    /// must name a filesystem or LUKS container the layout makes with that
    /// UUID; one that doesn't is a problem now, not a boot that can't find
    /// its root.
    pub(super) fn check_refind_uuids(&mut self) {
        let mut have: Vec<String> = Vec::new();
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                have.extend(
                    all.iter()
                        .filter_map(|x| x.at(&["content", "uuid"]).and_then(Value::as_str))
                        .map(str::to_ascii_lowercase),
                );
            }
        }
        let conf = self
            .layout
            .str_at(&["boot", "refind", "linux_conf", "path"])
            .unwrap_or("/boot/refind_linux.conf")
            .to_string();
        let mut missing: Vec<String> = Vec::new();
        for l in self.layout.arr(&["boot", "refind", "linux_conf", "lines"]) {
            for w in s(l, "options").unwrap_or_default().split_whitespace() {
                let u = if let Some(r) = w.strip_prefix("root=") {
                    r.strip_prefix("UUID=")
                        .or_else(|| r.strip_prefix("/dev/disk/by-uuid/"))
                } else if let Some(r) = w.strip_prefix("rd.luks.name=") {
                    // rd.luks.name=UUID=NAME, the UUID bare or with UUID=.
                    let r = r.strip_prefix("UUID=").unwrap_or(r);
                    r.split_once('=').map(|(u, _)| u)
                } else {
                    w.strip_prefix("rd.luks.uuid=")
                        .map(|r| r.strip_prefix("luks-").unwrap_or(r))
                };
                let Some(u) = u.filter(|u| !u.is_empty()) else {
                    continue;
                };
                let what = format!("{}={u}", w.split('=').next().unwrap_or(w));
                if !have.contains(&u.to_ascii_lowercase()) && !missing.contains(&what) {
                    missing.push(what);
                }
            }
        }
        for m in missing {
            self.problems.push(format!("rEFInd: {conf} has {m}, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot"));
        }
    }

    /// A store system's grub.cfg (Guix's boot.store) is kept as restored,
    /// with every generation's kernel and initrd in the store: each `search
    /// --fs-uuid` and `--label` in it, the root each `linux` line names
    /// (1.5.0's root=, older Guix's --root=), each generation's root device
    /// (its boot parameters' root-device) and any root= or --root= in its
    /// kernel arguments must name a file system (or LUKS container) the
    /// layout makes with that UUID or label.  One that doesn't is a problem
    /// now, not a GRUB or initrd that can't find its root at boot.  `search
    /// --file` and a /dev path are fine.  A dump without boot.store
    /// (NixOS's) has nothing to check.
    pub(super) fn check_store_grub_cfg(&mut self, st: &crate::store::StoreSystem) {
        let Some(store) = self
            .layout
            .v
            .at(&["boot", "store"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            return;
        };
        let (mut uuids, mut labels): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                for c in all.iter().filter_map(|x| x.get("content")) {
                    uuids.extend(s(c, "uuid").map(|u| u.to_ascii_lowercase()));
                    labels.extend(s(c, "label"));
                }
            }
        }
        let name = st.name;
        let cfg = store
            .at(&["grub_cfg", "path"])
            .and_then(Value::as_str)
            .unwrap_or("/boot/grub/grub.cfg")
            .to_string();
        let mut missing: Vec<String> = Vec::new();
        let mut miss = |m: String| {
            if !missing.contains(&m) {
                missing.push(m);
            }
        };
        for x in store
            .at(&["grub_cfg", "searches"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(k), Some(v)) = (s(x, "kind"), s(x, "value")) else {
                continue;
            };
            let found = match k.as_str() {
                "fs-uuid" => uuids.contains(&v.to_ascii_lowercase()),
                "label" => labels.contains(&v),
                _ => true,
            };
            if !found {
                miss(format!(
                    "{cfg} searches --{} {v}, which no file system in the layout has; the restored GRUB couldn't find it",
                    if k == "fs-uuid" { "fs-uuid" } else { "label" }
                ));
            }
        }
        let root_ok = |r: &str| {
            r.starts_with('/')
                || uuids.contains(&r.to_ascii_lowercase())
                || labels.iter().any(|l| l == r)
        };
        for r in store
            .at(&["grub_cfg", "roots"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !root_ok(r) {
                miss(format!(
                    "{cfg} boots with root {r}, which no file system in the layout has as its UUID or label; the restored initrd couldn't find its root"
                ));
            }
        }
        for g in store
            .get("generations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let n = g.get("number").and_then(Value::as_u64).unwrap_or(0);
            for a in g
                .get("kernel_arguments")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(r) = crate::store::root_arg(a).filter(|r| !root_ok(r)) {
                    miss(format!(
                        "generation {n} boots with root {r}, which no file system in the layout has as its UUID or label; its initrd couldn't find its root"
                    ));
                }
            }
            // Its root device (1.5.0's only word on the root: grub.cfg's
            // root= is made from it).
            let (k, v) = (
                g.at(&["root_device", "kind"]).and_then(Value::as_str),
                g.at(&["root_device", "value"]).and_then(Value::as_str),
            );
            if let (Some(k), Some(v)) = (k, v) {
                let ok = match k {
                    "uuid" => uuids.contains(&v.to_ascii_lowercase()),
                    "label" => labels.iter().any(|l| l == v),
                    _ => root_ok(v),
                };
                if !ok {
                    let what = match k {
                        "label" => format!("the label {v}"),
                        "uuid" => format!("UUID {v}"),
                        _ => v.to_string(),
                    };
                    miss(format!(
                        "generation {n}'s root device is {what}, which no file system in the layout has; its initrd couldn't find its root"
                    ));
                }
            }
        }
        for m in missing {
            self.problems.push(format!("{name}: {m}"));
        }
    }
}
