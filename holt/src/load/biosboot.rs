//! BIOS boot code a Linux restore doesn't write back, said as WARNING
//! notes in the plan (audit B5, option 3): nothing is refused, and no stage
//! writes anything else because of them.
//!
//! The partition stage writes a new table with sfdisk and puts back only
//! the protective MBR's active byte and disk signature; BIOS boot code comes
//! back only where a boot-stage arm installs it (GRUB for BIOS).  Each shape
//! below is found from the dump alone:
//!
//! - a UEFI source whose disk boots by BIOS too: GRUB's core in a BIOS boot
//!   partition, where the boot stage writes no BIOS GRUB to that disk
//!   (`bios_core_note`, audit cmds2-3);
//! - a BIOS source whose MBR holds generic boot code (syslinux's mbr.bin,
//!   install-mbr, a Windows MBR) that starts GRUB installed to a partition:
//!   Linux dumps don't record the MBR's 440 bytes (`partition_grub_note`,
//!   audit r2fields-8);
//! - a hybrid MBR, whose extra entries become a plain protective MBR
//!   (`hybrid_mbr_note`, audit fit-1 and cmds-4);
//! - a Puppy booted by BIOS (load/puppy.rs, `puppy_bios_note`, audit niche-2).
//!
//! dump warns of the hybrid MBR, the partition's GRUB and the BIOS-booted
//! Puppy too (report.rs, `warn_boot_code`).

use super::commands::{Builder, Cmd};
use crate::json::Value;

/// The GPT type of a BIOS boot partition (GRUB's core goes there).
pub(crate) const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";

/// The dump's `boot_code.kind` of an MBR, in words.
pub(crate) fn mbr_code_words(kind: &str) -> String {
    match kind {
        "unknown" => "unrecognised boot code".into(),
        "windows" => "a Windows MBR's boot code".into(),
        "syslinux" => "generic boot code (syslinux's MBR or the like)".into(),
        "isohybrid" => "isohybrid boot code".into(),
        k => format!("{k} boot code"),
    }
}

/// Whether TEXT names DEV (`/dev/vda`) as a whole: not as the start of a
/// longer name (`/dev/vda1`, `/dev/nvme0n1p2`).
fn names_dev(text: &str, dev: &str) -> bool {
    text.match_indices(dev).any(|(i, _)| {
        !text[i + dev.len()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    })
}

/// Whether one of CMDS writes BIOS boot code to DEV: GRUB's i386-pc target
/// (`grub-install --target=i386-pc DEV`, or `grub-bios-setup` of the
/// restored `i386-pc` images) with DEV named.
pub(crate) fn writes_bios_code(cmds: &[Cmd], dev: &str) -> bool {
    cmds.iter().any(|c| {
        let mut text = c.argv.join(" ");
        if let Some(i) = &c.stdin {
            text.push('\n');
            text.push_str(i);
        }
        (text.contains("i386-pc") || text.contains("bios-setup")) && names_dev(&text, dev)
    })
}

impl Builder<'_> {
    /// Each source disk with a BIOS boot partition that maps to a target:
    /// its name, the target's kernel name, the BIOS boot partition's name,
    /// and whether the dump's `boot_code` found GRUB's core in it.
    pub(crate) fn bios_boot_disks(&self) -> Vec<(String, String, String, bool)> {
        let mut out = Vec::new();
        for d in &self.layout.disks {
            let Some(t) = self.names.mapping.target_of(&d.name) else {
                continue;
            };
            let Some(p) = d
                .parts
                .iter()
                .find(|p| p.ptype.eq_ignore_ascii_case(BIOS_BOOT))
            else {
                continue;
            };
            let code = self.layout.device(&d.name).and_then(|v| v.get("boot_code"));
            let at = |k: &str| code.and_then(|c| c.get(k));
            let core = at("kind").and_then(Value::as_str) == Some("grub2")
                && at("grub_core_in").and_then(Value::as_str) == Some("partition")
                && at("grub_core_present").and_then(Value::as_bool) == Some(true);
            out.push((d.name.clone(), t.to_string(), p.name.clone(), core));
        }
        out
    }

    /// audit cmds2-3: a UEFI source whose disk boots by BIOS too (GRUB's
    /// core in its BIOS boot partition, as cloud images and "both
    /// firmwares" installs have), restored by a boot stage (STAGE) that
    /// writes no BIOS GRUB to that disk.  The partition stage zeroed the
    /// disk's start and the BIOS boot partition, so the restored disk boots
    /// by UEFI only.  The arms that do write it (`AnduinOS`'s, the
    /// transactional one, `TrueNAS`'s) get no note.
    pub(crate) fn bios_core_note(&mut self, stage: &[Cmd]) {
        if !self.layout.uefi() {
            return;
        }
        let tool = self.grub_tool("install");
        for (src, t, part, core) in self.bios_boot_disks() {
            let dev = format!("/dev/{t}");
            if !core || writes_bios_code(stage, &dev) {
                continue;
            }
            self.notes.push(format!(
                "WARNING: {src} boots by BIOS too (GRUB's core is in its BIOS boot partition, {part}), but this restore writes no BIOS boot code, so {dev} boots by UEFI only; to boot it by BIOS as well, install GRUB for BIOS by hand after the restore: `{tool} --target=i386-pc {dev}` in a chroot of the restored system from the rescue (with /dev, /proc and /sys bound in), or the same on the restored system once it is up, naming the disk as it does"
            ));
        }
    }

    /// audit r2fields-8: a BIOS source whose MBR holds boot code that isn't
    /// GRUB's (syslinux's mbr.bin, install-mbr, a Windows MBR: code that
    /// starts the active partition) and a partition holding GRUB's boot
    /// sector (`grub-install --force` to a partition).  Linux dumps don't
    /// record the MBR's code, so the restored disk's MBR has none.
    pub(crate) fn partition_grub_note(&mut self) {
        if self.layout.uefi() {
            return;
        }
        let bios_devs = self.grub_bios_devices();
        let tool = self.grub_tool("install");
        let layout = self.layout;
        let mut said = Vec::new();
        for d in &layout.disks {
            let Some(t) = self.names.mapping.target_of(&d.name) else {
                continue;
            };
            let kind = layout
                .device(&d.name)
                .and_then(|v| v.at(&["boot_code", "kind"]))
                .and_then(Value::as_str)
                .unwrap_or("none");
            if matches!(kind, "none" | "grub2" | "grub-legacy") {
                continue;
            }
            let Some(part) = d.parts.iter().find_map(|p| {
                layout
                    .device(&p.name)
                    .and_then(|v| v.get("boot_code"))
                    .and_then(Value::as_str)
                    .filter(|c| c.starts_with("grub"))
                    .map(|_| p.name.clone())
            }) else {
                continue;
            };
            let dev = format!("/dev/{t}");
            let to_part = bios_devs
                .iter()
                .find(|x| *x != &dev && x.starts_with(&dev))
                .map(|x| format!(" (and the boot stage's {tool} to {x} has no --force, which GRUB needs to install to a partition, so that step can fail)"))
                .unwrap_or_default();
            let generic = if layout
                .device(&d.name)
                .and_then(|v| v.at(&["partition_table", "type"]))
                .and_then(Value::as_str)
                == Some("gpt")
            {
                format!("`dd if=/usr/lib/syslinux/mbr/gptmbr.bin of={dev} bs=440 count=1`")
            } else {
                format!(
                    "`install-mbr {dev}`, or `dd if=/usr/lib/syslinux/mbr/mbr.bin of={dev} bs=440 count=1`"
                )
            };
            said.push(format!(
                "WARNING: {src}'s MBR holds {}, not GRUB's, which starts the GRUB installed in its partition {part}; Linux dumps don't record the MBR's code, so {dev}'s MBR gets none and the disk won't start by BIOS{to_part}; after the restore, put boot code in {dev}'s MBR by hand from the rescue: a generic MBR again ({generic}), or GRUB itself (`{tool} --target=i386-pc {dev}` in a chroot of the restored system)",
                mbr_code_words(kind),
                src = d.name
            ));
        }
        self.notes.extend(said);
    }

    /// audit fit-1, cmds-4: a GPT disk with a hybrid MBR.  sfdisk writes a
    /// plain protective MBR (one 0xEE entry), and the partition stage puts
    /// back only its active byte and disk signature, so the other entries
    /// are lost; what reads only the MBR (BIOS-booted Windows on GPT, Boot
    /// Camp, some boot ROMs) won't find them.
    pub(crate) fn hybrid_mbr_note(&mut self, src: &str, dev: &str) {
        let layout = self.layout;
        let Some(pm) = layout
            .device(src)
            .and_then(|v| v.at(&["partition_table", "protective_mbr"]))
        else {
            return;
        };
        if pm.get("hybrid").and_then(Value::as_bool) != Some(true) {
            return;
        }
        let parts = layout
            .disks
            .iter()
            .find(|d| d.name == src)
            .map(|d| d.parts.as_slice())
            .unwrap_or_default();
        let list: Vec<String> = pm
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| e.get("type").and_then(Value::as_str) != Some("0xee"))
            .map(|e| {
                let ty = e.get("type").and_then(Value::as_str).unwrap_or("?");
                let start = e.get("start_lba").and_then(Value::as_u64).unwrap_or(0);
                let active = if e.get("bootable").and_then(Value::as_bool) == Some(true) {
                    ", active"
                } else {
                    ""
                };
                match parts.iter().find(|p| p.start_lba == start) {
                    Some(p) => format!("partition {} (type {ty}{active})", p.number),
                    None => format!("sectors from {start} (type {ty}{active})"),
                }
            })
            .collect();
        self.notes.push(format!(
            "WARNING: {src} has a hybrid MBR: besides the GPT, its MBR lists {} for what reads only the MBR (BIOS-booted Windows, Boot Camp, some boot ROMs); bko-holt load writes a plain protective MBR, so {dev} loses those entries; if anything on this machine needs them, make the hybrid MBR again by hand after the restore, with gdisk's recovery menu (r, then h) giving the same partitions, types and active flag",
            list.join(", ")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_dev_whole_names_only() {
        assert!(names_dev(
            "grub-install --target=i386-pc /dev/vda",
            "/dev/vda"
        ));
        assert!(names_dev(
            "grub-bios-setup --directory=\"$d\" /dev/vda; x",
            "/dev/vda"
        ));
        assert!(names_dev("x '/dev/vda' y", "/dev/vda"));
        assert!(!names_dev(
            "grub-install --target=i386-pc /dev/vda1",
            "/dev/vda"
        ));
        assert!(!names_dev("/dev/nvme0n1p2", "/dev/nvme0n1"));
        assert!(names_dev("/dev/vda1 and /dev/vda", "/dev/vda"));
    }

    #[test]
    fn writes_bios_code_needs_both() {
        let c = |a: &[&str]| Cmd::new(a);
        assert!(writes_bios_code(
            &[c(&[
                "chroot",
                "/t",
                "grub-install",
                "--target=i386-pc",
                "/dev/vda"
            ])],
            "/dev/vda"
        ));
        assert!(!writes_bios_code(
            &[c(&[
                "chroot",
                "/t",
                "grub-install",
                "--target=x86_64-efi",
                "/dev/vda"
            ])],
            "/dev/vda"
        ));
        assert!(!writes_bios_code(
            &[c(&[
                "chroot",
                "/t",
                "grub-install",
                "--target=i386-pc",
                "/dev/vdb"
            ])],
            "/dev/vda"
        ));
    }
}
