//! `bko-holt efi-dedupe DISK PART LOADER` (not in the usage: run by load's
//! boot stage just before each `efibootmgr --create`).
//!
//! efibootmgr --create never looks at what NVRAM already has, so every
//! restore onto the same machine would add another copy of each entry.
//! This deletes (`efibootmgr -b NNNN -B`) each Boot#### that points at the
//! same partition (its GPT partition GUID, read off DISK now: NVRAM and the
//! restored table are only known on the target) and the same loader file,
//! compared without regard to case, `/` against `\`, or a leading slash.
//! Entries on other disks or partitions, and other loaders on the same
//! partition, are left alone.
//!
//! The entries are read from efivarfs (the load options themselves, with
//! dump's own parser, efi.rs), or, when it lists none, from `efibootmgr -v`,
//! whose text differs between versions: 17's `HD(...)/File(\EFI\x.efi)`
//! with optional data straight after, 18's `HD(...)/\EFI\x.efi` with it as
//! hex straight after the path.
//!
//! With `--label LABEL` (Puppy, load/puppy.rs) it also deletes every entry
//! labelled LABEL, or LABEL then white space and more, wherever it points:
//! what Puppy's FrugalPup (dobootpart) deletes before it makes its own
//! entry.  Without it, only the partition and loader are matched, as ever.
//!
//! It never fails the stage: anything it can't read or delete is a
//! `warning:` line, and the entry is created all the same (a duplicate is
//! better than no boot entry).

use crate::bytes::FileSource;
use crate::efi::{self, Node};
use crate::parttable;
use std::path::Path;
use std::process::Command;

/// What an entry's hard-drive node names.
#[derive(Debug, Clone, PartialEq)]
pub enum Disk {
    /// A GPT partition, by its partition GUID (lower case).
    Gpt(String),
    /// An MBR partition: the disk's signature and the partition's number.
    Mbr(u32, u32),
}

/// One Boot#### entry, as far as matching needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Four hex digits, as efibootmgr -b takes it ("0003").
    pub number: String,
    pub label: String,
    pub disk: Option<Disk>,
    pub file: Option<String>,
}

/// A loader path for comparing: `\`-separated, no leading separator, lower
/// case (FAT ignores case).
pub fn norm_path(p: &str) -> String {
    p.trim()
        .replace('/', "\\")
        .trim_start_matches('\\')
        .to_ascii_lowercase()
}

/// The Boot#### entries in `efibootmgr -v`'s output.
pub fn parse_verbose(out: &str) -> Vec<Entry> {
    out.lines().filter_map(boot_entry).collect()
}

/// The entry on LINE: `Boot0003* debian<tab>HD(...)/...`, the `*` only when
/// it is active.  `BootCurrent`, `BootOrder`, Timeout and the like, and 18's
/// indented `dp:`/`data:` lines, aren't entries.
fn boot_entry(line: &str) -> Option<Entry> {
    // autorewritten
    let (number, rest) = line.strip_prefix("Boot")?.split_at_checked(4)?;
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    if !number.chars().all(|c| c.is_ascii_hexdigit())
        || !(rest.is_empty() || rest.starts_with([' ', '\t']))
    {
        return None;
    }
    // The label and the device path are separated by a tab; without one, the
    // path starts at its hard-drive node.
    let (label, path) = rest
        .split_once('\t')
        .unwrap_or_else(|| rest.split_at(rest.find("HD(").unwrap_or(rest.len())));
    let (disk, file) = path
        .split_once("HD(")
        .and_then(|(_, hd)| hd.split_once(')'))
        .map_or((None, None), |(args, after)| {
            (hd_disk(args), path_after(after))
        });
    Some(Entry {
        number: number.to_ascii_uppercase(),
        label: label.trim().to_string(),
        disk,
        file,
    })
}

/// HD(...)'s arguments (`1,GPT,0b1c...,0x800,0x100000`) as a Disk.
fn hd_disk(args: &str) -> Option<Disk> {
    // autorewritten
    let mut args = args.split(',').map(str::trim);
    let part = args.next()?.parse().ok()?;
    let table = args.next()?.to_ascii_uppercase();
    let signature = args.next()?;
    match table.as_str() {
        "GPT" => Some(Disk::Gpt(signature.to_ascii_lowercase())),
        "MBR" => {
            let digits = signature.trim_start_matches("0x").trim_start_matches("0X");
            Some(Disk::Mbr(u32::from_str_radix(digits, 16).ok()?, part))
        }
        _ => None,
    }
}

/// The loader path just after a hard-drive node, from what follows its
/// `)`: `/File(\EFI\x.efi)...` or `/\EFI\x.efi...`.
fn path_after(rest: &str) -> Option<String> {
    // autorewritten
    let node = rest.strip_prefix('/')?;
    if let Some(wrapped) = node.strip_prefix("File(") {
        let (path, _) = wrapped.split_once(')')?;
        return (!path.is_empty()).then(|| path.to_string());
    }
    if !node.starts_with(['\\', '/']) {
        return None;
    }
    // Nothing marks where an unwrapped path ends: efibootmgr prints the
    // optional data (18's hex) straight after it.  So it ends with the last
    // `.efi` in its file name (a directory's `.efi`, as in
    // `\EFI\systemd.efi.d\`, isn't one), or without one at white space.
    let path = node.split(char::is_whitespace).next()?;
    let name = path.rfind(['\\', '/'])? + 1;
    let end = match path[name..].to_ascii_lowercase().rfind(".efi") {
        Some(dot) => name + dot + ".efi".len(),
        None => path.len(),
    };
    Some(path[..end].to_string())
}

/// The entry in the load option RAW (a Boot#### variable's data, without
/// its attributes), numbered NUMBER.
pub fn from_load_option(number: &str, raw: &[u8]) -> Option<Entry> {
    // autoreviewed: original kept
    let lo = efi::parse_load_option(raw)?;
    let disk = match lo.hard_drive() {
        Some(Node::HardDrive {
            signature,
            format: 2,
            ..
        }) if !signature.is_empty() => Some(Disk::Gpt(signature.to_ascii_lowercase())),
        Some(Node::HardDrive {
            partition,
            signature,
            format: 1,
            ..
        }) => u32::from_str_radix(signature, 16)
            .ok()
            .map(|s| Disk::Mbr(s, *partition)),
        _ => None,
    };
    Some(Entry {
        number: number.to_ascii_uppercase(),
        label: lo.description.clone(),
        disk,
        file: lo.file().map(str::to_string),
    })
}

/// The entries that point at DISK's partition and LOADER.
pub fn matching<'a>(entries: &'a [Entry], disk: &Disk, loader: &str) -> Vec<&'a Entry> {
    let want = norm_path(loader);
    entries
        .iter()
        .filter(|e| {
            e.disk.as_ref() == Some(disk) && e.file.as_deref().is_some_and(|f| norm_path(f) == want)
        })
        .collect()
}

/// The entries labelled LABEL, or LABEL then white space and more (as
/// FrugalPup's dobootpart matches `Puppy Linux` and `Puppy Linux - Grub2`;
/// not `Puppy Linuxes`).
pub fn labelled<'a>(entries: &'a [Entry], label: &str) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|e| {
            e.label
                .strip_prefix(label)
                .is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        })
        .collect()
}

/// The Boot#### entries in efivarfs under DIR; empty when there are none
/// or it can't be read.
fn efivars_entries(dir: &Path) -> Vec<Entry> {
    // autoreviewed: original kept
    let suffix = format!("-{}", efi::GLOBAL);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| {
            n.strip_suffix(&suffix)
                .and_then(|n| n.strip_prefix("Boot"))
                .map(str::to_string)
        })
        .filter(|n| n.len() == 4 && n.chars().all(|c| c.is_ascii_hexdigit()))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|n| {
            let b =
                crate::bytes::read_bounded(&dir.join(format!("Boot{n}{suffix}")), 1 << 20).ok()?;
            from_load_option(n, b.get(4..)?)
        })
        .collect()
}

/// The sector size sysfs gives for the disk DEV, if it gives a usable one.
fn sector_size(dev: &str) -> Option<u64> {
    let name = dev.rsplit('/').next()?;
    let file = format!("/sys/class/block/{name}/queue/logical_block_size");
    let text = crate::bytes::read_to_string_bounded(Path::new(&file), 4096).ok()?;
    text.trim().parse().ok().filter(|&size| size >= 512)
}

/// DISK's partition PART as an entry's hard-drive node names it, from the
/// table on the device now.
fn target_disk(dev: &str, part: u32) -> Result<Disk, String> {
    // autorewritten
    let src = FileSource::open(Path::new(dev)).map_err(|e| format!("{dev}: {e}"))?;
    let sizes = sector_size(dev).map_or_else(|| vec![512, 4096], |size| vec![size]);

    // A GPT decides, whatever the (protective) MBR beside it says.
    if let Some(gpt) = sizes.iter().find_map(|&ss| parttable::read_gpt(&src, ss)) {
        let found = gpt.parts.iter().find(|p| p.number == part);
        return found
            .map(|p| Disk::Gpt(p.uuid.to_ascii_lowercase()))
            .ok_or_else(|| format!("{dev}'s GPT has no partition {part}"));
    }
    match parttable::read_mbr(&src, sizes[0]) {
        Some(mbr) if mbr.parts.iter().any(|p| p.number == part) => {
            Ok(Disk::Mbr(mbr.disk_signature, part))
        }
        _ => Err(format!(
            "{dev} has no partition table with a partition {part}"
        )),
    }
}

const EFIVARS: &str = "/sys/firmware/efi/efivars";

/// What `efibootmgr ARGS` prints; an error when it can't be run or fails.
fn efibootmgr(args: &[&str]) -> Result<String, String> {
    // autorewritten
    let out = Command::new("efibootmgr")
        .args(args)
        .output()
        .map_err(|e| format!("efibootmgr: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "efibootmgr {}: {} {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Deletes ENTRY from NVRAM and says so, and WHY; a failure is a warning.
fn delete(entry: &Entry, why: &str) {
    let Entry { number, label, .. } = entry;
    match efibootmgr(&["--quiet", "--bootnum", number, "--delete-bootnum"]) {
        Ok(_) => println!("Boot{number} ({label:?}): {why}; deleted"),
        Err(e) => {
            eprintln!("warning: bko-holt efi-dedupe: Boot{number} ({label:?}) not deleted: {e}");
        }
    }
}

/// Deletes the entries for LOADER on DEV's partition PART, and then those
/// labelled LABEL.  An error: NVRAM or the partition couldn't be read, and
/// nothing was deleted.
fn dedupe(dev: &str, part: u32, loader: &str, label: Option<&str>) -> Result<(), String> {
    // autorewritten
    let disk = target_disk(dev, part)?;
    let mut entries = efivars_entries(Path::new(EFIVARS));
    if entries.is_empty() {
        entries = parse_verbose(&efibootmgr(&["-v"])?);
    }

    let mut gone = matching(&entries, &disk, loader);
    let why = format!("the same partition and loader ({loader}) as the entry made next");
    for entry in &gone {
        delete(entry, &why);
    }

    let Some(label) = label else {
        return Ok(());
    };
    let why = format!("labelled as the entries the system's own installer replaces ({label})");
    for entry in labelled(&entries, label) {
        if gone.iter().all(|g| g.number != entry.number) {
            delete(entry, &why);
            gone.push(entry);
        }
    }
    Ok(())
}

/// `bko-holt efi-dedupe DISK PART LOADER [--label LABEL]`.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let (dev, part, loader, label) = match args {
        [dev, part, loader] => (dev, part, loader, None),
        [dev, part, loader, flag, label] if flag == "--label" && !label.is_empty() => {
            (dev, part, loader, Some(label.as_str()))
        }
        _ => {
            eprintln!("usage: bko-holt efi-dedupe DISK PART LOADER [--label LABEL]");
            return 2;
        }
    };
    let Ok(part) = part.parse() else {
        eprintln!("bko-holt efi-dedupe: PART is a number");
        return 2;
    };
    if let Err(e) = dedupe(dev, part, loader, label) {
        eprintln!(
            "warning: bko-holt efi-dedupe: {e}; NVRAM's entries for {loader} not checked for duplicates"
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    use crate::testutil::TempDir;

    const ESP: &str = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0";
    const OTHER: &str = "9a8b7c6d-5e4f-3a2b-1c0d-ffeeddccbbaa";
    const WIN: &str = "4d3c2b1a-0f9e-8d7c-6b5a-493827161504";

    const SHIM: &str = r"\EFI\debian\shimx64.efi";
    const WINDOWS: &str = r"\EFI\Microsoft\Boot\bootmgfw.efi";

    fn gpt(guid: &str) -> Disk {
        Disk::Gpt(guid.to_string())
    }

    fn entry(number: &str, label: &str, disk: Option<Disk>, file: Option<&str>) -> Entry {
        Entry {
            number: number.to_string(),
            label: label.to_string(),
            disk,
            file: file.map(str::to_string),
        }
    }

    fn numbers<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<&'a str> {
        entries.into_iter().map(|e| e.number.as_str()).collect()
    }

    // ---- entries and matching

    #[test]
    fn paths_are_compared_without_case_separator_and_leading_slash() {
        // autorewritten
        for (path, want) in [
            (r"\EFI\debian\shimx64.efi", r"efi\debian\shimx64.efi"),
            ("/EFI/Debian/SHIMX64.EFI", r"efi\debian\shimx64.efi"),
            (r"EFI/debian\shimx64.efi", r"efi\debian\shimx64.efi"),
            // White space goes before the slashes, and only at the ends; a
            // doubled separator inside stays.
            (" \\/EFI//My Dir/x.efi\t\n", r"efi\\my dir\x.efi"),
            (r"\ x", " x"),
            // Only ASCII letters are lowered.
            ("/\u{c9}FI", "\u{c9}fi"),
            (" / ", ""),
            ("", ""),
        ] {
            assert_eq!(norm_path(path), want, "{path:?}");
        }
    }

    /// The partition and the loader must both be the ones asked for; what
    /// matches stays in order, repeated numbers too.
    #[test]
    fn matching_wants_partition_and_loader() {
        // autorewritten
        let all = [
            entry("0007", "a", Some(gpt(ESP)), Some("/efi/DEBIAN/shimx64.efi")),
            entry("0001", "a", Some(gpt(OTHER)), Some(SHIM)),
            entry("0002", "a", Some(gpt(ESP)), Some(WINDOWS)),
            entry("0003", "a", Some(gpt(ESP)), None),
            entry("0004", "a", None, Some(SHIM)),
            entry("0005", "a", Some(Disk::Mbr(7, 1)), Some(SHIM)),
            entry("0006", "a", Some(gpt(ESP)), Some("")),
            entry("0007", "b", Some(gpt(ESP)), Some(SHIM)),
            entry("0000", "b", Some(gpt(ESP)), Some(SHIM)),
        ];
        let found = |disk: Disk, loader| numbers(matching(&all, &disk, loader));
        for loader in [
            SHIM,
            "/EFI/debian/shimx64.efi",
            r"EFI\Debian\shimx64.efi",
            " /EFI/debian/shimx64.efi ",
        ] {
            assert_eq!(found(gpt(ESP), loader), ["0007", "0007", "0000"]);
        }
        assert_eq!(found(gpt(OTHER), SHIM), ["0001"]);
        assert_eq!(found(gpt(ESP), WINDOWS), ["0002"]);
        assert_eq!(found(gpt(ESP), "/"), ["0006"]);
        assert_eq!(found(Disk::Mbr(7, 1), SHIM), ["0005"]);
        assert!(found(Disk::Mbr(7, 2), SHIM).is_empty());
        assert!(found(Disk::Mbr(8, 1), SHIM).is_empty());
        assert!(found(gpt(WIN), SHIM).is_empty());
        assert!(found(gpt(ESP), r"\EFI\debian\mmx64.efi").is_empty());
        assert!(matching(&[], &gpt(ESP), SHIM).is_empty());
    }

    /// --label's match: the label, or the label and more after white space.
    #[test]
    fn labelled_as_dobootpart_matches() {
        // autorewritten
        let all = [
            entry("0009", "Puppy Linux - Grub2", None, None),
            entry("0002", "Puppy Linux", Some(gpt(ESP)), Some(SHIM)),
            entry("0003", "Puppy Linuxes", None, None),
            entry("0004", "debian", None, None),
            entry("0005", "Puppy Linux\tx", None, None),
            entry("0006", "puppy linux", None, None),
            entry("0007", "My Puppy Linux", None, None),
            entry("0008", "Puppy Linux\u{a0}x", None, None),
            entry("0002", "Puppy Linux", None, None),
        ];
        assert_eq!(
            numbers(labelled(&all, "Puppy Linux")),
            ["0009", "0002", "0005", "0008", "0002"]
        );
    }

    // ---- efibootmgr's text

    /// Debian 12, efibootmgr 17: File(...) around the path, optional data
    /// straight after it, OVMF's own entries without an HD node.
    #[test]
    fn debian12_efibootmgr17() {
        // autorewritten
        let upper = ESP.to_ascii_uppercase();
        let out = format!(
            r"BootCurrent: 0003
Timeout: 0 seconds
BootOrder: 0003,0005,0001,0000,0002
Boot0000* UiApp<TAB>FvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
Boot0001* UEFI QEMU DVD-ROM QM00003 <TAB>PciRoot(0x0)/Pci(0x1f,0x2)/Sata(1,65535,0)N.....YM....R,Y.
Boot0002* EFI Internal Shell<TAB>FvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(7c04a583-9e3e-4f1c-ad65-e05268d0b4d1)
Boot0003* debian<TAB>HD(1,GPT,{upper},0x800,0x100000)/File(\EFI\debian\shimx64.efi)
Boot0004* debian<TAB>HD(1,GPT,{ESP},0x800,0x100000)/File(\EFI\DEBIAN\SHIMX64.EFI)
Boot0005* debian<TAB>HD(1,GPT,{OTHER},0x800,0x100000)/File(\EFI\debian\shimx64.efi)
Boot0006* grub<TAB>HD(1,GPT,{ESP},0x800,0x100000)/File(\EFI\debian\grubx64.efi)
Boot0007  Linux<TAB>HD(1,GPT,{ESP},0x800,0x100000)/File(\EFI\debian\shimx64.efi)\.r.o.o.t.=./.d.e.v./.s.d.a.2.
"
        )
        .replace("<TAB>", "\t");
        let entries = parse_verbose(&out);
        let shim_upper = r"\EFI\DEBIAN\SHIMX64.EFI";
        let grub = r"\EFI\debian\grubx64.efi";
        assert_eq!(
            entries,
            [
                entry("0000", "UiApp", None, None),
                entry("0001", "UEFI QEMU DVD-ROM QM00003", None, None),
                entry("0002", "EFI Internal Shell", None, None),
                entry("0003", "debian", Some(gpt(ESP)), Some(SHIM)),
                entry("0004", "debian", Some(gpt(ESP)), Some(shim_upper)),
                entry("0005", "debian", Some(gpt(OTHER)), Some(SHIM)),
                entry("0006", "grub", Some(gpt(ESP)), Some(grub)),
                entry("0007", "Linux", Some(gpt(ESP)), Some(SHIM)),
            ]
        );
        assert_eq!(
            numbers(matching(&entries, &gpt(ESP), SHIM)),
            ["0003", "0004", "0007"]
        );
    }

    /// Debian 12 backports and Chimera, efibootmgr 18 (efivar 38's text): no
    /// File(...), optional data as hex straight after the path, and 18's
    /// `dp:` and `data:` lines under each entry.
    #[test]
    fn efibootmgr18() {
        // autorewritten
        let upper = ESP.to_ascii_uppercase();
        let out = format!(
            r"BootCurrent: 0001
Timeout: 3 seconds
BootOrder: 0001,0004,0000
Boot0000* UiApp<TAB>FvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
      dp: 04 07 14 00 c9 bd b8 7c eb f8 34 4f aa ea 3e e4 af 65 16 a1 / 04 06 14 00 21 aa 2c 46 14 76 03 45 83 6e 8a b6 f4 66 23 31 / 7f ff 04 00
Boot0001* Linux Boot Manager<TAB>HD(1,GPT,{ESP},0x800,0x100000)/\EFI\systemd\systemd-bootx64.efi
      dp: 04 01 2a 00 01 00 00 00 00 08 00 00 00 00 00 00 00 00 10 00 00 00 00 00 / 7f ff 04 00
Boot0002* Linux Boot Manager<TAB>HD(1,GPT,{OTHER},0x800,0x100000)/\EFI\systemd\systemd-bootx64.efi
Boot0003* Linux Boot Manager<TAB>HD(1,GPT,{upper},0x800,0x100000)/\EFI\SYSTEMD\SYSTEMD-BOOTX64.EFI6b0065007200
    data: 6b 00 65 00 72 00
Boot0004* chimera<TAB>HD(1,GPT,{ESP},0x800,0x100000)/\EFI\chimera\grubx64.efi
Boot0005* Windows Boot Manager<TAB>HD(2,GPT,{WIN},0x100800,0x32000)/\EFI\Microsoft\Boot\bootmgfw.efi57494e444f5753000100000088000000
"
        )
        .replace("<TAB>", "\t");
        let entries = parse_verbose(&out);
        let systemd = r"\EFI\systemd\systemd-bootx64.efi";
        let systemd_upper = r"\EFI\SYSTEMD\SYSTEMD-BOOTX64.EFI";
        let chimera = r"\EFI\chimera\grubx64.efi";
        let [linux, windows] = ["Linux Boot Manager", "Windows Boot Manager"];
        assert_eq!(
            entries,
            [
                entry("0000", "UiApp", None, None),
                entry("0001", linux, Some(gpt(ESP)), Some(systemd)),
                entry("0002", linux, Some(gpt(OTHER)), Some(systemd)),
                entry("0003", linux, Some(gpt(ESP)), Some(systemd_upper)),
                entry("0004", "chimera", Some(gpt(ESP)), Some(chimera)),
                entry("0005", windows, Some(gpt(WIN)), Some(WINDOWS)),
            ]
        );
        assert_eq!(
            numbers(matching(&entries, &gpt(ESP), systemd)),
            ["0001", "0003"]
        );
    }

    /// Alpine (busybox userland, efibootmgr 18 from apk): the same text,
    /// sometimes printed without the tab, and an MBR disk's entry.
    #[test]
    fn alpine() {
        // autorewritten
        let out = format!(
            r"BootCurrent: 0002
BootOrder: 0002,0003
Boot0002* alpine HD(1,GPT,{ESP},0x800,0x80000)/\EFI\alpine\grubx64.efi
Boot0003* alpine<TAB>HD(1,GPT,{OTHER},0x800,0x80000)/\EFI\alpine\grubx64.efi
Boot0004* old<TAB>HD(1,MBR,0x1a2b3c4d,0x800,0x80000)/\EFI\alpine\grubx64.efi
Boot0005  Hidden
"
        )
        .replace("<TAB>", "\t");
        let grub = Some(r"\EFI\alpine\grubx64.efi");
        assert_eq!(
            parse_verbose(&out),
            [
                entry("0002", "alpine", Some(gpt(ESP)), grub),
                entry("0003", "alpine", Some(gpt(OTHER)), grub),
                entry("0004", "old", Some(Disk::Mbr(0x1a2b_3c4d, 1)), grub),
                entry("0005", "Hidden", None, None),
            ]
        );
    }

    /// Which lines are entries, and where their label ends.
    #[test]
    fn entry_lines() {
        // autorewritten
        for (line, number, label) in [
            ("Boot0001* debian", "0001", "debian"),
            ("Boot0001  debian \t", "0001", "debian"),
            ("Boot0001*\tdebian", "0001", ""),
            ("Boot00aF* debian\r\n", "00AF", "debian"),
            ("Boot0001*", "0001", ""),
            ("Boot0001", "0001", ""),
            // With a tab, the label may hold anything but a tab.
            ("Boot0001* my HD(1) \tPci(0x0)\tx", "0001", "my HD(1)"),
            ("Boot0001* my HD(1)", "0001", "my"),
        ] {
            assert_eq!(
                parse_verbose(line),
                [entry(number, label, None, None)],
                "{line:?}"
            );
        }
        for line in [
            "",
            "BootCurrent: 0001",
            "BootOrder: 0001",
            "BootNext: 0002",
            "Timeout: 1 seconds",
            "Mirrored percentage above 4G: 0.00",
            " Boot0001* debian",
            "boot0001* debian",
            "Boot001* debian",
            "Boot001",
            "Boot00011* debian",
            "Boot000g* debian",
            "Boot000\u{e9}* debian",
            "Boot0001** debian",
            "Boot0001*debian",
            "Boot0001:",
            "Boot0001\u{a0}debian",
        ] {
            assert_eq!(parse_verbose(line), [], "{line:?}");
        }
        let repeated = "Boot0002* a\nBoot0001* b\n\nBoot0002* c\n";
        assert_eq!(numbers(&parse_verbose(repeated)), ["0002", "0001", "0002"]);
    }

    /// The hard-drive node's arguments.  A bad one doesn't lose the file.
    #[test]
    fn hard_drive_arguments() {
        // autorewritten
        for (args, want) in [
            ("1,GPT,ABCD-ef,0x800,0x100", Some(gpt("abcd-ef"))),
            (" 1 , gpt , abcd ", Some(gpt("abcd"))),
            ("1,GPT,", Some(gpt(""))),
            ("12,MBR,0x1a2B3c4d,0x800", Some(Disk::Mbr(0x1a2b_3c4d, 12))),
            ("1,mbr,0X1f", Some(Disk::Mbr(0x1f, 1))),
            ("1,MBR,ffffffff", Some(Disk::Mbr(u32::MAX, 1))),
            ("1,MBR,0x100000000", None),
            ("1,MBR,", None),
            ("1,MBR,xyz", None),
            ("1,?,abcd", None),
            ("1,GPT", None),
            ("x,GPT,abcd", None),
            ("-1,GPT,abcd", None),
            ("", None),
        ] {
            let line = format!("Boot0001* x\tHD({args})/File(\\x.efi)");
            assert_eq!(
                parse_verbose(&line),
                [entry("0001", "x", want, Some(r"\x.efi"))],
                "{args:?}"
            );
        }
        // Other nodes may stand before the hard drive's; the first one counts.
        let two = format!("Boot0001* x\tPci(0x0)/HD(1,GPT,{ESP})/\\a.efi,HD(2,GPT,{WIN})/\\b.efi");
        assert_eq!(parse_verbose(&two)[0].disk, Some(gpt(ESP)));
        let unclosed = format!("Boot0001* x\tHD(1,GPT,{ESP}/\\a.efi");
        assert_eq!(parse_verbose(&unclosed), [entry("0001", "x", None, None)]);
    }

    /// The loader's path, by what stands behind the hard-drive node.
    #[test]
    fn loader_paths() {
        // autorewritten
        for (after, want) in [
            // 17's, with what follows the bracket ignored.
            (r"/File(\EFI\x.efi)", Some(r"\EFI\x.efi")),
            (r"/File(\My Dir\x.EFI)a.efi)", Some(r"\My Dir\x.EFI")),
            (r"/File(\EFI\x)y.efi", Some(r"\EFI\x")),
            ("/File()", None),
            (r"/File(\EFI\x.efi", None),
            // 18's: up to white space, or the last `.efi` of the file's name.
            (r"/\EFI\x.efi", Some(r"\EFI\x.efi")),
            ("//EFI/x.efi6b00", Some("/EFI/x.efi")),
            (r"/\EFI\x.EfI00", Some(r"\EFI\x.EfI")),
            (r"/\a.efi.efi00", Some(r"\a.efi.efi")),
            (r"/\EFI\systemd.efi.d\x", Some(r"\EFI\systemd.efi.d\x")),
            (r"/\EFI\y.efi.d\z.efi00", Some(r"\EFI\y.efi.d\z.efi")),
            (r"/\EFI/y.efi.d/z", Some(r"\EFI/y.efi.d/z")),
            (r"/\EFI\vmlinuz data", Some(r"\EFI\vmlinuz")),
            (r"/\EFI\My Dir\x.efi", Some(r"\EFI\My")),
            // A letter whose lower case is longer doesn't move the cut.
            ("/\\\u{130}.efi00", Some("\\\u{130}.efi")),
            (r"/\", Some(r"\")),
            // Not a file.
            (r"\EFI\x.efi", None),
            ("/EFI/x.efi", None),
            (r"/Pci(0x0)/File(\x.efi)", None),
            ("/", None),
            ("", None),
        ] {
            let line = format!("Boot0001* x\tHD(1,GPT,{ESP}){after}");
            assert_eq!(
                parse_verbose(&line),
                [entry("0001", "x", Some(gpt(ESP)), want)],
                "{after:?}"
            );
        }
    }

    // ---- efivarfs

    const UBUNTU_GUID: &str = "bc000000-0000-4000-8000-000000000002";
    const UBUNTU_FILE: &str = r"\EFI\ubuntu\shimx64.efi";

    /// A real load option (ubuntu26-uefi's dump, redacted).
    fn ubuntu() -> Vec<u8> {
        let hex = "0100000062005500620075006e0074007500000004012a0001000000000800000000000000d8170000000000000000bc0000004080000000000000020202040434005c004500460049005c007500620075006e00740075005c007300680069006d007800360034002e0065006600690000007fff0400";
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn load_option() {
        // autorewritten
        let ubuntu = ubuntu();
        let read = [from_load_option("00a6", &ubuntu).unwrap()];
        assert_eq!(
            read,
            [entry(
                "00A6",
                "Ubuntu",
                Some(gpt(UBUNTU_GUID)),
                Some(UBUNTU_FILE)
            )]
        );
        let found = |guid| matching(&read, &gpt(guid), "/EFI/Ubuntu/shimx64.efi").len();
        assert_eq!(found(UBUNTU_GUID), 1);
        assert_eq!(found("bc000000-0000-4000-8000-000000000003"), 0);

        assert_eq!(from_load_option("0006", &ubuntu[..40]), None);
        assert_eq!(from_load_option("0006", &[]), None);
    }

    /// The partition by the hard-drive node's table format (1 MBR, 2 GPT) and
    /// kind of signature (0 none, 1 an MBR's, 2 a GUID).
    #[test]
    fn load_option_partitions() {
        // autorewritten
        // Where the node has the partition's number, the format and the kind.
        const PARTITION: usize = 24;
        const FORMAT: usize = 60;
        const KIND: usize = 61;
        for (format, kind, want) in [
            (2, 2, Some(gpt(UBUNTU_GUID))),
            (2, 0, None),
            (1, 1, Some(Disk::Mbr(0xbc00_0000, 3))),
            (1, 2, None),
            (1, 0, None),
            (0, 2, None),
        ] {
            let mut raw = ubuntu();
            raw[PARTITION] = 3;
            raw[FORMAT] = format;
            raw[KIND] = kind;
            assert_eq!(
                from_load_option("0006", &raw),
                Some(entry("0006", "Ubuntu", want, Some(UBUNTU_FILE))),
                "format {format}, signature {kind}"
            );
        }
    }

    /// efivarfs read from a directory: each Boot#### file is the 4-byte
    /// attributes and the load option.  The entries come by file name, whose
    /// case counts (`000a` after `000B`).
    #[test]
    fn efivars_dir() {
        // autorewritten
        let t = TempDir::new("efidedupe-efivars");
        let var = |name: &str, vendor: &str, data: &[u8]| {
            std::fs::write(t.path().join(format!("{name}-{vendor}")), data).unwrap();
        };
        let good = [&[7, 0, 0, 0], &ubuntu()[..]].concat();
        let padded = |size| {
            let mut data = good.clone();
            data.resize(size, 0);
            data
        };
        for name in ["Boot000a", "Boot000B", "Boot0002", "Boot000A"] {
            var(name, efi::GLOBAL, &good);
        }
        var("Boot0010", efi::GLOBAL, &padded(1 << 20));
        // Not the firmware's entries.
        var("Boot0001", efi::LOADER, &good);
        var("Boot0001", &efi::GLOBAL.to_ascii_uppercase(), &good);
        var("BootOrder", efi::GLOBAL, &[7, 0, 0, 0, 10, 0]);
        for name in ["boot0001", "Boot001", "Boot00001", "Boot000g", "xBoot0001"] {
            var(name, efi::GLOBAL, &good);
        }
        // Entries that can't be read are left out, and the others stay.
        var("Boot0003", efi::GLOBAL, &[7, 0, 0]);
        var("Boot0004", efi::GLOBAL, &good[..40]);
        var("Boot0005", efi::GLOBAL, &padded((1 << 20) + 1));
        std::fs::create_dir(t.path().join(format!("Boot0006-{}", efi::GLOBAL))).unwrap();

        let want = ["0002", "000A", "000B", "000A", "0010"]
            .map(|n| entry(n, "Ubuntu", Some(gpt(UBUNTU_GUID)), Some(UBUNTU_FILE)));
        assert_eq!(efivars_entries(t.path()), want);
        assert_eq!(efivars_entries(&t.path().join("missing")), []);
    }

    // ---- the target partition

    /// A disk with sectors of SS bytes, whose GPT has an ESP and a root
    /// partition, 1 and 2.
    fn gpt_disk(ss: usize) -> Vec<u8> {
        // autorewritten
        const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
        const LINUX_TYPE: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        let mut img = vec![0; 4 << 20];
        let spec = GptSpec {
            disk_guid: OTHER,
            parts: vec![
                (ESP_TYPE, ESP, 40, 99, 0, "EFI"),
                (LINUX_TYPE, WIN, 100, 199, 0, "root"),
            ],
        };
        write_gpt(&mut img, ss, &spec);
        img
    }

    /// The entry's partition as the table on the target disk names it now:
    /// a GPT partition by its GUID (lower case; 512- or 4096-byte sectors
    /// when sysfs doesn't say), an MBR one by the disk's signature and its
    /// number; a partition the table lacks, a disk with no table and one
    /// that can't be opened are errors (main warns and goes on).
    #[test]
    fn the_target_disks_partition() {
        // autorewritten
        let t = TempDir::new("efidedupe-target");
        let disk = |name: &str, img: &[u8]| {
            let path = t.path().join(name);
            std::fs::write(&path, img).unwrap();
            path.to_string_lossy().into_owned()
        };
        for ss in [512, 4096] {
            let dev = disk(&format!("gpt{ss}.img"), &gpt_disk(ss));
            assert_eq!(target_disk(&dev, 1), Ok(gpt(ESP)), "{ss}");
            assert_eq!(target_disk(&dev, 2), Ok(gpt(WIN)), "{ss}");
            let lacks = format!("{dev}'s GPT has no partition 3");
            assert_eq!(target_disk(&dev, 3), Err(lacks), "{ss}");
        }

        // The protective MBR has a partition 1, this GPT none.
        let mut img = vec![0; 1 << 20];
        let no_parts = GptSpec {
            disk_guid: OTHER,
            parts: Vec::new(),
        };
        write_gpt(&mut img, 512, &no_parts);
        let dev = disk("empty.img", &img);
        let lacks = format!("{dev}'s GPT has no partition 1");
        assert_eq!(target_disk(&dev, 1), Err(lacks));

        // 2 is an extended partition, and 5 the logical one in it.
        let mut img = vec![0; 1 << 20];
        mbr_entry(&mut img, 0, 0x80, 0xef, 256, 256);
        mbr_entry(&mut img, 1, 0, 0x05, 1024, 512);
        mbr_entry(&mut img[1024 * 512..], 0, 0, 0x83, 64, 128);
        img[440..444].copy_from_slice(&0x1234_abcd_u32.to_le_bytes());
        let dev = disk("mbr.img", &img);
        for part in [1, 2, 5] {
            assert_eq!(target_disk(&dev, part), Ok(Disk::Mbr(0x1234_abcd, part)));
        }
        let lacks = format!("{dev} has no partition table with a partition 4");
        assert_eq!(target_disk(&dev, 4), Err(lacks));

        let dev = disk("blank.img", &vec![0; 1 << 20]);
        let lacks = format!("{dev} has no partition table with a partition 1");
        assert_eq!(target_disk(&dev, 1), Err(lacks));

        let dev = t.path().join("gone.img").to_string_lossy().into_owned();
        let error = target_disk(&dev, 1).unwrap_err();
        assert!(error.starts_with(&format!("{dev}: ")), "{error}");
    }

    /// A sector size that sysfs gives is the only one tried.  The images are
    /// named as one of this machine's own disks, for sysfs goes by the name;
    /// where there is none, there's nothing to check.
    #[test]
    fn the_sector_size_sysfs_gives() {
        // autorewritten
        let known = std::fs::read_dir("/sys/class/block")
            .into_iter()
            .flatten()
            .flatten()
            .find_map(|disk| {
                let size = disk.path().join("queue/logical_block_size");
                let size = std::fs::read_to_string(size).ok()?.trim().parse().ok()?;
                Some((disk.file_name(), size))
            });
        let Some((name, ss @ (512 | 4096))) = known else {
            return;
        };
        let t = TempDir::new("efidedupe-sysfs");
        let path = t.path().join(name);
        let dev = path.to_string_lossy();
        std::fs::write(&path, gpt_disk(ss)).unwrap();
        assert_eq!(target_disk(&dev, 2), Ok(gpt(WIN)));
        let other = if ss == 512 { 4096 } else { 512 };
        std::fs::write(&path, gpt_disk(other)).unwrap();
        let lacks = format!("{dev} has no partition table with a partition 2");
        assert_eq!(target_disk(&dev, 2), Err(lacks));
    }

    // ---- the command

    /// Bad usage gives 2; a disk that can't be read or lacks the partition
    /// gives 0.  Only what stops before NVRAM: past that, `main` would delete
    /// this machine's own entries.
    #[test]
    fn exit_codes() {
        // autorewritten
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            main(&args)
        };
        let t = TempDir::new("efidedupe-main");
        let gone = t.path().join("gone.img");
        let gone = gone.to_str().unwrap();
        let disk = t.path().join("disk.img");
        std::fs::write(&disk, gpt_disk(512)).unwrap();
        let disk = disk.to_str().unwrap();

        assert_eq!(run(&[]), 2);
        assert_eq!(run(&[gone, "1"]), 2);
        assert_eq!(run(&[gone, "1", SHIM, "--label"]), 2);
        assert_eq!(run(&[gone, "1", SHIM, "--label", ""]), 2);
        assert_eq!(run(&[gone, "1", SHIM, "--other", "y"]), 2);
        assert_eq!(run(&[gone, "1", SHIM, "--label", "y", "z"]), 2);
        assert_eq!(run(&[gone, "one", SHIM]), 2);
        assert_eq!(run(&[gone, "-1", SHIM]), 2);

        assert_eq!(run(&[gone, "1", SHIM]), 0);
        assert_eq!(run(&[gone, "1", SHIM, "--label", "Puppy Linux"]), 0);
        assert_eq!(run(&[disk, "3", SHIM]), 0);
    }
}
