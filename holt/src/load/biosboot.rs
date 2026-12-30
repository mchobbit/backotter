//! BIOS boot code that a restore of a Linux system doesn't write back, told
//! of in WARNING notes in the plan (audit B5, option 3).  They are only
//! notes: nothing is refused for them, and no stage writes anything else
//! because of them.  Also here: a hybrid MBR's entries, which the partition
//! stage does write back (`hybrid_mbr`, audit fit-1, cmds-4).
//!
//! The partition stage writes a new table with sfdisk.  Then it puts back
//! the protective MBR's entries (a hybrid MBR's too), its active byte and
//! its disk signature, but not its boot code.  BIOS boot code comes back
//! only where an arm of the boot stage installs it (GRUB for BIOS).  Each
//! case below is found from the dump alone:
//!
//! - a UEFI source whose disk boots by BIOS too: GRUB's core is in a BIOS
//!   boot partition, and the boot stage writes no BIOS GRUB to that disk
//!   (`bios_core_note`, audit cmds2-3);
//! - a BIOS source whose MBR holds generic boot code (syslinux's mbr.bin,
//!   install-mbr, a Windows MBR), which starts a GRUB installed to a
//!   partition: Linux dumps don't record the MBR's 440 bytes of code
//!   (`partition_grub_note`, audit r2fields-8);
//! - a hybrid MBR's entries that the partition stage can't write back, such
//!   as a logical or extended one (`hybrid_mbr`, audit fit-1 and cmds-4,
//!   which writes the others);
//! - a Puppy booted by BIOS (load/puppy.rs, `puppy_bios_note`, audit niche-2).
//!
//! dump itself warns of the partition's GRUB, a hybrid MBR's logical and
//! extended entries and the BIOS-booted Puppy too (report.rs,
//! `warn_boot_code`).

use super::commands::{Builder, Cmd};
use crate::json::Value;

/// The GPT type of a BIOS boot partition (GRUB's core goes there).
pub(crate) const BIOS_BOOT: &str = crate::parttable::BIOS_BOOT;

/// The dump's `boot_code.kind` of an MBR, in words.
pub(crate) fn mbr_code_words(kind: &str) -> String {
    match kind {
        "unknown" => "unrecognised boot code".into(),
        "windows" => "a Windows MBR's boot code".into(),
        "syslinux" => "generic boot code (syslinux's MBR or the like)".into(),
        // "isohybrid", say.
        other => format!("{other} boot code"),
    }
}

/// Whether TEXT names the disk DEV (`/dev/vda`) itself, not only something
/// whose longer name starts the same (`/dev/vda1`, `/dev/nvme0n1p2`).
fn names_dev(text: &str, dev: &str) -> bool {
    text.match_indices(dev)
        .any(|(at, _)| !text[at + dev.len()..].starts_with(char::is_alphanumeric))
}

/// Whether one of CMDS writes BIOS boot code to the disk DEV: its arguments
/// or its stdin name DEV, and GRUB's i386-pc target (`grub-install
/// --target=i386-pc DEV`) or the program that writes the restored `i386-pc`
/// images (`grub-bios-setup`).
pub(crate) fn writes_bios_code(cmds: &[Cmd], dev: &str) -> bool {
    cmds.iter().any(|c| {
        let mut text = c.argv.join(" ");
        if let Some(input) = &c.stdin {
            text.push('\n');
            text.push_str(input);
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
            // DECISION(bios-boot-code-only-noted): boot code in an MBR that the dump doesn't record
            // is only warned of. Alternative: refuse, or record it and write it back.
            // Default, not asked.
            said.push(format!(
                "WARNING: {src}'s MBR holds {}, not GRUB's, which starts the GRUB installed in its partition {part}; Linux dumps don't record the MBR's code, so {dev}'s MBR gets none and the disk won't start by BIOS{to_part}; after the restore, put boot code in {dev}'s MBR by hand from the rescue: a generic MBR again ({generic}), or GRUB itself (`{tool} --target=i386-pc {dev}` in a chroot of the restored system)",
                mbr_code_words(kind),
                src = d.name
            ));
        }
        self.notes.extend(said);
    }

    /// audit fit-1, cmds-4: a GPT disk with a hybrid MBR (entries beside
    /// the 0xEE one, for what reads only the MBR: BIOS-booted Windows on
    /// GPT, Boot Camp, some boot ROMs), or a protective MBR whose 0xEE entry
    /// isn't in the first slot.  sfdisk writes a plain protective MBR (one
    /// 0xEE entry, in slot 1), so the partition stage writes the source's
    /// four entries over it, after sfdisk: each in its slot, with its type,
    /// active flag, start, length and CHS bytes
    /// (`writetable::pmbr_area`); the MBR's boot code and disk signature
    /// are left as before.  None for a plain protective MBR, whose active
    /// byte the stage puts back itself.  What it can't write (a logical or
    /// extended entry, whose EBRs it doesn't make) gets a WARNING.
    pub(crate) fn hybrid_mbr(&mut self, src: &str, dev: &str) -> Option<Cmd> {
        let layout = self.layout;
        let pm = layout
            .device(src)
            .and_then(|v| v.at(&["partition_table", "protective_mbr"]))?;
        let entries = pm.get("entries").and_then(Value::as_array)?;
        let ty = |e: &Value| e.get("type").and_then(Value::as_str).map(str::to_string);
        let plain = match entries.as_slice() {
            [e] => {
                ty(e).as_deref() == Some("0xee") && e.get_u64_lenient("number").unwrap_or(1) == 1
            }
            _ => false,
        };
        if plain || entries.is_empty() {
            return None;
        }
        let d = layout.disks.iter().find(|d| d.name == src)?;
        let ss = d.sector_size.max(1);
        let src_total = d.size_bytes / ss;
        // On a bigger target (or one --fit-largest sized the table to), an
        // 0xEE entry that reached the source's end reaches the target's.
        let total = if self.names.mapping.bigger.iter().any(|b| b == src) {
            self.names
                .mapping
                .target_bytes
                .iter()
                .find(|(s, _)| s == src)
                .map_or(src_total, |(_, b)| b / ss)
        } else {
            src_total
        };
        let area = super::writetable::pmbr_area(entries, src_total, total);
        let parts = d.parts.as_slice();
        let words: Vec<String> = area
            .bytes
            .chunks_exact(16)
            .enumerate()
            .filter(|(_, e)| e[4] != 0)
            .map(|(i, e)| {
                let le = |b: &[u8]| b.iter().rev().fold(0u64, |a, x| (a << 8) | u64::from(*x));
                let (start, len) = (le(&e[8..12]), le(&e[12..16]));
                let what = match parts
                    .iter()
                    .find(|p| p.start_lba == start && p.sectors == len)
                {
                    Some(p) => format!("partition {}", p.number),
                    None => format!("sectors {start}+{len}"),
                };
                let active = if e[0] == 0x80 { ", active" } else { "" };
                format!("{} type 0x{:02x} {what}{active}", i + 1, e[4])
            })
            .collect();
        if !area.left_out.is_empty() {
            self.notes.push(format!(
                "WARNING: {src}'s MBR beside the GPT holds {}, which bko-holt load doesn't write back; {dev} gets the other entries only; if anything on this machine needs them, make them again by hand after the restore (gdisk's recovery menu: r, then h)",
                area.left_out.join(", ")
            ));
        }
        let oct: String = area.bytes.iter().map(|b| format!("\\{b:03o}")).collect();
        let qdev = super::shell_quote(dev);
        Some(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "printf '{oct}' | dd of={qdev} bs=1 seek=446 count=64 conv=notrunc status=none"
                ),
            ])
            .why(format!(
                "the source's MBR entries beside the GPT, over sfdisk's protective one: slot {}",
                words.join(", slot ")
            )),
        )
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
