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

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn objs(v: Option<&Value>) -> Vec<&Value> {
    v.and_then(Value::as_array).into_iter().flatten().collect()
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
        if self.opts.no_nvram || self.opts.removable {
            out.push("GNOME OS: with --no-nvram or --removable no UEFI entry is made: the restored ESP's EFI/BOOT/BOOTX64.EFI is GNOME's shim, whose fallback makes the org.gnome.os entry at the first boot".into());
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
/// name, type GUID), lower case.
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
#[allow(clippy::too_many_lines)]
pub fn check(sys: &Sys, layout: &super::layout::Layout, esp: &str, entries: &Entries) -> Checked {
    let mut c = Checked::default();
    let Some(g) = of(&layout.v) else {
        c.errors
            .push("the layout isn't GNOME OS's (no boot.sysupdate.gnomeos)".into());
        return c;
    };
    let part_no = |dev: &str| {
        layout
            .disks
            .iter()
            .flat_map(|d| d.parts.iter())
            .find(|p| p.name == dev)
    };
    // The restored slots: (version, root hash, empty).
    let mut slots: Vec<(String, String, bool)> = Vec::new();
    for sl in objs(g.get("slots")) {
        let v = s(sl, "version").unwrap_or_else(|| "empty".into());
        let empty = sl.get("empty") == Some(&Value::Bool(true));
        let mut uuids = Vec::new();
        for k in ["usr", "verity"] {
            let Some(dev) = sl.at(&[k, "device"]).and_then(Value::as_str) else {
                c.errors
                    .push(format!("the dump's {v} slot has no {k} partition"));
                continue;
            };
            let Some(p) = part_no(dev) else {
                c.errors
                    .push(format!("{dev} ({v}'s {k}) isn't on the dump's disks"));
                continue;
            };
            let Some((_, uuid, name, ty)) = entries.iter().find(|e| e.0 == p.number) else {
                c.errors.push(format!(
                    "the restored table has no partition {} ({dev}, {v}'s {k})",
                    p.number
                ));
                continue;
            };
            let want = |x: &Option<String>| x.as_deref().unwrap_or("").to_ascii_lowercase();
            if *uuid != want(&p.uuid) {
                c.errors.push(format!(
                    "partition {} ({v}'s {k}) has PARTUUID {uuid}, the dump's was {}",
                    p.number,
                    want(&p.uuid)
                ));
            }
            if p.label.as_deref().is_some_and(|l| l != name) {
                c.errors.push(format!("partition {} ({v}'s {k}) is named {name:?}, the dump's was {:?}: sysupdate finds a version by its GPT name", p.number, p.label.as_deref().unwrap_or("")));
            }
            if *ty != p.ptype.to_ascii_lowercase() {
                c.errors.push(format!(
                    "partition {} ({v}'s {k}) has type {ty}, the dump's was {}",
                    p.number, p.ptype
                ));
            }
            uuids.push(uuid.clone());
        }
        if let [u, x] = uuids.as_slice() {
            let h = roothash(u, x);
            if let Some(d) = s(sl, "roothash").filter(|d| !d.eq_ignore_ascii_case(&h)) {
                c.errors.push(format!(
                    "the {v} slot's restored PARTUUIDs make root hash {h}, the dump's was {d}"
                ));
            }
            slots.push((v, h, empty));
        }
    }
    let slot_of = |h: &str| slots.iter().find(|x| x.1.eq_ignore_ascii_case(h));
    // The dump's own view of each UKI: the usrhashes that led to no slot
    // there (a half version, kept as is).
    let dump_halves: Vec<(String, String)> = objs(g.get("ukis"))
        .iter()
        .flat_map(|u| {
            let p = s(u, "path").unwrap_or_default();
            let hs = strs(u.get("usrhashes"));
            let to: Vec<Option<String>> = u
                .get("slots")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            hs.into_iter()
                .zip(to)
                .filter(|(_, t)| t.is_none())
                .map(move |(h, _)| (p.clone(), h))
                .collect::<Vec<_>>()
        })
        .collect();
    let esp = esp.trim_end_matches('/');
    let global: Vec<crate::sysupdate::Addon> = sys
        .list(&format!("{esp}/loader/addons"))
        .into_iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".addon.efi"))
        .filter_map(|f| {
            crate::sysupdate::read_addon(
                sys,
                &format!("{esp}/loader/addons/{f}"),
                &format!("loader/addons/{f}"),
            )
        })
        .collect();
    let booted = s(g, "booted_version").unwrap_or_default();
    let mut nuki = 0;
    let mut booted_uki = false;
    let mut names: Vec<String> = sys.list(&format!("{esp}/EFI/Linux"));
    names.sort();
    for n in names
        .iter()
        .filter(|n| n.starts_with(UKI_PREFIX) && n.to_ascii_lowercase().ends_with(".efi"))
    {
        let rel = format!("EFI/Linux/{n}");
        let abs = format!("{esp}/{rel}");
        if !sys.is_file(&abs) {
            continue;
        }
        nuki += 1;
        let ver = uki_version(n).unwrap_or_default();
        // (where, its usrhash or None): each `.cmdline` in section order,
        // the base's (before the first `.profile`) and each profile's
        // (systemd-stub: a profile without one boots the base's).
        let mut hs: Vec<(String, Option<String>)> = Vec::new();
        if let Some(mut pe) = crate::zfsbootmenu::Pe::open(sys, &abs) {
            let mut at = "its command line".to_string();
            let mut nprof = 0;
            for sec in pe.sections.clone() {
                match sec.name.as_str() {
                    ".profile" => {
                        let p = pe.text(&sec).unwrap_or_default();
                        let title = p
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("TITLE=").or_else(|| l.strip_prefix("ID="))
                            })
                            .unwrap_or("")
                            .trim_matches('"')
                            .to_string();
                        at = format!("profile {nprof} ({title})");
                        nprof += 1;
                    }
                    ".cmdline" => {
                        let cl = pe.text(&sec).unwrap_or_default();
                        hs.push((at.clone(), crate::sysupdate::cmdline_arg(&cl, "usrhash")));
                    }
                    _ => {}
                }
            }
        }
        let bare = crate::sysupdate::counter(n).0;
        let xd = format!("EFI/Linux/{bare}.extra.d");
        let mut addons: Vec<crate::sysupdate::Addon> = sys
            .list(&format!("{esp}/{xd}"))
            .into_iter()
            .filter(|f| f.to_ascii_lowercase().ends_with(".addon.efi"))
            .filter_map(|f| {
                crate::sysupdate::read_addon(sys, &format!("{esp}/{xd}/{f}"), &format!("{xd}/{f}"))
            })
            .collect();
        addons.extend(global.iter().cloned());
        for a in &addons {
            if let Some(h) = a
                .cmdline
                .as_deref()
                .and_then(|cl| crate::sysupdate::cmdline_arg(cl, "usrhash"))
            {
                hs.push((format!("addon {}", a.path), Some(h)));
            }
        }
        if !hs.iter().any(|(_, h)| h.is_some()) {
            c.errors.push(format!(
                "{rel} has no usrhash=: the /usr it boots can't be told"
            ));
            continue;
        }
        let mut leads_booted = false;
        for (wh, h) in &hs {
            let Some(h) = h else { continue };
            match slot_of(h) {
                Some((v, _, true)) => c.errors.push(format!("{rel}: {wh}'s usrhash={h} is the {v} slot, which is empty")),
                Some((v, _, false)) => {
                    if *v == booted {
                        leads_booted = true;
                    }
                    if *v != ver {
                        c.warnings.push(format!("{rel} (version {ver}): {wh} boots the slot of version {v}"));
                    }
                }
                None if dump_halves.iter().any(|(p, x)| *p == rel && x.eq_ignore_ascii_case(h)) => {
                    c.warnings.push(format!("{rel}: {wh}'s usrhash={h} is no slot's, as on the source (a half version, kept as is): it boots nothing"));
                }
                // The dump doesn't list loader/addons' addons: one that
                // leads nowhere came so from the source (the slots' hashes
                // are checked against the dump's above).
                None if wh.starts_with("addon loader/addons/") => {
                    c.warnings.push(format!("{rel}: {wh}'s usrhash={h} is no slot's (an addon for every UKI, restored as the source had it): it boots nothing"));
                }
                None => c.errors.push(format!("{rel}: {wh}'s usrhash={h} is no restored slot's root hash: it would boot no /usr")),
            }
        }
        if ver == booted {
            booted_uki = true;
            if !leads_booted {
                c.errors.push(format!(
                    "{rel}, the booted version's UKI, doesn't boot the booted version's slot"
                ));
            }
        }
    }
    if nuki == 0 {
        c.errors
            .push("the restored ESP has no EFI/Linux/gnomeos_*.efi".into());
    } else if !booted.is_empty() && !booted_uki {
        c.errors.push(format!(
            "the booted version {booted} has no UKI on the restored ESP"
        ));
    }
    if g.at(&["esp", "shim"]).and_then(Value::as_str).is_some()
        && !sys.is_file(&format!("{esp}/{SHIM}"))
    {
        c.errors.push(format!("{SHIM} isn't on the restored ESP"));
    }
    if g.at(&["esp", "systemd_boot"]) == Some(&Value::Bool(true))
        && !sys.is_file(&format!("{esp}/{SYSTEMD_BOOT}"))
    {
        c.errors
            .push(format!("{SYSTEMD_BOOT} isn't on the restored ESP"));
    }
    // The dump's list of the ESP's files: each one back, its size the same.
    let dev = g.at(&["esp", "device"]).and_then(Value::as_str);
    let listed: Vec<&Value> = layout
        .arr(&["boot", "esps"])
        .iter()
        .filter(|e| e.get("device").and_then(Value::as_str) == dev)
        .flat_map(|e| objs(e.at(&["contents", "files"])))
        .collect();
    for f in listed {
        let (Some(p), Some(size)) = (s(f, "path"), f.get("size").and_then(Value::as_u64)) else {
            continue;
        };
        // A UKI renamed by its boot counter is checked above, by version.
        if p.starts_with("EFI/Linux/") && uki_version(&p).is_some() {
            continue;
        }
        let have = sys.file_size(&format!("{esp}/{p}"));
        let what = match have {
            None => format!("{p} isn't on the restored ESP"),
            Some(n) if n != size => format!("{p} is {n} bytes, the dump's {size}"),
            Some(_) => continue,
        };
        if p.starts_with("EFI/") {
            c.errors.push(what);
        } else {
            c.warnings.push(what);
        }
    }
    // One fault, one line (shim missing is also a listed file missing).
    let mut seen = Vec::new();
    c.errors.retain(|e| {
        let new = !seen.contains(e);
        seen.push(e.clone());
        new
    });
    let list = |want_empty: bool| {
        slots
            .iter()
            .filter(|x| x.2 == want_empty)
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    c.summary = format!(
        "{nuki} UKIs, each usrhash= a restored slot's root hash (slots {}{}); the booted version {booted}'s UKI is there",
        list(false),
        if slots.iter().any(|x| x.2) {
            "; one empty"
        } else {
            ""
        }
    );
    c
}

/// `bko-holt gnomeos-check LAYOUT ESP DEVICE` (not in the usage: run by
/// load's boot stage on GNOME OS): `check` of the ESP mounted at ESP and the
/// GPT on DEVICE, the restored disk with the `/usr` slots.  It writes
/// nothing.  Exit 0 when everything matches (its warnings on standard
/// error), 1 on a mismatch, 2 on bad usage, 3 when it couldn't check (the
/// layout, the device or its GPT unreadable).
pub fn main(args: &[String]) -> u8 {
    let [layout, esp, dev] = args else {
        eprintln!("usage: bko-holt gnomeos-check LAYOUT ESP DEVICE");
        return 2;
    };
    let run = || -> Result<Checked, String> {
        let text =
            crate::bytes::read_to_string_bounded(std::path::Path::new(layout), crate::LAYOUT_MAX)
                .map_err(|e| format!("{layout}: {e}"))?;
        let v = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
        let l = super::layout::Layout::from_json(v).map_err(|e| format!("{layout}: {e}"))?;
        let ss = of(&l.v)
            .and_then(|g| {
                g.at(&["slots", "0", "usr", "device"])
                    .and_then(Value::as_str)
            })
            .and_then(|p| l.disks.iter().find(|d| d.parts.iter().any(|x| x.name == p)))
            .map_or(512, |d| d.sector_size.max(512));
        let src = crate::bytes::FileSource::open(std::path::Path::new(dev))
            .map_err(|e| format!("{dev}: {e}"))?;
        let gpt = crate::parttable::read_gpt(&src, ss)
            .ok_or_else(|| format!("{dev}: no GPT read ({ss}-byte sectors)"))?;
        Ok(check(&Sys::host(), &l, esp, &entries_of(&gpt)))
    };
    match run() {
        Ok(c) => {
            for w in &c.warnings {
                eprintln!("gnomeos: warning: {w}");
            }
            if c.errors.is_empty() {
                println!("gnomeos: {}", c.summary);
                0
            } else {
                for e in &c.errors {
                    eprintln!("gnomeos: {e}");
                }
                eprintln!(
                    "gnomeos: {} mismatches between the dump, the restored GPT and the restored ESP",
                    c.errors.len()
                );
                1
            }
        }
        Err(e) => {
            eprintln!("bko-holt gnomeos-check: {e}");
            3
        }
    }
}

/// The GPT's entries as the check reads them.
pub fn entries_of(gpt: &crate::parttable::Gpt) -> Entries {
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
