//! `load` for GNOME OS 51 (docs/design/gnome-os.md, GN4).  The partition
//! stage makes the dump's GPT exact (names, types, PARTUUIDs: each `/usr`
//! slot's root hash is its two PARTUUIDs, and sysupdate finds a version by
//! its GPT name); the `/usr` slots and their verity partitions are raw
//! partitions (`crate::rawpart`), written back byte for byte by the restore
//! stage, an empty slot zeroed; the root's LUKS2 header, where there is
//! one, is the dump's kept one (commands.rs's `keep_header` arm), opened
//! with the recovery key as text.  There is no fstab: the mount stage
//! mounts the btrfs top level (GPT name `root`) at the target and the ESP
//! where the backup's tree has it (gpt-auto's `/boot`); `/usr` is never
//! mounted, the restore writes no file under it.
//!
//! The boot stage regenerates nothing: shim, systemd-boot, the UKIs (their
//! boot-counter names kept), their addons, `loader/keys`,
//! `loader/credentials` and `random-seed` come back file by file with the
//! ESP; no initramfs, no `bootctl install`, no chroot (the target has no
//! `/usr`).  It checks that every UKI's `usrhash=` (every profile's and
//! addon's) is a restored slot's root hash, read off the target's own GPT,
//! that the booted version's UKI is there and that the ESP's loaders are
//! the dump's (`gnomeos-check`); makes the UEFI entries (shim at
//! `\EFI\org.gnome.os\shimx64.efi`); writes its log; and ends as every
//! Linux boot stage does.

use super::commands::{Builder, Cmd, log_copy};
use super::shared::Mount;
use crate::json::Value;
use crate::sys::Sys;
use crate::sysupdate::gnomeos::{SHIM, SYSTEMD_BOOT, roothash};

/// What a restored GNOME OS tree has once the restore is done: the root's
/// `etc/machine-id`, on every install (GN1: 0444, in the `/etc` upper on
/// the btrfs top level), which format never makes.  Dump records whether
/// the source has it (`root.restored_marker_present`).
pub const MARKER: &str = "etc/machine-id";
/// Where the boot stage's log goes in the restored tree (the root's /var).
pub const LOG: &str = "var/log/bko-holt";
/// The one layout version 1 restores (`boot.sysupdate.gnomeos.layout`).
pub const LAYOUT_V1: &str = "gnomeos-usr-ab";
/// The UKIs' names: `gnomeos_V.efi`, `gnomeos_V+L-D.efi`.
const UKI_PREFIX: &str = "gnomeos_";
/// The root's GPT name, which gpt-auto and the initrd's repart find it by
/// (and the `VolumeName=` it is opened as).
pub const ROOT_LABEL: &str = "root";
/// GNOME OS 51's re-seal, as its docs give it for version 51 and older
/// (<https://os.gnome.org/docs/using.html>, "Re-enroll tpm2": no
/// `--tpm2-public-key-policyref`, which is systemd 262's, master's).
pub const RESEAL: [&str; 3] = [
    "run0 /usr/lib/systemd/systemd-pcrlock remove-policy",
    "run0 /usr/lib/systemd/systemd-pcrlock make-policy --location=770 --pcr=0+1+2+3+4+5+7+11+14+15",
    "run0 systemd-cryptenroll --wipe-slot=tpm2 --tpm2-device=auto /dev/disk/by-partlabel/root",
];

/// The layout's `boot.sysupdate.gnomeos`, when the source is GNOME OS.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "sysupdate", "gnomeos"])
        .filter(|g| g.as_object().is_some())
}

/// The strings of a list (what else is in it is left out).
fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// A GNOME OS UKI's version, from its file name (the boot counter left
/// out): `gnomeos_51.1-66+3-0.efi` is 51.1-66.
pub fn uki_version(name: &str) -> Option<String> {
    let file = name.rsplit('/').next().unwrap_or(name);
    let (file, _tries) = crate::sysupdate::counter(file);
    let version = file.strip_prefix(UKI_PREFIX)?.strip_suffix(".efi")?;
    (!version.is_empty()).then(|| version.to_string())
}

/// Where the ESP is in the backup's tree: the backup source of its device
/// (gpt-auto's automount, `/boot` on GN1's guests), else where the dump
/// found it mounted.
pub fn esp_at(layout: &Value) -> Option<String> {
    // autorewritten
    let esp = of(layout)?.get("esp")?;
    let dev = esp.get_str("device")?;
    layout
        .arr_at(&["storage", "backup_sources"])
        .iter()
        .find(|b| b.get_str("device") == Some(dev) && b.get_str("fstype") != Some("raw"))
        .and_then(|b| b.get_str("path"))
        .or_else(|| esp.get_str("mounted_at"))
        .filter(|at| at.starts_with('/') && at.len() > 1)
        .map(str::to_string)
}

/// The dm-verity devices the layout has over raw partitions (GNOME OS's
/// `/usr`): `(name, its slaves)`.  Load makes nothing for one: the raw
/// partitions under it come back byte for byte and the restored system
/// opens it at boot.  One over anything else isn't (its hash tree would
/// no longer match what format makes): a plan problem.
pub fn verity_devices(layout: &super::layout::Layout) -> Vec<(String, Vec<String>)> {
    layout
        .arr(&["storage", "dm_devices"])
        .iter()
        .filter(|d| d.str_at(&["dm", "target"]) == Some("verity"))
        .filter_map(|d| d.get_str("name"))
        .map(|name| (name.to_string(), layout.slaves(name)))
        .collect()
}

impl Builder<'_> {
    /// The dump's root partition (its GPT name `root`) and the device its
    /// btrfs is on: the partition, or the LUKS2 container's dm device.
    fn gnomeos_root(&self, g: &Value) -> Option<(String, String)> {
        // autorewritten
        let part = g.str_at(&["root", "device"])?.to_string();
        if g.bool_at(&["root", "encrypted"]) != Some(true) {
            return Some((part.clone(), part));
        }
        let dm = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| {
                let name = d.get_str("name").unwrap_or_default();
                d.str_at(&["dm", "target"]) == Some("crypt")
                    && self.layout.slaves(name).contains(&part)
            })
            .and_then(|d| d.get_str("name"))?;
        Some((part, dm.to_string()))
    }

    /// The mounts `btrfs_plans` plans by on GNOME OS, whose tree no fstab
    /// names: the root's top level at `/`, when DEVS are the root's btrfs.
    pub(crate) fn gnomeos_btrfs_mounts(&self, devs: &[String]) -> Vec<Mount> {
        match of(&self.layout.v).and_then(|g| self.gnomeos_root(g)) {
            Some((_, fs_dev)) if devs.iter().any(|d| self.kname(d) == fs_dev) => vec![Mount {
                target: "/".into(),
                subvol: String::new(),
            }],
            _ => Vec::new(),
        }
    }

    /// The mount stage's tree on GNOME OS: the root's btrfs top level at the
    /// target, then the ESP where the backup's tree has it.  `/usr` isn't
    /// mounted.
    pub(crate) fn gnomeos_mounts(&mut self, g: &Value) -> Vec<(String, Cmd)> {
        let mut out = Vec::new();
        for mount in [self.gnomeos_root_mount(g), self.gnomeos_esp_mount(g)] {
            match mount {
                Ok(m) => out.push(m),
                Err(problem) => self.problems.push(problem),
            }
        }
        out
    }

    /// The root's btrfs at the target (`subvol=/`, compressed as the
    /// source's was), or why it can't be mounted.
    fn gnomeos_root_mount(&self, g: &Value) -> Result<(String, Cmd), String> {
        // autorewritten
        let Some((part, fs_dev)) = self.gnomeos_root(g) else {
            let locked = if g.bool_at(&["root", "encrypted"]) == Some(true) {
                " with its LUKS2 container open"
            } else {
                ""
            };
            return Err(format!(
                "GNOME OS: the dump names no root partition (GPT name {ROOT_LABEL}){locked}"
            ));
        };
        let Some(node) = self.names.dev(&fs_dev) else {
            return Err(format!(
                "GNOME OS: the root's btrfs is on {fs_dev}, which isn't restored"
            ));
        };
        let compress = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .rfind(|m| m.get_str("target") == Some("/") && m.get_str("fstype") == Some("btrfs"))
            .and_then(|m| {
                ["options", "super_options"]
                    .into_iter()
                    .filter_map(|k| m.get_str(k))
                    .flat_map(|opts| opts.split(','))
                    .find(|o| o.starts_with("compress=") || o.starts_with("compress-force="))
            });
        let opts = compress.map_or("subvol=/".into(), |c| format!("subvol=/,{c}"));
        let t = &self.opts.target;
        let mount = Cmd::new(&["mount", "-t", "btrfs", "-o", &opts, &node, t]).why(format!(
            "GNOME OS: the root ({part}, GPT name {ROOT_LABEL}), its btrfs top level at /: the backup's tree; no fstab names it"
        ));
        Ok(("/".into(), mount))
    }

    /// The ESP where the backup's tree has it, or why it can't be mounted.
    fn gnomeos_esp_mount(&self, g: &Value) -> Result<(String, Cmd), String> {
        // autorewritten
        let (Some(dev), Some(at)) = (g.str_at(&["esp", "device"]), esp_at(&self.layout.v)) else {
            return Err("GNOME OS: the dump names no ESP in the backup's tree, and shim, systemd-boot and the UKIs are on it".into());
        };
        let Some(node) = self.names.dev(dev) else {
            return Err(format!(
                "GNOME OS: the ESP is on {dev}, which isn't restored, and shim, systemd-boot and the UKIs are on it"
            ));
        };
        let fstype = self
            .layout
            .content(dev)
            .and_then(|c| c.get_str("type"))
            .unwrap_or("vfat");
        let dir = format!("{}{at}", self.opts.target);
        let mount = Cmd::new(&["mount", "-t", fstype, "-o", "defaults", &node, &dir]).why(format!(
            "GNOME OS: the ESP ({dev}) at {at}, where gpt-auto mounted it (no fstab line): shim, systemd-boot and the UKIs"
        ));
        Ok((at, mount))
    }

    /// What version 1 doesn't restore on GNOME OS (plan problems), and what
    /// the plan should say (notes).
    fn gnomeos_problems(&mut self, g: &Value) {
        self.problems.extend(self.gnomeos_system_problems(g));
        self.problems.extend(self.gnomeos_slot_problems(g));
        self.problems.extend(self.gnomeos_root_problems(g));
        self.problems.extend(self.gnomeos_verity_problems());
        self.notes.extend(self.gnomeos_notes(g));
    }

    /// A system version 1 doesn't restore at all, or not with these options.
    fn gnomeos_system_problems(&self, g: &Value) -> Vec<String> {
        // autorewritten
        let mut out: Vec<String> = strs(g.get("refusals"))
            .iter()
            .map(|r| format!("the dump refused this system: {r}"))
            .collect();
        let layout = g.get_str("layout");
        if layout != Some(LAYOUT_V1) {
            out.push(format!(
                "GNOME OS: version 1 restores the A/B verity /usr layout ({LAYOUT_V1}) only; the dump's is {}",
                layout.unwrap_or("not one it recognised")
            ));
        }
        if g.bool_at(&["root", "restored_marker_present"]) == Some(false) {
            out.push(format!(
                "GNOME OS: the source has no {MARKER}, the file the boot stage's gate and `load status` take to mean the restore is done: a layout bko-holt hasn't seen"
            ));
        }
        if !self.layout.uefi() {
            out.push("GNOME OS with BIOS boot isn't restored: it boots UEFI only".into());
        }
        if self.opts.new_uuids {
            out.push("GNOME OS with --new-uuids isn't restored: each /usr slot's root hash is its PARTUUIDs (every UKI's usrhash= names them), sysupdate finds the slots by their GPT names, and the root's LUKS2 UUID comes from its PARTUUID".into());
        }
        out
    }

    /// Each slot's two partitions must be raw partitions of the dump: they
    /// are written back byte for byte, a non-empty one from its image.
    /// (That their disk has a target: `gnomeos_check_cmd`.)
    fn gnomeos_slot_problems(&self, g: &Value) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        let raw = crate::rawpart::of_layout(&self.layout.v);
        for slot in g.arr_at(&["slots"]) {
            let version = slot.get_str("version").unwrap_or("empty");
            let empty = slot.get_bool("empty") == Some(true);
            for kind in ["usr", "verity"] {
                let Some(dev) = slot.str_at(&[kind, "device"]) else {
                    continue;
                };
                let fault = match raw.iter().find(|(name, _, _)| name == dev) {
                    None => {
                        "isn't a raw partition in the dump, so its bytes wouldn't come back: dump again with this bko-holt"
                    }
                    Some((_, _, r)) if !empty && r.get_str("image").is_none() => {
                        "has no image in the dump: its bytes wouldn't come back"
                    }
                    Some(_) => continue,
                };
                out.push(format!(
                    "GNOME OS: the {version} slot's {kind} partition {dev} {fault}"
                ));
            }
        }
        out
    }

    /// What of the root and its tree wouldn't come back as it was: its LUKS2
    /// header, a filesystem mounted in it, a subvolume as `/`.
    fn gnomeos_root_problems(&self, g: &Value) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        let root = self.gnomeos_root(g);
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        if let Some((part, _)) = &root {
            if g.bool_at(&["root", "encrypted"]) == Some(true)
                && crate::luksheader::kept(&self.layout.v, part).is_none()
            {
                out.push(format!("GNOME OS: the dump kept no LUKS2 header of the root ({part}): a new one would have a new volume key, which neither the TPM2 token nor the recovery key opens; dump again as root with cryptsetup at hand"));
            }
        }
        // Version 1 mounts the root's top level and the ESP only: a
        // filesystem of its own anywhere else (a DPS home, an fstab line)
        // would have its files restored into the root under it, then
        // covered at boot.
        let esp = esp_at(&self.layout.v);
        for source in sources {
            let path = source.get_str("path").unwrap_or_default();
            let comes_back = source.get_str("fstype") == Some("raw")
                || path == "/"
                || Some(path) == esp.as_deref();
            if !comes_back {
                out.push(format!(
                    "GNOME OS: {path} ({}) is a filesystem of its own in the backup; version 1 mounts only the root's btrfs top level and the ESP, so its files would be restored into the root and covered at boot",
                    source.get_str("device").unwrap_or_default()
                ));
            }
        }
        // The root is restored as its top level, and gpt-auto boots the
        // default subvolume: both must be the top level on the source.
        if let Some((_, fs_dev)) = &root {
            let subvol = sources
                .iter()
                .find(|b| b.get_str("path") == Some("/"))
                .and_then(|b| b.get_str("from"))
                .filter(|from| *from != "/");
            if let Some(subvol) = subvol {
                out.push(format!("GNOME OS: the backup's / is the root's subvolume {subvol}, not its top level: version 1 restores the top level only"));
            }
            for fs in self.layout.arr(&["storage", "btrfs"]) {
                // The top level's ID is always 5.
                let default = fs.u64_at(&["default_subvolume", "id"]);
                if let Some(id) = default.filter(|id| *id != 5) {
                    if strs(fs.get("devices")).contains(fs_dev) {
                        out.push(format!("GNOME OS: the root's btrfs default subvolume is {id}, not the top level: version 1 restores the top level only"));
                    }
                }
            }
        }
        out
    }

    /// The dm-verity devices over something that isn't a raw partition.
    fn gnomeos_verity_problems(&self) -> Vec<String> {
        // autorewritten
        let raw = crate::rawpart::of_layout(&self.layout.v);
        let mut out = Vec::new();
        for (name, mut under) in verity_devices(self.layout) {
            under.retain(|dev| !raw.iter().any(|(part, _, _)| part == dev));
            if !under.is_empty() {
                out.push(format!(
                    "{name} is a dm-verity device on {}, which this layout doesn't restore byte for byte: its hash tree wouldn't match",
                    under.join(" and ")
                ));
            }
        }
        out
    }

    /// What the user should know of the restored system: how its root
    /// unlocks, what its firmware must have, how `/usr` comes back.
    fn gnomeos_notes(&self, g: &Value) -> Vec<String> {
        // autorewritten
        let mut out = Vec::new();
        if g.bool_at(&["root", "encrypted"]) != Some(true) {
            out.push("GNOME OS (unencrypted): the root is restored file for file and the /usr slots byte for byte; it boots on any UEFI machine whose Secure Boot is off or has GNOME's keys".into());
        } else if !super::luksunread::kept_unread(&self.layout.v) {
            // (A kept header nothing can read isn't written back: `luks_unread`.)
            out.extend(self.gnomeos_luks_notes(g));
        }
        if self.layout.v.bool_at(&["firmware", "secure_boot"]) == Some(true) {
            out.push("GNOME OS, Secure Boot: the ESP's loader/keys (GNOME's PK, KEK and db) come back with it. On the same machine nothing changes; on a new machine with Secure Boot on, GNOME's shim boots only once those keys are enrolled: put its firmware in setup mode and systemd-boot enrols loader/keys/auto (or turn Secure Boot off). bko-holt enrols no keys".into());
        }
        out.push("GNOME OS: /usr isn't mounted for the restore: both slots come back as raw partition images (the restore stage writes them, an empty slot zeroed), and the restored system opens the booted one by dm-verity, as before".into());
        // (bko-stick-stacks finds "no UEFI entry is made" in the plan.)
        if self.opts.no_nvram {
            out.push("GNOME OS: with --no-nvram no UEFI entry is made: the restored ESP's EFI/BOOT/BOOTX64.EFI is GNOME's shim, whose fallback makes the org.gnome.os entry at the first boot".into());
        }
        if self.opts.removable {
            out.push("GNOME OS: --removable changes nothing: the restored ESP's EFI/BOOT/BOOTX64.EFI is GNOME's shim already. Only --no-nvram leaves out the UEFI entries".into());
        }
        out
    }

    /// The notes on an encrypted root whose header comes back: what opens
    /// it here, and what at its first boot.
    fn gnomeos_luks_notes(&self, g: &Value) -> Vec<String> {
        // autorewritten
        let tokens = strs(g.at(&["root", "luks_tokens"]));
        let tokens = if tokens.is_empty() {
            String::new()
        } else {
            format!(" (its tokens: {})", tokens.join(", "))
        };
        let mut out = vec![
            format!(
                "GNOME OS: the root's LUKS2 header comes back byte for byte{tokens}: load opens it with the recovery key as text (--key-file {}=FILE: the dashed groups exactly, no newline, as `printf %s KEY > FILE` writes them). The header file the dump kept must be kept with the dump: load reads it beside the layout, or in --luks-header-dir",
                self.gnomeos_luks_name(g)
            ),
            format!(
                "GNOME OS, TPM2: the root's key is sealed in its systemd-tpm2 token, to the UKI's signed PCR 11 policy and pcrlock's policy in the TPM's NV index (its copy is the restored ESP's loader/credentials). On the same machine (the same TPM, firmware and Secure Boot keys) it unlocks unattended if every PCR in that policy predicts as before; whether it does is unconfirmed for a real machine (GN1's guest locked PCR 3 only). After an update re-sealed it since the backup, on a new TPM, or after a firmware or Secure Boot change, the first boot asks for the recovery key at the console; then re-seal as GNOME OS 51 documents it: {}. bko-holt never re-seals or re-enrols",
                RESEAL.join("; ")
            ),
        ];
        if self.opts.fitting() {
            out.push(format!(
                "GNOME OS, {}: only the root changes size; the /usr slots and their verity partitions are exact. The GPT changes with it: PCR 5 wasn't in pcrlock's policy on GN1's guest (OVMF's log: PCR 3 alone), so there the restored root unlocked as before; on a real machine that's unconfirmed, and the recovery key may be asked for once",
                self.opts.fit_flags()
            ));
        }
        out
    }

    /// The name the root's kept header opens by (`--key-file NAME=FILE`):
    /// its LUKS label, else its mapper name.
    fn gnomeos_luks_name(&self, g: &Value) -> String {
        g.str_at(&["root", "device"])
            .and_then(|part| self.layout.content(part))
            .and_then(|c| c.get_str("label"))
            .unwrap_or(ROOT_LABEL)
            .to_string()
    }

    /// The boot stage on GNOME OS (docs/design/gnome-os.md, "load on GNOME
    /// OS"): no fstab check, no chroot, no initramfs, no bootctl install.
    pub(crate) fn gnomeos_boot(&mut self, g: &Value) -> Vec<Cmd> {
        // autorewritten
        self.gnomeos_problems(g);
        let t = self.opts.target.clone();
        let what = "GNOME OS: shim, systemd-boot, the UKIs, their addons, loader/keys, loader/credentials and the random seed are restored with the ESP as they were, the /usr slots byte for byte; no initramfs, no bootctl install, no chroot";
        self.notes.push(what.into());
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored root (a file only the restore writes)"
            )),
            self.atimes_cmd(&t, "if-missing"),
            Cmd::note(what),
        ];
        for uki in g.arr_at(&["ukis"]) {
            if uki.get_bool("blessed") == Some(false) {
                self.notes.push(format!(
                    "GNOME OS: the UKI {} still counts its tries (backed up before its boot was blessed): kept so named, so the restored machine's first boot counts it down again",
                    uki.get_str("path").unwrap_or_default()
                ));
            }
        }
        out.extend(self.gnomeos_check_cmd(g));
        if self.layout.uefi() && !self.opts.no_nvram {
            let shim_entry = self
                .layout
                .arr(&["boot", "efi", "entries"])
                .iter()
                .filter_map(|e| e.get_str("file"))
                .any(|f| {
                    f.replace('\\', "/")
                        .trim_start_matches('/')
                        .eq_ignore_ascii_case(SHIM)
                });
            if !shim_entry {
                self.notes.push(format!("GNOME OS: the source's NVRAM had no entry for {SHIM}: none is made; shim's fallback (the restored EFI/BOOT/BOOTX64.EFI) makes org.gnome.os at the first boot"));
            }
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(&t, &format!("{t}/{LOG}"))
                .why("this restore's log, on the restored system (the root's /var/log)"),
        );
        out.extend(self.boot_tail(&t));
        out
    }

    /// `gnomeos-check` of the restored ESP and the target's own table, on
    /// the disk with the `/usr` slots; a problem when that has no target.
    fn gnomeos_check_cmd(&mut self, g: &Value) -> Option<Cmd> {
        // autorewritten
        let usr = g
            .arr_at(&["slots"])
            .iter()
            .find_map(|slot| slot.str_at(&["usr", "device"]));
        let disk = self
            .layout
            .disks
            .iter()
            .find(|d| d.parts.iter().any(|p| Some(p.name.as_str()) == usr));
        let Some(target) = disk.and_then(|d| self.names.mapping.target_of(&d.name)) else {
            self.problems.push(format!(
                "GNOME OS: the disk with the /usr slots ({}) has no target",
                disk.map_or("?", |d| &d.name)
            ));
            return None;
        };
        // With no ESP in the tree the plan is refused already (the mounts).
        let esp = format!("{}{}", self.opts.target, esp_at(&self.layout.v)?);
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let check = Cmd::new(&[
            exe.as_str(),
            "gnomeos-check",
            &self.opts.layout,
            &esp,
            &format!("/dev/{target}"),
        ]);
        Some(check.why("every UKI's usrhash= (each profile's and addon's) is a /usr slot's root hash, read off the restored GPT's PARTUUIDs; the booted version's UKI is there; shim, systemd-boot and the ESP's other files are the dump's").warns())
    }
}

// --- gnomeos-check -------------------------------------------------------------

/// What the check found.
#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub summary: String,
}

/// The restored GPT's entries the check reads: (number, PARTUUID, GPT
/// name, type GUID); PARTUUID and type GUID in lower case.
pub type Entries = Vec<(u32, String, String, String)>;

/// The check of a restored GNOME OS (`bko-holt gnomeos-check`): the slots'
/// PARTUUIDs, GPT names and types in ENTRIES (the target's own table) are
/// the dump's, so each slot's root hash is; each UKI on the ESP at ESP
/// (`EFI/Linux/gnomeos_*.efi`) boots, by every `usrhash=` it has (its main
/// command line, each profile's, each addon's in its `.extra.d` and in
/// `loader/addons`), a restored slot that isn't empty; the booted version
/// has its UKI; shim and systemd-boot are there; and the files the dump
/// listed on the ESP are, with their sizes (one under `EFI/` that differs
/// is an error: what `bootctl install` would write; one elsewhere, a
/// warning).  A UKI whose `usrhash=` led to no slot already on the source
/// (a half version the dump warned about) is a warning.
pub fn check(sys: &Sys, layout: &super::layout::Layout, esp: &str, entries: &Entries) -> Checked {
    // autorewritten
    let mut c = Checked::default();
    let Some(g) = of(&layout.v) else {
        c.errors
            .push("the layout isn't GNOME OS's (no boot.sysupdate.gnomeos)".into());
        return c;
    };
    let esp = Esp {
        sys,
        dir: esp.trim_end_matches('/'),
    };
    let slots = c.check_slots(layout, g, entries);
    let ukis = c.check_ukis(g, &slots, &esp);
    c.check_loaders(g, &esp);
    c.check_listed_files(layout, g, &esp);
    // One fault, one line (shim missing is also a listed file missing).
    let mut seen = std::collections::HashSet::new();
    c.errors.retain(|e| seen.insert(e.clone()));

    let in_use: Vec<&str> = slots
        .iter()
        .filter(|slot| !slot.empty)
        .map(|slot| slot.version)
        .collect();
    c.summary = format!(
        "{ukis} UKIs, each usrhash= a restored slot's root hash (slots {}{}); the booted version {}'s UKI is there",
        in_use.join(", "),
        if slots.iter().any(|slot| slot.empty) {
            "; one empty"
        } else {
            ""
        },
        booted_version(g)
    );
    c
}

/// The version the source ran; "" when the dump doesn't say.
fn booted_version(g: &Value) -> &str {
    g.get_str("booted_version").unwrap_or_default()
}

/// A `/usr` slot whose two partitions the restored table has.
struct Slot<'a> {
    version: &'a str,
    /// Its root hash, by the restored PARTUUIDs.
    roothash: String,
    empty: bool,
}

/// A `usrhash=` a UKI is started with, and what gives it ("profile 0
/// (main)", "addon loader/addons/x.addon.efi").
struct Usrhash {
    from: String,
    hash: String,
}

/// The restored ESP, mounted at DIR; paths are as the dump has them, from
/// the ESP's root.
struct Esp<'a> {
    sys: &'a Sys,
    dir: &'a str,
}

impl Esp<'_> {
    fn abs(&self, path: &str) -> String {
        format!("{}/{path}", self.dir)
    }

    fn has(&self, path: &str) -> bool {
        self.sys.is_file(&self.abs(path))
    }

    /// The file names of GNOME OS's UKIs.
    fn ukis(&self) -> Vec<String> {
        let mut names = self.sys.list(&self.abs("EFI/Linux"));
        names.retain(|n| {
            n.starts_with(UKI_PREFIX)
                && n.to_ascii_lowercase().ends_with(".efi")
                && self.has(&format!("EFI/Linux/{n}"))
        });
        names.sort();
        names
    }

    /// The `usrhash=` of each `.cmdline` of the UKI at PATH, in section
    /// order: the base's (before the first `.profile`) and each profile's
    /// (systemd-stub: a profile without one boots the base's).
    fn uki_usrhashes(&self, path: &str) -> Vec<Usrhash> {
        // autorewritten
        let Some(mut pe) = crate::zfsbootmenu::Pe::open(self.sys, &self.abs(path)) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut from = "its command line".to_string();
        let mut profiles = 0;
        for section in pe.sections.clone() {
            match section.name.as_str() {
                ".profile" => {
                    let text = pe.text(&section).unwrap_or_default();
                    from = format!("profile {profiles} ({})", profile_title(&text));
                    profiles += 1;
                }
                ".cmdline" => {
                    let cmdline = pe.text(&section).unwrap_or_default();
                    if let Some(hash) = crate::sysupdate::cmdline_arg(&cmdline, "usrhash") {
                        let from = from.clone();
                        found.push(Usrhash { from, hash });
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// The `usrhash=` of each addon in the directory at PATH.
    fn addon_usrhashes(&self, path: &str) -> Vec<Usrhash> {
        // autorewritten
        self.sys
            .list(&self.abs(path))
            .iter()
            .filter(|name| name.to_ascii_lowercase().ends_with(".addon.efi"))
            .filter_map(|name| {
                let addon = format!("{path}/{name}");
                let cmdline =
                    crate::sysupdate::read_addon(self.sys, &self.abs(&addon), &addon)?.cmdline?;
                Some(Usrhash {
                    from: format!("addon {addon}"),
                    hash: crate::sysupdate::cmdline_arg(&cmdline, "usrhash")?,
                })
            })
            .collect()
    }
}

/// A profile's name in the boot menu: its `.profile` text's TITLE or ID,
/// whichever comes first.
fn profile_title(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("TITLE=").or_else(|| l.strip_prefix("ID=")))
        .unwrap_or("")
        .trim_matches('"')
}

/// The `usrhash=`es that led to no slot already on the source (a half
/// version, kept as is), each with its UKI's path.
fn half_versions(g: &Value) -> Vec<(&str, String)> {
    // autorewritten
    let mut halves = Vec::new();
    for uki in g.arr_at(&["ukis"]) {
        let path = uki.get_str("path").unwrap_or_default();
        // `slots` has, for each hash, the version of the slot it led to.
        for (hash, slot) in strs(uki.get("usrhashes"))
            .into_iter()
            .zip(uki.arr_at(&["slots"]))
        {
            if slot.as_str().is_none() {
                halves.push((path, hash));
            }
        }
    }
    halves
}

impl Checked {
    /// The restored slots, their partitions and root hashes compared with
    /// the dump's.  One that lacks a partition is left out: no UKI can boot
    /// it.
    fn check_slots<'a>(
        &mut self,
        layout: &super::layout::Layout,
        g: &'a Value,
        entries: &Entries,
    ) -> Vec<Slot<'a>> {
        // autorewritten
        let mut slots = Vec::new();
        for slot in g.arr_at(&["slots"]) {
            let version = slot.get_str("version").unwrap_or("empty");
            let usr = self.check_partition(layout, slot, version, "usr", entries);
            let verity = self.check_partition(layout, slot, version, "verity", entries);
            let (Some(usr), Some(verity)) = (usr, verity) else {
                continue;
            };
            let made = roothash(usr, verity);
            if let Some(dumped) = slot
                .get_str("roothash")
                .filter(|d| !d.eq_ignore_ascii_case(&made))
            {
                self.errors.push(format!(
                    "the {version} slot's restored PARTUUIDs make root hash {made}, the dump's was {dumped}"
                ));
            }
            slots.push(Slot {
                version,
                roothash: made,
                empty: slot.get_bool("empty") == Some(true),
            });
        }
        slots
    }

    /// The partition of KIND (`usr`, `verity`) of SLOT, whose version is
    /// VERSION: its PARTUUID, GPT name and type in ENTRIES are the dump's.
    /// Its restored PARTUUID, right or wrong; None when it isn't there.
    fn check_partition<'e>(
        &mut self,
        layout: &super::layout::Layout,
        slot: &Value,
        version: &str,
        kind: &str,
        entries: &'e Entries,
    ) -> Option<&'e str> {
        // autorewritten
        let Some(dev) = slot.str_at(&[kind, "device"]) else {
            self.errors
                .push(format!("the dump's {version} slot has no {kind} partition"));
            return None;
        };
        let mut dumped_parts = layout.disks.iter().flat_map(|d| &d.parts);
        let Some(dumped) = dumped_parts.find(|p| p.name == dev) else {
            self.errors.push(format!(
                "{dev} ({version}'s {kind}) isn't on the dump's disks"
            ));
            return None;
        };
        let n = dumped.number;
        let Some((_, uuid, name, type_guid)) = entries.iter().find(|e| e.0 == n) else {
            self.errors.push(format!(
                "the restored table has no partition {n} ({dev}, {version}'s {kind})"
            ));
            return None;
        };
        let dumped_uuid = dumped
            .uuid
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if *uuid != dumped_uuid {
            self.errors.push(format!(
                "partition {n} ({version}'s {kind}) has PARTUUID {uuid}, the dump's was {dumped_uuid}"
            ));
        }
        if let Some(label) = dumped.label.as_ref().filter(|l| *l != name) {
            self.errors.push(format!("partition {n} ({version}'s {kind}) is named {name:?}, the dump's was {label:?}: sysupdate finds a version by its GPT name"));
        }
        if *type_guid != dumped.ptype.to_ascii_lowercase() {
            self.errors.push(format!(
                "partition {n} ({version}'s {kind}) has type {type_guid}, the dump's was {}",
                dumped.ptype
            ));
        }
        Some(uuid)
    }

    /// Each UKI boots a restored slot by every `usrhash=` it has; the booted
    /// version has its UKI, which boots its slot.  How many UKIs there are.
    fn check_ukis(&mut self, g: &Value, slots: &[Slot<'_>], esp: &Esp<'_>) -> usize {
        // autorewritten
        let booted = booted_version(g);
        let halves = half_versions(g);
        let global = esp.addon_usrhashes("loader/addons");
        let ukis = esp.ukis();
        let mut booted_uki = false;
        for name in &ukis {
            let uki = format!("EFI/Linux/{name}");
            let version = uki_version(name).unwrap_or_default();
            let (bare, _) = crate::sysupdate::counter(name);
            let mut own = esp.uki_usrhashes(&uki);
            own.extend(esp.addon_usrhashes(&format!("EFI/Linux/{bare}.extra.d")));
            if own.is_empty() && global.is_empty() {
                self.errors.push(format!(
                    "{uki} has no usrhash=: the /usr it boots can't be told"
                ));
                continue;
            }
            let mut boots_booted = false;
            for usrhash in own.iter().chain(&global) {
                let boots = self.check_usrhash(&uki, &version, usrhash, slots, &halves);
                boots_booted |= boots == Some(booted);
            }
            if version == booted {
                booted_uki = true;
                if !boots_booted {
                    self.errors.push(format!(
                        "{uki}, the booted version's UKI, doesn't boot the booted version's slot"
                    ));
                }
            }
        }
        if ukis.is_empty() {
            self.errors
                .push("the restored ESP has no EFI/Linux/gnomeos_*.efi".into());
        } else if !booted.is_empty() && !booted_uki {
            self.errors.push(format!(
                "the booted version {booted} has no UKI on the restored ESP"
            ));
        }
        ukis.len()
    }

    /// One `usrhash=` of the UKI at UKI, of version VERSION: it is the root
    /// hash of a slot that isn't empty.  The version of the slot it boots.
    fn check_usrhash<'a>(
        &mut self,
        uki: &str,
        version: &str,
        Usrhash { from, hash }: &Usrhash,
        slots: &[Slot<'a>],
        halves: &[(&str, String)],
    ) -> Option<&'a str> {
        // autorewritten
        let same = |h: &str| h.eq_ignore_ascii_case(hash);
        if let Some(slot) = slots.iter().find(|slot| same(&slot.roothash)) {
            let v = slot.version;
            if slot.empty {
                self.errors.push(format!(
                    "{uki}: {from}'s usrhash={hash} is the {v} slot, which is empty"
                ));
                return None;
            }
            if v != version {
                self.warnings.push(format!(
                    "{uki} (version {version}): {from} boots the slot of version {v}"
                ));
            }
            return Some(v);
        }
        if halves.iter().any(|(path, half)| *path == uki && same(half)) {
            self.warnings.push(format!(
                "{uki}: {from}'s usrhash={hash} is no slot's, as on the source (a half version, kept as is): it boots nothing"
            ));
        } else if from.starts_with("addon loader/addons/") {
            // The dump doesn't list loader/addons' addons: one that leads
            // nowhere came so from the source (the slots' hashes are checked
            // against the dump's in `check_slots`).
            self.warnings.push(format!(
                "{uki}: {from}'s usrhash={hash} is no slot's (an addon for every UKI, restored as the source had it): it boots nothing"
            ));
        } else {
            self.errors.push(format!(
                "{uki}: {from}'s usrhash={hash} is no restored slot's root hash: it would boot no /usr"
            ));
        }
        None
    }

    /// shim and systemd-boot are there, where the source had them.
    fn check_loaders(&mut self, g: &Value, esp: &Esp<'_>) {
        let had_shim = g.str_at(&["esp", "shim"]).is_some();
        let had_systemd_boot = g.bool_at(&["esp", "systemd_boot"]) == Some(true);
        for (had, loader) in [(had_shim, SHIM), (had_systemd_boot, SYSTEMD_BOOT)] {
            if had && !esp.has(loader) {
                self.errors
                    .push(format!("{loader} isn't on the restored ESP"));
            }
        }
    }

    /// The dump's list of the ESP's files: each one back, its size the same.
    fn check_listed_files(&mut self, layout: &super::layout::Layout, g: &Value, esp: &Esp<'_>) {
        // autorewritten
        let dev = g.str_at(&["esp", "device"]);
        let listed = layout
            .arr(&["boot", "esps"])
            .iter()
            .filter(|e| e.get_str("device") == dev)
            .flat_map(|e| e.arr_at(&["contents", "files"]));
        for file in listed {
            let (Some(path), Some(size)) = (file.get_str("path"), file.get_u64("size")) else {
                continue;
            };
            // A UKI, perhaps renamed by its boot counter, is checked by
            // version (`check_ukis`).
            if path.starts_with("EFI/Linux/") && uki_version(path).is_some() {
                continue;
            }
            let fault = match esp.sys.file_size(&esp.abs(path)) {
                Some(n) if n == size => continue,
                Some(n) => format!("{path} is {n} bytes, the dump's {size}"),
                None => format!("{path} isn't on the restored ESP"),
            };
            if path.starts_with("EFI/") {
                self.errors.push(fault);
            } else {
                self.warnings.push(fault);
            }
        }
    }
}

/// `bko-holt gnomeos-check LAYOUT ESP DEVICE` (not in the usage: run by
/// load's boot stage on GNOME OS): `check` of the ESP mounted at ESP and the
/// GPT on DEVICE, the restored disk with the `/usr` slots.  It writes
/// nothing.  Exit 0 when everything matches (its warnings on standard
/// error), 1 on a mismatch, 2 on bad usage, 3 when it couldn't check (the
/// layout, the device or its GPT unreadable).
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let [layout, esp, dev] = args else {
        eprintln!("usage: bko-holt gnomeos-check LAYOUT ESP DEVICE");
        return 2;
    };
    let checked = match check_device(layout, esp, dev) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bko-holt gnomeos-check: {e}");
            return 3;
        }
    };
    for w in &checked.warnings {
        eprintln!("gnomeos: warning: {w}");
    }
    if checked.errors.is_empty() {
        println!("gnomeos: {}", checked.summary);
        return 0;
    }
    for e in &checked.errors {
        eprintln!("gnomeos: {e}");
    }
    eprintln!(
        "gnomeos: {} mismatches between the dump, the restored GPT and the restored ESP",
        checked.errors.len()
    );
    1
}

/// `check` of the files LAYOUT and DEV; why it couldn't, where it couldn't.
fn check_device(layout: &str, esp: &str, dev: &str) -> Result<Checked, String> {
    // autorewritten
    use std::path::Path;
    let text = crate::bytes::read_to_string_bounded(Path::new(layout), crate::LAYOUT_MAX)
        .map_err(|e| format!("{layout}: {e}"))?;
    let dump = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
    let l = super::layout::Layout::from_json(dump).map_err(|e| format!("{layout}: {e}"))?;
    // The target has the sectors of the source disk with the slots.
    let sector_size = of(&l.v)
        .and_then(|g| g.str_at(&["slots", "0", "usr", "device"]))
        .and_then(|usr| {
            l.disks
                .iter()
                .find(|d| d.parts.iter().any(|p| p.name == usr))
        })
        .map_or(512, |d| d.sector_size.max(512));
    let src = crate::bytes::FileSource::open(Path::new(dev)).map_err(|e| format!("{dev}: {e}"))?;
    let gpt = crate::parttable::read_gpt(&src, sector_size)
        .ok_or_else(|| format!("{dev}: no GPT read ({sector_size}-byte sectors)"))?;
    Ok(check(&Sys::host(), &l, esp, &entries_of(&gpt)))
}

/// The GPT's entries as the check reads them.
pub fn entries_of(gpt: &crate::parttable::Gpt) -> Entries {
    // autorewritten
    gpt.parts
        .iter()
        .map(|p| {
            (
                p.number,
                p.uuid.to_ascii_lowercase(),
                p.name.clone(),
                p.type_guid.to_ascii_lowercase(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
