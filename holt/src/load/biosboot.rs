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
//! - a BIOS source with a disk whose MBR holds LILO, GRUB Legacy or GRUB 2,
//!   which the boot stage doesn't write there, as the dump found the system
//!   to boot by another loader or from another disk (`other_loader_note`);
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

    /// A BIOS source with a disk whose MBR held a loader that STAGE, the boot
    /// stage, doesn't write there: another system's, or the system's own where
    /// the dump named the wrong one (before it went by the disks under / and
    /// /boot).  The partition stage writes no boot code, so the restored disk
    /// has none.  GRUB 2 that debconf leaves out has a note of its own
    /// (`grub_mbr_left_out`).
    pub(crate) fn other_loader_note(&mut self, stage: &[Cmd]) {
        let layout = self.layout;
        if layout.uefi() {
            return;
        }
        let loader = layout.str_at(&["boot", "loader", "name"]);
        let lilo_to = layout
            .str_at(&["boot", "lilo", "boot"])
            .filter(|_| loader == Some("lilo"))
            .and_then(|to| self.names.src_of_path(to));
        for disk in &layout.disks {
            let Some(target) = self.names.mapping.target_of(&disk.name) else {
                continue;
            };
            let (src, dev) = (&disk.name, format!("/dev/{target}"));
            let device = layout.device(src);
            let held = device.and_then(|d| d.str_at(&["boot_code", "kind"]));
            let (held, installed) = match (held, loader) {
                (Some("lilo"), Some("grub")) => ("LILO", "GRUB 2"),
                (Some("grub-legacy"), Some("grub")) => ("GRUB Legacy", "GRUB 2"),
                (Some("lilo"), Some("lilo")) => ("LILO", "LILO"),
                (Some("grub-legacy"), Some("lilo")) => ("GRUB Legacy", "LILO"),
                (Some("grub2"), Some("lilo")) => ("GRUB 2", "LILO"),
                _ => continue,
            };
            if lilo_to.as_ref() == Some(src) || writes_bios_code(stage, &dev) {
                continue;
            }
            self.notes.push(format!(
                "WARNING: {src}'s MBR held {held}'s boot code on the source, but this restore installs {installed} elsewhere and writes no boot code to {dev}'s MBR, so {dev} won't start by BIOS; if this system, or another one on {src}, starts from there, install {held} on {dev} by hand after the restore"
            ));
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
    use crate::load::commands::{Built, build};
    use crate::load::{Options, Stage, layout::Layout, target::Mapping};

    /// A GPT disk of 4 MiB with ENTRIES in its protective MBR, boot code of
    /// KIND, and GRUB's core and boot sector in NAME2, a BIOS boot partition.
    fn disk(name: &str, kind: &str, entries: &str) -> String {
        format!(
            r#"{{"name": "{name}", "size_bytes": 4194304, "logical_sector_size": 512,
                "boot_code": {{"kind": "{kind}", "grub_core_in": "partition", "grub_core_present": true}},
                "partition_table": {{"type": "gpt", "protective_mbr": {{"entries": {entries}}}}},
                "partitions": [
                {{"name": "{name}1", "number": 1, "start_lba": 2048, "sectors": 1024, "type": "0fc63daf", "boot_code": null}},
                {{"name": "{name}2", "number": 2, "start_lba": 4096, "sectors": 512, "type": "{BIOS_BOOT}", "boot_code": "grub2"}}]}}"#
        )
    }

    /// TEXT with OLD, at the first place it is, replaced by NEW.
    fn edited(text: &str, old: &str, new: &str) -> String {
        assert!(text.contains(old), "no {old} in {text}");
        text.replacen(old, new, 1)
    }

    /// The mapping of PAIRS, each "SOURCE:TARGET".
    fn onto(pairs: &str) -> Mapping {
        let pairs = pairs.split(' ').filter_map(|p| p.split_once(':'));
        Mapping {
            pairs: pairs.map(|(s, t)| (s.into(), t.into())).collect(),
            ..Mapping::default()
        }
    }

    /// The plan for an `AnduinOS` with DISKS; BOOT is the dump's `boot`.
    fn plan(firmware: &str, boot: &str, disks: &[String], mapping: &Mapping) -> Built {
        let disks = disks.join(",");
        let dump = format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "anduinos", "version_id": "2"}},
                "firmware": {{"mode": "{firmware}"}}, "boot": {boot}, "storage": {{"disks": [{disks}]}}}}"#
        );
        let layout = Layout::from_json(crate::json::parse(&dump).unwrap()).unwrap();
        build(&layout, &Options::new("l.json"), mapping)
    }

    /// The plan for DISK alone, sda, onto a target whose name needs quoting.
    fn plan_of(firmware: &str, disk: String) -> Built {
        plan(firmware, "{}", &[disk], &onto("sda:vd!b"))
    }

    /// The plan's notes on boot code and MBR entries.
    fn warnings(b: &Built) -> Vec<&str> {
        let ours = |n: &&str| n.contains("BIOS too") || n.contains("MBR ");
        b.notes.iter().map(String::as_str).filter(ours).collect()
    }

    /// A dump's `entries` with one MBR entry.
    fn one_entry(number: &str, ty: &str, start: u64, sectors: u64) -> String {
        format!(
            r#"[{{"number": {number}, "type": "{ty}", "start_lba": {start}, "sectors": {sectors}}}]"#
        )
    }

    /// The command that writes the MBR's entries, if the plan has one.
    fn entries_cmd(b: &Built) -> Option<&Cmd> {
        let writes = |c: &&Cmd| c.argv.iter().any(|a| a.contains("count=64"));
        b.stage(Stage::Partition).iter().find(writes)
    }

    /// The slots that command says it writes; "none" without one.
    fn slots(b: &Built) -> &str {
        let why = entries_cmd(b).and_then(|c| c.why.as_deref());
        why.map_or("none", |w| w.split_once(": slot ").unwrap().1)
    }

    #[test]
    fn bios_boot_code_is_grubs_i386_pc_on_the_device() {
        // autorewritten
        let cmd = |line: &str| Cmd::new(&line.split(' ').collect::<Vec<_>>());
        for (line, writes) in [
            ("chroot /t grub-install --target=i386-pc /dev/vda", true),
            ("chroot /t grub-install --target=x86_64-efi /dev/vda", false),
            ("grub-bios-setup -d \"$d\" /dev/vda x /dev/vda1", true),
            ("grub2-bios-setup '/dev/vda'", true),
            // Longer names that start with the device's.
            ("grub-bios-setup /dev/vda1 /dev/vda", true),
            ("grub-bios-setup /dev/vda1 /dev/vda2", false),
            ("grub-bios-setup /dev/vdab", false),
            ("grub-bios-setup /dev/vda\u{e9}", false),
        ] {
            assert_eq!(writes_bios_code(&[cmd(line)], "/dev/vda"), writes, "{line}");
            let script = Cmd::new(&["sh"]).input(line.into());
            assert_eq!(writes_bios_code(&[script], "/dev/vda"), writes, "{line}");
        }
        let two = ["grub-efi /dev/vda", "grub --target=i386-pc /dev/vdb"].map(cmd);
        assert!(!writes_bios_code(&two, "/dev/vda"));
        assert!(writes_bios_code(&two, "/dev/vdb"));
        let with_input = cmd("grub-bios-setup /dev/vda").input("1".into());
        assert!(writes_bios_code(&[with_input], "/dev/vda"));
    }

    /// audit cmds2-3: each disk with a target, in the dump's order.
    #[test]
    fn a_uefi_disk_that_boots_by_bios_too_is_warned_of() {
        // autorewritten
        let mut disks = ["sda", "sdb", "sde", "sdd", "sdc"].map(|d| disk(d, "grub2", "[]"));
        disks[2] = edited(&disks[2], BIOS_BOOT, "0fc63daf");
        disks[3] = edited(&disks[3], "true", "false");
        let to = onto("sdc:nvme0n1 sdd:vdd sde:vde sda:vdb");
        let sda = "WARNING: sda boots by BIOS too (GRUB's core is in its BIOS boot partition, sda2), but this restore writes no BIOS boot code, so /dev/vdb boots by UEFI only; to boot it by BIOS as well, install GRUB for BIOS by hand after the restore: `grub-install --target=i386-pc /dev/vdb` in a chroot of the restored system from the rescue (with /dev, /proc and /sys bound in), or the same on the restored system once it is up, naming the disk as it does";
        let sdc = sda.replace("sda", "sdc").replace("vdb", "nvme0n1");
        let want = [sda.to_string(), sdc];
        assert_eq!(warnings(&plan("uefi", "{}", &disks, &to)), want);
        let b = plan("uefi", r#"{"grub": {"dir": "/boot/grub2"}}"#, &disks, &to);
        assert_eq!(warnings(&b), want.map(|w| w.replace("grub-", "grub2-")));

        // AnduinOS's own boot stage writes the BIOS GRUB, where the core was.
        let signed = r#"{"loader": {"name": "grub", "firmware": "uefi", "mok": {}}}"#;
        let disks = [disks[0].clone(), edited(&disks[4], "true", "false")];
        let b = plan("uefi", signed, &disks, &to);
        assert!(warnings(&b).is_empty(), "{:#?}", b.notes);
        let boot = b.stage(Stage::Boot);
        assert!(writes_bios_code(boot, "/dev/vdb"));
        assert!(!writes_bios_code(boot, "/dev/nvme0n1"));
    }

    /// audit r2fields-8: each disk with a target, in the dump's order; how
    /// to write a generic MBR goes by the table.
    #[test]
    fn a_generic_mbr_that_starts_a_partitions_grub_is_warned_of() {
        // autorewritten
        let mut disks = ["sdd", "sde", "sda", "sdb", "sdc"].map(|d| disk(d, "syslinux", "[]"));
        disks[0] = edited(&disks[0], "syslinux", "grub2");
        disks[1] = edited(&disks[1], "\"grub2\"", "null");
        disks[4] = edited(&disks[4], "gpt", "dos");
        let to = onto("sdc:nvme0n1 sda:vdb sdd:vdd sde:vde");
        let warned = |debconf: &str| {
            let boot = r#"{"grub": {"debconf": {"grub-pc/install_devices": "ON"}}}"#;
            let b = plan("bios", &boot.replace("ON", debconf), &disks, &to);
            warnings(&b).join("\n")
        };
        let sda = "WARNING: sda's MBR holds generic boot code (syslinux's MBR or the like), not GRUB's, which starts the GRUB installed in its partition sda2; Linux dumps don't record the MBR's code, so /dev/vdb's MBR gets none and the disk won't start by BIOS; after the restore, put boot code in /dev/vdb's MBR by hand from the rescue: a generic MBR again (`dd if=/usr/lib/syslinux/mbr/gptmbr.bin of=/dev/vdb bs=440 count=1`), or GRUB itself (`grub-install --target=i386-pc /dev/vdb` in a chroot of the restored system)";
        let sdc = "WARNING: sdc's MBR holds generic boot code (syslinux's MBR or the like), not GRUB's, which starts the GRUB installed in its partition sdc2; Linux dumps don't record the MBR's code, so /dev/nvme0n1's MBR gets none and the disk won't start by BIOS; after the restore, put boot code in /dev/nvme0n1's MBR by hand from the rescue: a generic MBR again (`install-mbr /dev/nvme0n1`, or `dd if=/usr/lib/syslinux/mbr/mbr.bin of=/dev/nvme0n1 bs=440 count=1`), or GRUB itself (`grub-install --target=i386-pc /dev/nvme0n1` in a chroot of the restored system)";
        assert_eq!(warned("/dev/sda, /dev/sdc"), format!("{sda}\n{sdc}"));

        // A boot stage that installs GRUB to a partition of the same disk.
        let to_vdb1 = " by BIOS (and the boot stage's grub-install to /dev/vdb1 has no --force, which GRUB needs to install to a partition, so that step can fail);";
        let sda = edited(sda, " by BIOS;", to_vdb1);
        assert_eq!(warned("/dev/sda, /dev/sda1"), format!("{sda}\n{sdc}"));
        let sdc = edited(sdc, " by BIOS;", &to_vdb1.replace("vdb1", "nvme0n1p2"));
        let to_parts = warned("/dev/sdc2, /dev/sda1, /dev/sda2");
        assert_eq!(to_parts, format!("{sda}\n{sdc}"));

        let b = plan("bios", r#"{"grub": {"dir": "/boot/grub2"}}"#, &disks, &to);
        assert!(warnings(&b)[0].contains("(`grub2-install --target"));
    }

    /// The kinds of boot code, and edits of a disk's record: what the WARNING
    /// says then ("" for no WARNING).
    #[test]
    fn only_such_disks_are_warned_of() {
        // autorewritten
        for (firmware, kind, old, new, says) in [
            ("uefi", "grub2", "21686148", "0FC63DAF", ""),
            ("uefi", "grub2", "6e6f", "6E6F", "partition, sda2)"),
            ("uefi", "grub2", "0fc63daf", BIOS_BOOT, "partition, sda1)"),
            ("uefi", "grub2", "boot_code", "code", ""),
            ("uefi", "grub2", "\"partition\"", "\"mbr_gap\"", ""),
            ("uefi", "grub2", "true", "\"true\"", ""),
            ("uefi", "grub-legacy", "", "", ""),
            ("uefi", "syslinux", "", "", ""),
            ("bios", "grub2", "", "", ""),
            ("bios", "grub-legacy", "", "", ""),
            ("bios", "none", "", "", ""),
            ("bios", "lilo", "kind", "sort", ""),
            ("bios", "windows", "", "", "a Windows MBR's boot code, not"),
            ("bios", "unknown", "", "", "unrecognised boot code, not"),
            ("bios", "isohybrid", "", "", "isohybrid boot code, not"),
            ("bios", "lilo", "grub2", "grub-legacy", "lilo boot code,"),
            ("bios", "lilo", "grub2", "not grub", ""),
            ("bios", "lilo", "partition_table", "table", "(`install-mbr"),
            ("bios", "lilo", "null", "\"grub2\"", "partition sda1;"),
        ] {
            let b = plan_of(firmware, edited(&disk("sda", kind, "[]"), old, new));
            let said = warnings(&b).concat();
            let as_told = said.contains(says) && said.is_empty() == says.is_empty();
            assert!(as_told, "{firmware} {kind} {old} => {new}: {said}");
        }
    }

    /// audit fit-1, cmds-4: each entry in its slot, every byte the
    /// source's; those that can't be written are warned of.
    #[test]
    fn a_hybrid_mbrs_entries_are_written_over_sfdisks() {
        // autorewritten
        let entries = r#"[
            {"number": 1, "type": "0xee", "start_lba": 1, "sectors": 2047, "chs_start": "000200", "chs_end": "1f2000"},
            {"number": 3, "type": "0x0c", "start_lba": 2048, "sectors": 1024, "bootable": true, "chs_start": "202100", "chs_end": "feffff"},
            {"number": 4, "type": "0x05", "start_lba": 4096, "sectors": 512},
            {"number": 5, "type": "0x83", "start_lba": 4097, "sectors": 511, "logical": true}]"#;
        let b = plan_of("uefi", disk("sda", "none", entries));
        let script = concat!(
            r"printf '\000\000\002\000\356\037\040\000\001\000\000\000\377\007\000\000",
            r"\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000",
            r"\200\040\041\000\014\376\377\377\000\010\000\000\000\004\000\000",
            r"\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000'",
            " | dd of='/dev/vd!b' bs=1 seek=446 count=64 conv=notrunc status=none"
        );
        let want = Cmd::new(&["sh", "-c", script]).why("the source's MBR entries beside the GPT, over sfdisk's protective one: slot 1 type 0xee sectors 1+2047, slot 3 type 0x0c partition 1, active");
        assert_eq!(entries_cmd(&b), Some(&want));
        let want = "WARNING: sda's MBR beside the GPT holds entry 4 (type 0x05, an extended partition), entry 5 (type 0x83, a logical partition), which bko-holt load doesn't write back; /dev/vd!b gets the other entries only; if anything on this machine needs them, make them again by hand after the restore (gdisk's recovery menu: r, then h)";
        assert_eq!(warnings(&b), [want]);
    }

    /// The slots written for each source's one entry: none where sfdisk's own
    /// protective MBR is the same.
    #[test]
    fn a_plain_protective_mbr_is_left_to_sfdisk() {
        // autorewritten
        for (number, ty, start, sectors, want) in [
            ("1", "0xee", 1, 8191, "none"),
            ("\"1\"", "0xee", 1, 8191, "none"),
            ("null", "0xee", 1, 8191, "none"),
            ("\"3\"", "0xee", 1, 8191, "3 type 0xee sectors 1+8191"),
            ("1", "0x83", 4096, 512, "1 type 0x83 partition 2"),
            // A partition's start or length, but not both.
            ("4", "0x07", 2048, 1023, "4 type 0x07 sectors 2048+1023"),
            ("4", "0x07", 2047, 1024, "4 type 0x07 sectors 2047+1024"),
            // Each byte of the two in its place.
            ("4", "0x07", 16_909_060, 1, "4 type 0x07 sectors 16909060+1"),
            ("4", "0x07", 1, 16_909_060, "4 type 0x07 sectors 1+16909060"),
            // An empty slot isn't told of.
            ("3", "0x00", 2048, 1024, ""),
        ] {
            let entry = one_entry(number, ty, start, sectors);
            let b = plan_of("uefi", disk("sda", "none", &entry));
            assert_eq!(slots(&b), want, "{entry}");
        }
        assert_eq!(slots(&plan_of("uefi", disk("sda", "none", "[]"))), "none");
    }

    /// An 0xEE entry that reached the source's end (4 MiB) reaches the
    /// target's (8 MiB), but only if the mapping lists this disk as BIGGER
    /// and knows its target's size (SIZED: the disk whose size it knows).
    #[test]
    fn a_protective_entry_reaches_a_bigger_targets_end() {
        // autorewritten
        let first = disk("sdc", "none", &one_entry("1", "0x05", 1, 8191));
        for (sector, bigger, sized, own, sectors) in [
            ("512", "sda", "sda", 8191, 16383),
            ("512", "sda", "sdb", 8191, 8191),
            ("512", "sdb", "sda", 8191, 8191),
            ("4096", "sda", "sda", 1023, 2047),
            ("4096", "sdb", "sda", 1023, 1023),
        ] {
            let entries = one_entry("2", "0xee", 1, own);
            let disk = edited(&disk("sda", "none", &entries), "512", sector);
            let mapping = Mapping {
                bigger: vec!["sdx".into(), bigger.into()],
                target_bytes: vec![("sdx".into(), 1), (sized.into(), 8 << 20)],
                ..onto("sda:vdb sdc:vdc")
            };
            let b = plan("uefi", "{}", &[first.clone(), disk], &mapping);
            let want = format!("2 type 0xee sectors 1+{sectors}");
            assert_eq!(slots(&b), want, "{sector} {bigger} {sized}");
            assert_eq!(warnings(&b).len(), 1, "sdc's extended entry");
        }
    }
}
