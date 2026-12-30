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
    /// Each source disk that has a BIOS boot partition and goes to a target:
    /// its name, the target's kernel name, the BIOS boot partition's name,
    /// and whether the dump's `boot_code` found GRUB's core in there.
    pub(crate) fn bios_boot_disks(&self) -> Vec<(String, String, String, bool)> {
        // autorewritten
        let boot_disk = |disk: &super::layout::Disk| {
            let target = self.names.mapping.target_of(&disk.name)?;
            let part = disk
                .parts
                .iter()
                .find(|p| p.ptype.eq_ignore_ascii_case(BIOS_BOOT))?;
            let device = self.layout.device(&disk.name);
            let code = device.and_then(|d| d.get("boot_code"));
            let has_core = code.is_some_and(|c| {
                c.get_str("kind") == Some("grub2")
                    && c.get_str("grub_core_in") == Some("partition")
                    && c.get_bool("grub_core_present") == Some(true)
            });
            Some((
                disk.name.clone(),
                target.to_string(),
                part.name.clone(),
                has_core,
            ))
        };
        self.layout.disks.iter().filter_map(boot_disk).collect()
    }

    /// audit cmds2-3: a UEFI source whose disk boots by BIOS too (GRUB's
    /// core is in its BIOS boot partition, as on cloud images and installs
    /// for "both firmwares"), where STAGE, the boot stage, writes no BIOS
    /// GRUB to that disk.  The partition stage zeroed the disk's start and
    /// the BIOS boot partition, so the restored disk boots by UEFI only.
    /// The boot stages that do write it (`AnduinOS`'s, the transactional
    /// one, `TrueNAS`'s) get no note.
    pub(crate) fn bios_core_note(&mut self, stage: &[Cmd]) {
        // autorewritten
        if !self.layout.uefi() {
            return;
        }
        let tool = self.grub_tool("install");
        for (src, target, part, has_core) in self.bios_boot_disks() {
            let dev = format!("/dev/{target}");
            if has_core && !writes_bios_code(stage, &dev) {
                self.notes.push(format!(
                    "WARNING: {src} boots by BIOS too (GRUB's core is in its BIOS boot partition, {part}), but this restore writes no BIOS boot code, so {dev} boots by UEFI only; to boot it by BIOS as well, install GRUB for BIOS by hand after the restore: `{tool} --target=i386-pc {dev}` in a chroot of the restored system from the rescue (with /dev, /proc and /sys bound in), or the same on the restored system once it is up, naming the disk as it does"
                ));
            }
        }
    }

    /// audit r2fields-8: a BIOS source with boot code in its MBR that isn't
    /// GRUB's (syslinux's mbr.bin, install-mbr, a Windows MBR: code that
    /// starts the active partition), and GRUB's boot sector in a partition
    /// (`grub-install --force` to a partition).  Linux dumps don't record
    /// the MBR's code, so the restored disk's MBR has none.
    pub(crate) fn partition_grub_note(&mut self) {
        // autorewritten
        let layout = self.layout;
        if layout.uefi() {
            return;
        }
        let tool = self.grub_tool("install");
        let grub_devs = self.grub_bios_devices();
        for disk in &layout.disks {
            let Some(target) = self.names.mapping.target_of(&disk.name) else {
                continue;
            };
            let (src, dev) = (&disk.name, format!("/dev/{target}"));
            let in_dump = |path: &[&str]| layout.device(src).and_then(|d| d.str_at(path));

            let kind = in_dump(&["boot_code", "kind"]).unwrap_or("none");
            if matches!(kind, "none" | "grub2" | "grub-legacy") {
                continue;
            }
            // A partition's `boot_code` is the kind itself, as text.
            let Some(part) = disk.parts.iter().map(|p| &p.name).find(|&name| {
                let boot_sector = layout.device(name).and_then(|d| d.get_str("boot_code"));
                boot_sector.is_some_and(|code| code.starts_with("grub"))
            }) else {
                continue;
            };

            let no_force = grub_devs
                .iter()
                .find(|to| **to != dev && to.starts_with(&dev))
                .map(|to| format!(" (and the boot stage's {tool} to {to} has no --force, which GRUB needs to install to a partition, so that step can fail)"))
                .unwrap_or_default();
            let generic = if in_dump(&["partition_table", "type"]) == Some("gpt") {
                format!("`dd if=/usr/lib/syslinux/mbr/gptmbr.bin of={dev} bs=440 count=1`")
            } else {
                format!(
                    "`install-mbr {dev}`, or `dd if=/usr/lib/syslinux/mbr/mbr.bin of={dev} bs=440 count=1`"
                )
            };
            // DECISION(bios-boot-code-only-noted): boot code in an MBR that the dump doesn't record
            // is only warned of. Alternative: refuse, or record it and write it back.
            // Default, not asked.
            self.notes.push(format!(
                "WARNING: {src}'s MBR holds {}, not GRUB's, which starts the GRUB installed in its partition {part}; Linux dumps don't record the MBR's code, so {dev}'s MBR gets none and the disk won't start by BIOS{no_force}; after the restore, put boot code in {dev}'s MBR by hand from the rescue: a generic MBR again ({generic}), or GRUB itself (`{tool} --target=i386-pc {dev}` in a chroot of the restored system)",
                mbr_code_words(kind)
            ));
        }
    }
}

/// Whether sfdisk's own protective MBR (one 0xEE entry, in slot 1) will do
/// for a source with ENTRIES: they are just that, or there are none.  An
/// entry without a number counts as slot 1's.
fn as_sfdisk_makes(entries: &[Value]) -> bool {
    match entries {
        [] => true,
        [only] => {
            only.get_str("type") == Some("0xee") && only.get_u64_lenient("number").unwrap_or(1) == 1
        }
        _ => false,
    }
}

/// An MBR entry's 16 bytes in words, for the plan ("type 0x0c partition 1,
/// active"): the one of PARTS that it covers exactly, else its sectors.
/// None for an empty slot (type 0).
fn entry_words(entry: [u8; 16], parts: &[super::layout::Part]) -> Option<String> {
    // autorewritten
    // The active flag, the first sector's CHS, the type, the last one's CHS,
    // then the start and the length, little-endian.
    let [flag, _, _, _, ty, _, _, _, s0, s1, s2, s3, n0, n1, n2, n3] = entry;
    if ty == 0 {
        return None;
    }
    let start = u64::from(u32::from_le_bytes([s0, s1, s2, s3]));
    let sectors = u64::from(u32::from_le_bytes([n0, n1, n2, n3]));
    let what = parts
        .iter()
        .find(|p| (p.start_lba, p.sectors) == (start, sectors))
        .map_or_else(
            || format!("sectors {start}+{sectors}"),
            |p| format!("partition {}", p.number),
        );
    let active = if flag == 0x80 { ", active" } else { "" };
    Some(format!("type 0x{ty:02x} {what}{active}"))
}

impl Builder<'_> {
    /// audit fit-1, cmds-4: the command that writes the MBR entries of SRC,
    /// a GPT disk, over those that sfdisk made on DEV.  sfdisk writes a
    /// plain protective MBR: one 0xEE entry, in slot 1.  The source may have
    /// a hybrid MBR (entries beside the 0xEE one, for what reads only the
    /// MBR: BIOS-booted Windows on GPT, Boot Camp, some boot ROMs), or its
    /// 0xEE entry in another slot.  So its four entries go back after
    /// sfdisk, each in its slot, with its type, active flag, start, length
    /// and CHS bytes (`writetable::pmbr_area`); the MBR's boot code and disk
    /// signature are left as they are.
    ///
    /// None for a plain protective MBR, whose active byte the partition
    /// stage puts back itself.  An entry that this can't write gets a
    /// WARNING: a logical or extended one, whose EBRs it doesn't make, or
    /// one that finds no slot of the four.
    pub(crate) fn hybrid_mbr(&mut self, src: &str, dev: &str) -> Option<Cmd> {
        // autorewritten
        let layout = self.layout;
        let entries = layout
            .device(src)?
            .at(&["partition_table", "protective_mbr", "entries"])?
            .as_array()?;
        if as_sfdisk_makes(entries) {
            return None;
        }
        let disk = layout.disk(src)?;
        let sector_size = disk.sector_size.max(1);
        // On a bigger target (or one --fit-largest sized the table to), an
        // 0xEE entry that reached the source's end reaches the target's.
        let new_end = self.names.mapping.new_end(src, disk.size_bytes);
        let area = super::writetable::pmbr_area(
            entries,
            disk.size_bytes / sector_size,
            new_end.unwrap_or(disk.size_bytes) / sector_size,
        );
        if !area.left_out.is_empty() {
            self.notes.push(format!(
                "WARNING: {src}'s MBR beside the GPT holds {}, which bko-holt load doesn't write back; {dev} gets the other entries only; if anything on this machine needs them, make them again by hand after the restore (gdisk's recovery menu: r, then h)",
                area.left_out.join(", ")
            ));
        }
        let (slots, _) = area.bytes.as_chunks::<16>();
        let written: Vec<String> = (1..)
            .zip(slots)
            // An empty slot has no words.
            .filter_map(|(slot, entry)| {
                Some(format!("{slot} {}", entry_words(*entry, &disk.parts)?))
            })
            .collect();
        let octal = area.bytes.map(|b| format!("\\{b:03o}")).concat();
        let to = super::shell_quote(dev);
        // The four entries are the MBR's bytes 446 to 509.
        let script = format!(
            "printf '{octal}' | dd of={to} bs=1 seek=446 count=64 conv=notrunc status=none"
        );
        Some(Cmd::new(&["sh", "-c", &script]).why(format!(
            "the source's MBR entries beside the GPT, over sfdisk's protective one: slot {}",
            written.join(", slot ")
        )))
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
