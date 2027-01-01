//! The other boot loaders: a store system's GRUB, rEFInd, Solus's
//! clr-boot-manager, Proxmox's boot tool and Debian's systemd-boot.

use super::Builder;
use super::cmd::{Cmd, safe_target_subpath};
use super::efientries::efi_dedupe;
use super::mount::mount_options;
use crate::boot::PROXMOX_BOOT_UUIDS;
use crate::json::Value;
use crate::load::layout::{Disk, Layout, Part, TableKind};
use crate::load::shell_quote;

/// Chimera's gen-systemd-boot (`Builder::gen_systemd_boot`), its exit
/// status 1 made a warning.
const GEN_SYSTEMD_BOOT: &str = "gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo 'gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay' >&2; r=0; }; exit \"$r\"";

/// LAYOUT's partition by the source name NAME, and its disk.
fn disk_and_part<'a>(layout: &'a Layout, name: &str) -> Option<(&'a Disk, &'a Part)> {
    let mut disks = layout.disks.iter();
    disks.find_map(|d| Some((d, d.parts.iter().find(|p| p.name == name)?)))
}

/// The partition that GRUB reads /boot from.
struct BootPartition<'a> {
    /// /boot, or / without one.
    mounted_at: &'static str,
    disk: &'a Disk,
    part: &'a Part,
}

impl BootPartition<'_> {
    /// As GRUB names it by number: "gpt3", "msdos1".
    fn grub_name(&self) -> Option<String> {
        let kind = match self.disk.table.as_ref()?.kind {
            TableKind::Gpt => "gpt",
            TableKind::Mbr => "msdos",
        };
        Some(format!("{kind}{}", self.part.number))
    }
}

/// None: it is on no partition of LAYOUT's disks itself.
fn boot_partition(layout: &Layout) -> Option<BootPartition<'_>> {
    // autorewritten
    let mounts = layout.arr(&["storage", "mounts"]);
    let (mounted_at, device) = ["/boot", "/"].into_iter().find_map(|dir| {
        let mount = mounts.iter().find(|m| m.get_str("target") == Some(dir))?;
        Some((dir, mount.get_str("device")?))
    })?;
    let (disk, part) = disk_and_part(layout, device)?;
    Some(BootPartition {
        mounted_at,
        disk,
        part,
    })
}

/// The UUIDs (lower case) and labels of the file systems and LUKS containers
/// that the layout makes.
struct MadeIds<'a> {
    uuids: Vec<String>,
    labels: Vec<&'a str>,
}

impl<'a> MadeIds<'a> {
    fn of(layout: &'a Layout) -> Self {
        // autorewritten
        let lists = ["disks", "md_arrays", "dm_devices"].into_iter();
        let devices = lists.flat_map(|list| layout.arr(&["storage", list]));
        let with_parts = devices.flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"])));
        let mut made = Self {
            uuids: Vec::new(),
            labels: Vec::new(),
        };
        for content in with_parts.filter_map(|d| d.get("content")) {
            let uuid = content.get_str("uuid");
            made.uuids.extend(uuid.map(str::to_ascii_lowercase));
            made.labels.extend(content.get_str("label"));
        }
        made
    }

    fn has_uuid(&self, uuid: &str) -> bool {
        self.uuids.contains(&uuid.to_ascii_lowercase())
    }

    fn has_label(&self, label: &str) -> bool {
        self.labels.contains(&label)
    }

    /// Whether ROOT, a root= argument's value, is one of them; a /dev path is
    /// fine.
    fn has_root(&self, root: &str) -> bool {
        root.starts_with('/') || self.has_uuid(root) || self.has_label(root)
    }
}

/// The UUID that WORD of a kernel command line names the root or a LUKS
/// container by.
fn refind_uuid(word: &str) -> Option<&str> {
    // autorewritten
    let (option, value) = word.split_once('=')?;
    match option {
        "root" => value
            .strip_prefix("UUID=")
            .or_else(|| value.strip_prefix("/dev/disk/by-uuid/")),
        // rd.luks.name=UUID=NAME, the UUID bare or with UUID=.
        "rd.luks.name" => {
            let named = value.strip_prefix("UUID=").unwrap_or(value);
            named.split_once('=').map(|(uuid, _)| uuid)
        }
        "rd.luks.uuid" => Some(value.strip_prefix("luks-").unwrap_or(value)),
        _ => None,
    }
}

/// For `Builder::check_store_grub_cfg`: the roots of a store system's
/// GENERATION that aren't MADE.
fn roots_not_made(generation: &Value, made: &MadeIds<'_>) -> Vec<String> {
    // autorewritten
    let n = generation.get_u64("number").unwrap_or(0);
    let mut missing = Vec::new();
    let arguments = generation.arr_at(&["kernel_arguments"]).iter();
    for argument in arguments.filter_map(Value::as_str) {
        if let Some(root) = crate::store::root_arg(argument).filter(|r| !made.has_root(r)) {
            missing.push(format!("generation {n} boots with root {root}, which no file system in the layout has as its UUID or label; its initrd couldn't find its root"));
        }
    }
    // Its root device (1.5.0's only word on the root: grub.cfg's
    // root= is made from it).
    let kind = generation.str_at(&["root_device", "kind"]);
    let value = generation.str_at(&["root_device", "value"]);
    if let (Some(kind), Some(value)) = (kind, value) {
        let (found, what) = match kind {
            "uuid" => (made.has_uuid(value), format!("UUID {value}")),
            "label" => (made.has_label(value), format!("the label {value}")),
            _ => (made.has_root(value), value.to_string()),
        };
        if !found {
            missing.push(format!("generation {n}'s root device is {what}, which no file system in the layout has; its initrd couldn't find its root"));
        }
    }
    missing
}

/// ITEMS, each once, where it comes first.
fn without_repeats(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

impl Builder<'_> {
    /// Solus's ESP mounted at /boot in the target, as it was when the dump
    /// was made (boot.esps' `mounted_at` /boot, `in_fstab` false), with its
    /// mount's options; fstab has no line for it.
    pub(super) fn solus_esp_mount(&mut self) -> Vec<(String, Cmd)> {
        // autorewritten
        let layout = self.layout;
        let mut esps = layout.arr(&["boot", "esps"]).iter();
        let esp = esps.find(|e| e.get_str("mounted_at") == Some("/boot"));
        let Some(src) = esp.and_then(|e| e.get_str("device")) else {
            self.problems.push("Solus: no ESP was mounted at /boot when the dump was made, so the restore has nowhere to put the kernels and the loader".into());
            return Vec::new();
        };
        let Some(dev) = self.names.dev(src) else {
            self.problems
                .push(format!("Solus: its ESP {src} (at /boot) isn't restored"));
            return Vec::new();
        };
        let mut mounts = layout.arr(&["storage", "mounts"]).iter();
        let mount = mounts.find(|m| m.get_str("target") == Some("/boot"));
        let options = mount.and_then(|m| m.get_str("options"));
        let options = options.map_or_else(|| "defaults".into(), mount_options);
        self.notes.push(format!("Solus: its ESP {src} is mounted at /boot for the restore, though fstab has no line for it (clr-boot-manager mounts it when it needs it)"));
        let at = format!("{}/boot", self.opts.target);
        let mount = Cmd::new(&["mount", "-t", "vfat", "-o", &options, &dev, &at]);
        vec![("/boot".into(), mount)]
    }

    /// Whether the source is Solus with clr-boot-manager.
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
        // autorewritten
        let shim = crate::boot::CBM_SHIM;
        let shim_path = shim.replace('/', "\\");
        let order = self.boot_order();
        let starts_shim = |e: &&Value| {
            let number = e.get_str("number");
            let file = e.get_str("file").unwrap_or_default().replace('/', "\\");
            number.is_some_and(|n| order.iter().any(|o| o == n))
                && file
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case(&shim_path)
        };
        if self.layout_entries().iter().any(starts_shim) {
            return Vec::new();
        }
        let is_shim = |f: &Value| {
            f.get_str("path")
                .is_some_and(|p| p.eq_ignore_ascii_case(shim))
        };
        let layout = self.layout;
        let mut esps = layout.arr(&["boot", "esps"]).iter();
        let esp = esps.find(|e| e.arr_at(&["contents", "files"]).iter().any(is_shim));
        let Some(part) = esp.and_then(|e| e.get_str("device")) else {
            self.problems.push(format!("Solus: no ESP in the dump holds clr-boot-manager's shim, {shim}, so there's nothing to boot"));
            return Vec::new();
        };
        let Some((disk, part)) = disk_and_part(layout, part) else {
            self.notes.push(format!(
                "Solus: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(target) = self.names.mapping.target_of(&disk.name) else {
            return Vec::new();
        };
        let (dev, number) = (format!("/dev/{target}"), part.number.to_string());
        let loader = format!("\\{shim_path}");
        let create = [
            "efibootmgr",
            "--quiet",
            "--create",
            "--disk",
            &dev,
            "--part",
            &number,
            "--label",
            crate::boot::CBM_ENTRY,
            "--loader",
            &loader,
        ];
        vec![
            efi_dedupe(&dev, part.number, &loader),
            Cmd::new(&create).why("Solus: the boot entry clr-boot-manager makes (the source's NVRAM had none for its shim)"),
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
        let esps = self.layout.arr(&["boot", "proxmox_boot", "esps"]).iter();
        esps.filter(|e| e.get_str("mode") == Some("systemd-boot"))
            .filter_map(|e| e.get_str("device"))
            .map(str::to_string)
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
        // autorewritten
        self.proxmox_release_problem();
        if via_shim {
            self.problems.push("Proxmox through shim (Secure Boot, signed GRUB on each ESP): bko-holt load doesn't support it (not tested)".into());
        }
        let uuids = self.layout.arr(&["boot", "proxmox_boot", "uuids"]).iter();
        let uuids: Vec<&str> = uuids.filter_map(Value::as_str).collect();
        if uuids.is_empty() {
            self.problems.push(format!("Proxmox: {PROXMOX_BOOT_UUIDS} lists no ESP, so proxmox-boot-tool has nothing to rebuild and the restored system wouldn't boot"));
        }
        let mut out = Vec::new();
        let mut modes: Vec<&str> = Vec::new();
        for uuid in &uuids {
            if let Some((mode, init)) = self.proxmox_init(t, uuid) {
                if !modes.contains(&mode) {
                    modes.push(mode);
                }
                out.push(init);
            }
        }
        let modes = if modes.is_empty() {
            "none".to_string()
        } else {
            modes.join(", ")
        };
        let rebuilt = out.len();
        self.notes.push(format!(
            "Proxmox: proxmox-boot-tool rebuilt {rebuilt} ESP{} ({modes}); their old content isn't in the archive",
            if rebuilt == 1 { "" } else { "s" }
        ));
        out.push(
            Cmd::new(&["chroot", t, "proxmox-boot-tool", "refresh"]).why(
                "every kernel, initrd and loader entry onto every ESP, as a kernel update does",
            ),
        );
        let list: String = uuids.iter().map(|uuid| format!("{uuid}\n")).collect();
        out.push(
            Cmd::write_file(&format!("{t}{PROXMOX_BOOT_UUIDS}"), list)
                .why("proxmox-boot-tool's list of ESPs as the source had it (init adds to it)"),
        );
        out
    }

    /// Only Proxmox VE 9 is supported.
    fn proxmox_release_problem(&mut self) {
        let Some(product) = self.layout.str_at(&["os", "product"]) else {
            self.problems.push("Proxmox: proxmox-boot-tool keeps the source's ESPs, but the dump names no Proxmox VE release (pve-manager isn't installed); bko-holt load rebuilds them on Proxmox VE 9 only".into());
            return;
        };
        let release = product.strip_prefix("Proxmox VE ");
        if release.and_then(|v| v.split('.').next()) != Some("9") {
            self.problems.push(format!("Proxmox: the source is {product}; bko-holt load rebuilds proxmox-boot-tool's ESPs on Proxmox VE 9 only"));
        }
    }

    /// `proxmox-boot-tool init` on the ESP by UUID, with the mode that the
    /// source had it in.  None, with a problem, where it can't be rebuilt.
    fn proxmox_init(&mut self, t: &str, uuid: &str) -> Option<(&'static str, Cmd)> {
        // autorewritten
        let mut esps = self.layout.arr(&["boot", "proxmox_boot", "esps"]).iter();
        let esp = esps.find(|e| e.get_str("uuid") == Some(uuid));
        let Some((esp, dev)) = esp.and_then(|e| Some((e, e.get_str("device")?))) else {
            self.problems.push(format!("Proxmox: {PROXMOX_BOOT_UUIDS} lists ESP {uuid}, which no partition on the source has; proxmox-boot-tool couldn't rebuild it"));
            return None;
        };
        if self.names.dev(dev).is_none() {
            self.problems.push(format!("Proxmox: ESP {uuid} is {dev}, which this layout doesn't make; proxmox-boot-tool couldn't rebuild it"));
            return None;
        }
        let by_uuid = format!("/dev/disk/by-uuid/{uuid}");
        let mut init = vec!["proxmox-boot-tool", "init", &by_uuid];
        let mode = match esp.get_str("mode") {
            Some("systemd-boot") => "systemd-boot",
            Some("grub-efi") => "grub-efi",
            Some("grub-bios") => "grub-bios",
            _ => {
                self.problems.push(format!("Proxmox: the dump doesn't say ESP {uuid} ({dev})'s proxmox-boot-tool mode (its files couldn't be read)"));
                return None;
            }
        };
        if mode != "systemd-boot" {
            init.push("grub");
            self.problems.push(format!("Proxmox: ESP {uuid} ({dev}) is in proxmox-boot-tool's GRUB mode ({mode}); bko-holt load supports only its systemd-boot mode (GRUB's isn't tested)"));
        }
        let why = format!(
            "ESP {uuid} ({dev}): made again by proxmox-boot-tool, in its {mode} mode as on the source"
        );
        if !self.opts.no_nvram {
            return Some((
                mode,
                Cmd::new(&[&["chroot", t], &init[..]].concat()).why(why),
            ));
        }
        // --no-nvram: bootctl install (in init) would make its boot
        // entry.  With efivarfs merely unmounted, systemd 257's bootctl
        // --graceful still fails ("Failed to create EFI Boot variable
        // entry: No such file or directory", HoltTest1 pve6-1..4), so
        // init runs over an empty tmpfs in efivarfs' place, in a mount
        // namespace of its own: its writes land there and are thrown
        // away, the machine's NVRAM untouched.  If the tmpfs can't be
        // mounted, init doesn't run (it would write the real NVRAM).
        let init: Vec<String> = init.iter().map(|word| shell_quote(word)).collect();
        let (root, init) = (shell_quote(t), init.join(" "));
        let script = format!(
            "mount -t tmpfs -o mode=0755 bko-novars {root}/sys/firmware/efi/efivars && exec chroot {root} {init}"
        );
        let step = Cmd::new(&[
            "unshare",
            "--mount",
            "--propagation",
            "private",
            "sh",
            "-c",
            &script,
        ]);
        Some((mode, step.why(format!("{why}; --no-nvram: over an empty tmpfs in place of the EFI variables, in a mount namespace of its own"))))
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
        // autorewritten
        let package = ["boot", "packages", "systemd-boot"];
        if self.layout.str_at(&["os", "id"]) != Some("chimera")
            || self.layout.str_at(&package).is_none()
        {
            return None;
        }
        Some(
            Cmd::new(&["chroot", t, "sh", "-c", GEN_SYSTEMD_BOOT])
            .why("the boot entries, for the restored kernels and root (Chimera's gen-systemd-boot, as its kernel hook runs it)")
            .warns(),
        )
    }

    /// Where the store system's ESP is mounted in the target.
    fn store_esp_dir(&self) -> String {
        let esp = ["boot", "esps", &self.grub_esp(), "mounted_at"];
        let mounted_at = self
            .layout
            .str_at(&esp)
            .filter(|at| safe_target_subpath(at));
        let mounted_at = mounted_at.unwrap_or("/boot").trim_end_matches('/');
        format!("{}{mounted_at}", self.opts.target)
    }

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
        // autorewritten
        let esp = ["boot", "esps", &self.grub_esp(), "device"];
        let esp = self.layout.str_at(&esp);
        let is_esp = |p: &Part| Some(p.name.as_str()) == esp;
        let Some(boot) = boot_partition(self.layout) else {
            return Vec::new();
        };
        let Some(at) = boot
            .grub_name()
            .filter(|_| boot.disk.parts.iter().any(is_esp))
        else {
            return Vec::new();
        };
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let dir = self.store_esp_dir();
        let mut argv = vec![
            exe,
            "grub-prefix".into(),
            at.clone(),
            format!("{dir}/{img}"),
        ];
        let fallback = self.boot_names().fallback;
        if self.esp_files_same(fallback, img) {
            argv.push(format!("{dir}/{fallback}"));
        }
        vec![Cmd::new(&argv).why(format!(
            "the restored GRUB image's prefix names /boot/grub's partition by number (it was made on the ESP's own disk): set to {}'s, ({at}); left as it is where it names that already",
            boot.part.name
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
        // autorewritten
        let want = self.layout.str_at(&["boot", "store", "core_img_part"])?;
        let boot = boot_partition(self.layout)?;
        let at = boot.grub_name()?;
        if at == want {
            return None;
        }
        Some(format!(
            "{}: the source's BIOS core.img, which bko-holt load writes back as it is (the store has no GRUB to make another), finds /boot/grub by partition number, (,{want}), and this layout makes {}'s file system {}, {at}: GRUB would stop in grub rescue. Keep it {want}; bko-holt load can't remake a Guix core.img",
            st.name, boot.mounted_at, boot.part.name
        ))
    }

    /// A store system (NixOS, Guix System) with --removable: the ESP's
    /// loader image `img` (a path on the ESP) is copied to the fallback
    /// path, EFI/BOOT/BOOTX64.EFI (BOOTAA64.EFI on ARM64), unless the
    /// restored ESP has one (bootctl install, which NixOS runs, writes it).
    /// Nothing runs in the chroot.
    pub(in crate::load) fn store_removable(&self, img: &str) -> Vec<Cmd> {
        // autorewritten
        if !self.opts.removable {
            return Vec::new();
        }
        let esp = self.store_esp_dir();
        let image = shell_quote(&format!("{esp}/{img}"));
        let dir = shell_quote(&format!("{esp}/EFI/BOOT"));
        let fallback = self.boot_names().fallback_file;
        let script = format!(
            "[ -e {dir}/{fallback} ] || {{ mkdir -p {dir} && cp {image} {dir}/{fallback}; }}"
        );
        vec![
            Cmd::new(&["sh", "-c", &script])
                .why("--removable: the ESP's loader at the fallback path too"),
        ]
    }

    /// `refind_linux.conf` (`boot.refind.linux_conf`) is kept as restored, so
    /// every root=UUID= and rd.luks.name=UUID=NAME (or rd.luks.uuid=) in it
    /// must name a filesystem or LUKS container the layout makes with that
    /// UUID; one that doesn't is a problem now, not a boot that can't find
    /// its root.
    pub(super) fn check_refind_uuids(&mut self) {
        // autorewritten
        let made = MadeIds::of(self.layout);
        let conf = ["boot", "refind", "linux_conf"];
        let path = self.layout.str_at(&[&conf[..], &["path"]].concat());
        let path = path.unwrap_or("/boot/refind_linux.conf");
        let mut missing = Vec::new();
        for line in self.layout.arr(&[&conf[..], &["lines"]].concat()) {
            let options = line.get_str("options").unwrap_or_default();
            for word in options.split_whitespace() {
                let uuid = refind_uuid(word).filter(|u| !u.is_empty());
                if let Some(uuid) = uuid.filter(|u| !made.has_uuid(u)) {
                    let option = word.split('=').next().unwrap_or(word);
                    missing.push(format!("{option}={uuid}"));
                }
            }
        }
        for what in without_repeats(missing) {
            self.problems.push(format!("rEFInd: {path} has {what}, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot"));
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
        // autorewritten
        let layout = self.layout;
        let made = MadeIds::of(layout);
        let cfg = layout.str_at(&["boot", "store", "grub_cfg", "path"]);
        let cfg = cfg.unwrap_or("/boot/grub/grub.cfg");
        let mut missing = Vec::new();
        for search in layout.arr(&["boot", "store", "grub_cfg", "searches"]) {
            let (Some(kind), Some(value)) = (search.get_str("kind"), search.get_str("value"))
            else {
                continue;
            };
            let found = match kind {
                "fs-uuid" => made.has_uuid(value),
                "label" => made.has_label(value),
                _ => true,
            };
            if !found {
                missing.push(format!("{cfg} searches --{kind} {value}, which no file system in the layout has; the restored GRUB couldn't find it"));
            }
        }
        let roots = layout.arr(&["boot", "store", "grub_cfg", "roots"]).iter();
        for root in roots.filter_map(Value::as_str) {
            if !made.has_root(root) {
                missing.push(format!("{cfg} boots with root {root}, which no file system in the layout has as its UUID or label; the restored initrd couldn't find its root"));
            }
        }
        for generation in layout.arr(&["boot", "store", "generations"]) {
            missing.extend(roots_not_made(generation, &made));
        }
        for what in without_repeats(missing) {
            self.problems.push(format!("{}: {what}", st.name));
        }
    }
}
