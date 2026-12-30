//! `bko-holt dump --disk DEV...` on Linux: the report of a system that
//! can't run bko-holt itself, read off its disks from a Linux rescue system.
//!
//! Redox and Sculpt OS are such systems: Redox's sshd serves no logins and
//! its libc is one this doesn't build for; Sculpt OS (Genode) has no shell.
//! What's on the disks tells them: `RedoxFS` is Redox's, a GPT partition
//! named GENODE* that holds ext2 is Sculpt's.  Neither has an fstab: the
//! report makes up one line, its root filesystem's.  The Linux live systems
//! that `report` also looks for (Tiny Hat, `ZimaOS`, `EasyOS` and Puppy) have
//! modules of their own.
//!
//! Raw boot areas (a BIOS boot partition, an ESP that nothing mounts, the
//! MBR's code) are kept byte for byte, for load to write back.
//!
//! Nothing on the disks says which firmware booted the machine, but they say
//! which can: `firmware.boots` lists "bios" (there is MBR boot code) and
//! "uefi" (an ESP holds EFI/BOOT/BOOTX64.EFI, what firmware boots with no
//! NVRAM entry).  Sculpt's and Redox's images have both.  `firmware.mode`
//! keeps its one value, "uefi" only where UEFI is all the disks boot with:
//! load does the same for either, as it writes both boot areas back.

use super::{Family, Found, RawDisk, found_json, read_disk};
use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::fatfs::Volume;
use crate::json::{Obj, Value};
use crate::parttable::Table;
use crate::sys::Sys;

/// GPT's BIOS boot partition (GRUB's core, Redox's stage 2).
pub const BIOS_BOOT: &str = crate::parttable::BIOS_BOOT;

/// The EFI loader firmware boots off a disk with no NVRAM entry.
const FALLBACK: &str = "EFI/BOOT/BOOTX64.EFI";

/// The report of the system on the disks DEVS.
///
/// # Errors
/// A disk can't be opened, there's no system this knows on them, or its dump
/// is refused.
pub fn report(sys: &Sys, devs: &[String], generated: &str) -> Result<Value, String> {
    // autorewritten
    let mut seen = Seen::nothing();
    for dev in devs {
        seen.add_disk(sys, dev)?;
    }
    let Seen {
        mut disks,
        root,
        bios,
        uefi,
        evidence,
    } = seen;
    let boots = (bios, uefi);

    // Tiny Hat (crate::tinyhat), whatever else there is: read off its three
    // partitions.
    if let Some(d) = crate::tinyhat::offline(sys, &disks) {
        let v = tinyhat_report(sys, &d, disks, boots, evidence, generated);
        return unless_refused(v, crate::tinyhat::refusal);
    }
    // Redox and Sculpt OS.  The rest is looked for only without them.
    if let Some(root) = root {
        return Ok(root_report(sys, &root, disks, boots, evidence, generated));
    }
    // ZimaOS (crate::zimaos): p1-p7 raw, p8's files.  Only its fixed
    // PARTUUIDs tell it.  Before EasyOS, which is looked for on MBR disks,
    // never on ZimaOS's GPT, and before Puppy, whose look would mount
    // ZimaOS's ext4s.
    if let Some(d) = crate::zimaos::offline(sys, &mut disks) {
        // p1 is raw: no image of it as an ESP.
        let disks = drop_esp_images(disks, d.boot_device.as_slice());
        let v = crate::zimaos::report(sys, &d, disks, boots, evidence, generated);
        // Its refusals first, then whether its release is supported (1.8.x
        // only).
        let v = unless_refused(v, crate::zimaos::refusal)?;
        crate::osrel::check_supported(d.os.as_ref())?;
        return Ok(v);
    }
    // EasyOS (crate::easyos): its working partition and the FAT, whose
    // limine.conf names that.
    if let Some(d) = crate::easyos::offline(sys, &disks) {
        // The FAT is in the backup tree as files: no image of it.
        let disks = drop_esp_images(disks, &d.devices);
        let v = easyos_report(sys, &d, disks, boots, evidence, generated);
        return unless_refused(v, crate::easyos::refusal);
    }
    // Puppy (crate::puppy): its frugal install's ext4 and the ESP.
    if let Some(d) = crate::puppy::offline(sys, &disks) {
        // The ESP is in the backup tree as files: no image of it.
        let disks = drop_esp_images(disks, &d.devices);
        let v = puppy_report(sys, &d, disks, boots, evidence, generated);
        return unless_refused(v, crate::puppy::refusal);
    }
    Err("the disks hold neither RedoxFS (Redox), a GENODE partition with ext2 (Sculpt OS), ZimaOS's installer layout (its fixed PARTUUIDs), EasyOS's drive image, a Puppy Linux frugal install, nor Tiny Hat's TINYHAT: bko-holt dump --disk reads only those".into())
}

/// The report V, or why its system refuses to be dumped (REFUSAL's answer).
fn unless_refused(v: Value, refusal: fn(&Value) -> Option<String>) -> Result<Value, String> {
    refusal(&v).map_or(Ok(v), Err)
}

/// What the disks have shown so far.
struct Seen {
    /// Each disk's entry of `storage.disks`.
    disks: Vec<Value>,
    root: Option<Root>,
    /// BIOS can boot them: a disk has MBR boot code.
    bios: bool,
    /// UEFI can boot them: an ESP has the loader `FALLBACK`.
    uefi: bool,
    /// What says so, for `boot.loader.evidence`.
    evidence: Vec<String>,
}

/// The root filesystem of Redox or Sculpt OS.
struct Root {
    family: Family,
    /// Its partition's name (vda3).
    dev: String,
    fstype: String,
}

impl Seen {
    fn nothing() -> Self {
        Self {
            disks: Vec::new(),
            root: None,
            bios: false,
            uefi: false,
            evidence: vec!["read off the disks: their boot areas are kept byte for byte".into()],
        }
    }

    /// Adds the disk DEV: its table, its partitions and its boot areas.
    fn add_disk(&mut self, sys: &Sys, dev: &str) -> Result<(), String> {
        // autorewritten
        flush_disk(sys, dev);
        let src = FileSource::open_now(&sys.p(dev)).map_err(|e| format!("{dev}: {e}"))?;
        let d = RawDisk {
            name: dev.trim_start_matches("/dev/").to_string(),
            path: dev.to_string(),
            size: src.size(),
            sector: 512,
            model: None,
            serial: None,
        };
        let (table, found) = read_disk(&src, &d, &|n, _| {
            let path = crate::load::commands::part_path(&d.name, n);
            path.trim_start_matches("/dev/").to_string()
        });
        sys.warn_unread(dev, &src);
        // A Tiny Hat disk (crate::tinyhat): its ESP is in the backup tree
        // as files, and boot.tinyhat has its MBR code and gap, so neither
        // the ESP's image nor gap_b64 is kept here.
        let tinyhat = is_tinyhat(table.as_ref(), &found);
        let partitions: Vec<Value> = found
            .iter()
            .map(|f| self.add_partition(sys, &src, f, tinyhat))
            .collect();
        let boot_code = table
            .as_ref()
            .map(|t| self.add_boot_code(&src, &d.name, t, tinyhat));
        self.disks.push(
            super::disk_obj(&d, "disk", Obj::new())
                .set("partition_table", super::table_json(table.as_ref(), &d))
                .set("partitions", partitions)
                .set_some("boot_code", boot_code)
                .set("mounted_at", Vec::<String>::new())
                .build(),
        );
        Ok(())
    }

    /// The partition F of the disk SRC as the report has it, with its boot
    /// area; notes what it says of the system and of the firmware.
    fn add_partition(&mut self, sys: &Sys, src: &FileSource, f: &Found, tinyhat: bool) -> Value {
        // autorewritten
        let area = OffsetSource {
            inner: src,
            start: f.start,
            len: f.size,
        };
        let mut extra = Obj::new();
        let ty = f.field("type").unwrap_or("").to_ascii_lowercase();
        match ty.as_str() {
            BIOS_BOOT => {
                let code = super::boot_partition_obj("bios-boot", super::image_b64(&area));
                extra.put("boot_code", code);
            }
            crate::parttable::ESP | "0xef" => {
                // The ESP of ZimaOS, EasyOS or a Puppy frugal install keeps
                // its image too, until `report` knows that it is one
                // (`drop_esp_images`).
                if !tinyhat {
                    super::esp_image(src, f, &[], &mut extra);
                }
                self.note_loader(sys, &f.name, &area);
            }
            _ => {}
        }
        self.note_root(f);
        found_json(f, vec![], extra)
    }

    /// Notes whether UEFI can boot the ESP named NAME: whether it has
    /// `FALLBACK`.
    fn note_loader(&mut self, sys: &Sys, name: &str, esp: &dyn ByteSource) {
        // autorewritten
        match Volume::open(esp).and_then(|v| v.find(FALLBACK)) {
            Ok(Some(entry)) if !entry.dir => {
                self.uefi = true;
                self.evidence.push(format!("{name}: {FALLBACK}"));
            }
            Ok(_) => {}
            Err(e) => sys.warn(format!(
                "{name}: the ESP can't be read ({e}), so whether UEFI boots it isn't known"
            )),
        }
    }

    /// Notes F if it is a root filesystem.  Redox's goes before Sculpt's; of
    /// several, Redox's last counts, and Sculpt's first.
    fn note_root(&mut self, f: &Found) {
        // autorewritten
        let Some(content) = f.contents.first() else {
            return;
        };
        let genode = content.kind.starts_with("ext")
            && f.field("partlabel")
                .is_some_and(|l| l.starts_with("GENODE"));
        let family = if content.kind == "redoxfs" {
            Family::Redox
        } else if genode && self.root.is_none() {
            Family::Genode
        } else {
            return;
        };
        self.root = Some(Root {
            family,
            dev: f.name.clone(),
            fstype: content.kind.clone(),
        });
    }

    /// The `boot_code` of the disk SRC, named NAME, with the table T; notes
    /// whether BIOS can boot it.
    fn add_boot_code(&mut self, src: &FileSource, name: &str, t: &Table, tinyhat: bool) -> Obj {
        // autorewritten
        let code = t.boot_code();
        if !crate::bytes::is_zero(code) {
            self.bios = true;
            let kind = crate::bootcode::identify(code).kind;
            self.evidence
                .push(format!("{name}: MBR boot code ({kind})"));
        }
        let gap = if tinyhat { None } else { gap_b64(src, t) };
        let (image, error) = match gap.transpose() {
            Ok(image) => (image, None),
            Err(e) => (None, Some(e)),
        };
        super::boot_code_json(t)
            .set("gap_b64", image)
            .set_some("gap_error", error)
    }
}

/// The gap between the MBR and the first partition, where GRUB's core.img is
/// when there is one.  None: a GPT, no partition, or no gap.  Err: why it
/// can't be read.
fn gap_b64(src: &FileSource, t: &Table) -> Option<Result<String, String>> {
    // autorewritten
    let Table::Mbr(mbr) = t else {
        return None;
    };
    let first = mbr.parts.iter().map(|p| p.start).min()?;
    (first > 1).then(|| {
        super::image_b64(&OffsetSource {
            inner: src,
            start: 512,
            len: (first - 1) * 512,
        })
    })
}

/// The report of Redox or Sculpt OS, whose root filesystem is ROOT.
fn root_report(
    sys: &Sys,
    root: &Root,
    disks: Vec<Value>,
    (bios, uefi): (bool, bool),
    evidence: Vec<String>,
    generated: &str,
) -> Value {
    // autorewritten
    let (id, name) = match root.family {
        Family::Redox => ("redox", "Redox"),
        _ => ("sculpt", "Sculpt OS"),
    };
    let os = Obj::new()
        .set("family", root.family.name())
        .set("id", id)
        .set("version_id", Value::Null)
        .set("pretty_name", name)
        .set("read_offline", true)
        .set("architecture", "x86_64");
    let fstab_line = Obj::new()
        // The device, not the UUID: RedoxFS's newfs makes a new one.
        .set("spec", format!("/dev/{}", root.dev))
        .set("file", "/")
        .set("type", root.fstype.as_str())
        .set("options", "")
        .set("freq", 0)
        .set("passno", 0)
        .set("resolves_to", root.dev.as_str())
        .set("made_up", true);
    let storage = Obj::new()
        .set("disks", disks)
        .set("mounts", Vec::<Value>::new())
        .set("swaps", Vec::<Value>::new())
        .set("fstab", vec![fstab_line]);
    let firmware = firmware_of(bios, uefi);
    let boot = boot_section(id, firmware.0, evidence);
    whole_report(sys, generated, os, firmware, storage, boot)
}

/// Has the kernel write what the disk DEV's node and those of its partitions
/// have yet to write (`Sys::flush`): the disk is read through its own node,
/// past the page cache, and each of the nodes has a cache of its own.
fn flush_disk(sys: &Sys, dev: &str) {
    let disk = crate::zimaos::kernel_name(sys, dev);
    sys.flush(&format!("/dev/{disk}"));
    let in_sysfs = format!("/sys/class/block/{disk}");
    for entry in sys.list(&in_sysfs) {
        if sys.exists(&format!("{in_sysfs}/{entry}/partition")) {
            sys.flush(&format!("/dev/{entry}"));
        }
    }
}

/// Whether TABLE and FOUND are a Tiny Hat disk's: an MBR with its id, and
/// a TINYHAT XFS as partition 2 (`crate::tinyhat::is_tinyhat_disk`, on
/// what `read_disk` found).
fn is_tinyhat(table: Option<&Table>, found: &[Found]) -> bool {
    // autorewritten
    let Some(Table::Mbr(mbr)) = table else {
        return false;
    };
    let is_boot = |part: &Found| {
        part.number == 2
            && part.contents.first().is_some_and(|c| {
                c.kind == "xfs" && c.label.as_deref() == Some(crate::tinyhat::BOOT_LABEL)
            })
    };
    format!("{:08x}", mbr.disk_signature) == crate::tinyhat::DISK_ID && found.iter().any(is_boot)
}

/// The dump's `boot`, with its LOADER, the FIRMWARE that boots it, and the
/// EVIDENCE for that.
fn boot_section(loader: &str, firmware: &str, evidence: Vec<String>) -> Value {
    let loader = Obj::new()
        .set("name", loader)
        .set("firmware", firmware)
        .set("evidence", evidence);
    Obj::new().set("loader", loader).build()
}

/// The whole report of a system read offline, whichever it is, from its
/// sections; MODE and BOOTS are `firmware_of`'s, but for the mode where
/// Puppy has its shim.
fn whole_report(
    sys: &Sys,
    generated: &str,
    os: Obj,
    (mode, boots): (&str, Vec<String>),
    storage: Obj,
    boot: Value,
) -> Value {
    // autorewritten
    let tool = Obj::new()
        .set("name", "bko-holt")
        .set("version", env!("CARGO_PKG_VERSION"));
    let out = Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", crate::report::SCHEMA)
        .set("tool", tool)
        .set("generated", generated)
        .set("privileged", sys.privileged)
        .set("host", Obj::new().set("hostname", Value::Null))
        .set("os", os)
        .set("firmware", Obj::new().set("mode", mode).set("boots", boots))
        .set("storage", storage)
        .set("boot", boot);
    with_warnings(sys, out)
}

/// OUT, a report read offline, with all that was warned of in `warnings`,
/// and what load refuses of it in `restore_refused`.  Warned of here: its
/// boot areas (load/bootarea.rs), the filesystems bigger than their device
/// and the XFS load refuses (load/sizes.rs), the used disks its backup
/// leaves out (load/unbacked.rs), and the numbers load refuses its layout
/// for (load/layout.rs `impossible_numbers`).
fn with_warnings(sys: &Sys, out: Obj) -> Value {
    // autorewritten
    let mut out = out.build();
    crate::load::bootarea::warn(sys, &out);
    crate::load::sizes::warn(sys, &out);
    if let Some((text, accept)) = crate::load::unbacked::dump_warning(&out) {
        sys.warn_refused(text, accept);
    }
    // As report.rs's build_with does.
    if let Some(why) = crate::load::layout::impossible_numbers(&out) {
        sys.warn_refused(format!("{why}; bko-holt load refuses this layout"), None);
    }
    out.put("warnings", sys.warnings());
    if let Some(refused) = sys.restore_refused() {
        out.put("restore_refused", refused);
    }
    out
}

/// DISKS with nothing of `esp_image`'s on the partitions named in DEVICES
/// (kernel names): those of the live system found, whose ESP is in the
/// backup as files (Puppy's, `EasyOS`'s) or raw (`ZimaOS`'s).  Every other
/// ESP keeps its image, for load to write back.
fn drop_esp_images(mut disks: Vec<Value>, devices: &[String]) -> Vec<Value> {
    // autorewritten
    let dropped = [
        "esp_image",
        "esp_image_too_big",
        "esp_image_error",
        "esp_image_format",
    ];
    let partitions = disks
        .iter_mut()
        .filter_map(|disk| disk.get_mut("partitions")?.as_array_mut())
        .flatten();
    for part in partitions {
        let name = part.get_str("name");
        let ours = name.is_some_and(|name| devices.iter().any(|dev| dev == name));
        if ours && let Value::Obj(fields) = part {
            fields.retain(|(key, _)| !dropped.contains(&key.as_str()));
        }
    }
    disks
}

/// The report of a Puppy frugal install read offline: its os-release made
/// from `DISTRO_SPECS`, the ext4 and the ESP as the backup's sources (each
/// with the read-only mount a backup makes for it), boot.puppy.  No fstab:
/// Puppy's is empty.  The firmware is UEFI where the ESP has `FrugalPup`'s
/// shim (`EFI/Puppy/bootx64.efi`), which boots by its NVRAM entry, even
/// where BIOS can boot the disk too.
pub(crate) fn puppy_report(
    sys: &Sys,
    p: &crate::puppy::Dump,
    disks_json: Vec<Value>,
    (bios, uefi): (bool, bool),
    mut evidence: Vec<String>,
    generated: &str,
) -> Value {
    // autorewritten
    let names = ["ID", "VERSION_ID", "VARIANT_ID", "PRETTY_NAME"];
    let os = live_os(p.os.as_ref(), names, p.arch.as_deref());
    let shim = p.json.bool_at(&["esp", "shim"]) == Some(true);
    let (mut mode, boots) = firmware_of(bios, uefi || shim);
    if shim {
        mode = "uefi";
        evidence.push(format!("the ESP: {}", crate::puppy::SHIM));
    }
    let boot = crate::puppy::add_to_boot(boot_section("grub", mode, evidence), Some(p));
    live_report(
        sys,
        generated,
        os,
        (mode, boots),
        disks_json,
        &p.sources,
        boot,
    )
}

/// The report of `EasyOS` read offline: its os-release made from the
/// initrd's `DISTRO_SPECS`, the working partition and the FAT as the
/// backup's sources (each with the read-only mount a backup makes for it),
/// boot.easyos.  No fstab: `EasyOS` has none of its own (the merged root's is
/// easy.sfs's).  The firmware is what the disk boots with: Limine's MBR
/// code (BIOS) and the FAT's removable path (UEFI).
pub(crate) fn easyos_report(
    sys: &Sys,
    e: &crate::easyos::Dump,
    disks_json: Vec<Value>,
    (bios, uefi): (bool, bool),
    evidence: Vec<String>,
    generated: &str,
) -> Value {
    // autorewritten
    let names = ["ID", "VERSION_ID", "VERSION_CODENAME", "PRETTY_NAME"];
    let os = live_os(e.os.as_ref(), names, e.arch.as_deref());
    let firmware = firmware_of(bios, uefi);
    let boot = crate::easyos::add_to_boot(boot_section("limine", firmware.0, evidence), Some(e));
    live_report(sys, generated, os, firmware, disks_json, &e.sources, boot)
}

/// The firmware a disk boots with, for the dump's `firmware`: its `mode`,
/// "uefi" only where UEFI is all it boots with, and `boots`, each that can.
fn firmware_of(bios: bool, uefi: bool) -> (&'static str, Vec<String>) {
    let mode = if uefi && !bios { "uefi" } else { "bios" };
    let boots = [(bios, "bios"), (uefi, "uefi")]
        .into_iter()
        .filter(|(can, _)| *can)
        .map(|(_, name)| name.to_string())
        .collect();
    (mode, boots)
}

/// The report of a Tiny Hat disk read offline: os-release and the
/// architecture out of its squashfs and arch.cfg, the three roots as the
/// backup's sources (each with the read-only mount a backup makes for
/// it), boot.tinyhat.  No fstab: Tiny Hat's is comments only.
pub(crate) fn tinyhat_report(
    sys: &Sys,
    th: &crate::tinyhat::Dump,
    disks_json: Vec<Value>,
    (bios, uefi): (bool, bool),
    evidence: Vec<String>,
    generated: &str,
) -> Value {
    // autorewritten
    let names = ["ID", "ID_LIKE", "VERSION_ID", "PRETTY_NAME"];
    let os = live_os(th.os.as_ref(), names, th.arch.as_deref());
    let firmware = firmware_of(bios, uefi);
    let boot = crate::tinyhat::add_to_boot(boot_section("grub", firmware.0, evidence), Some(th));
    live_report(sys, generated, os, firmware, disks_json, &th.sources, boot)
}

/// The `os` of a live system: what its os-release has under NAMES, each
/// under the same name in small letters (null where it has none), and its
/// architecture ARCH, `x86_64` when that isn't known.
fn live_os(release: Option<&crate::osrel::OsRelease>, names: [&str; 4], arch: Option<&str>) -> Obj {
    // autorewritten
    let mut os = Obj::new();
    for name in names {
        os.put(
            &name.to_ascii_lowercase(),
            release.and_then(|r| r.get(name)),
        );
    }
    let arch = arch.unwrap_or("x86_64");
    os.set("read_offline", true)
        .set("architecture", arch)
        .set("machine", arch)
}

/// `whole_report` of a live system, whose storage is DISKS and the backup's
/// SOURCES: nothing of it is mounted, and it has no swap and no fstab.
fn live_report(
    sys: &Sys,
    generated: &str,
    os: Obj,
    firmware: (&str, Vec<String>),
    disks: Vec<Value>,
    sources: &[crate::report::BackupSource],
    boot: Value,
) -> Value {
    // autorewritten
    let sources: Vec<Value> = sources
        .iter()
        .map(crate::report::BackupSource::to_json)
        .collect();
    let storage = Obj::new()
        .set("disks", disks)
        .set("mounts", Vec::<Value>::new())
        .set("backup_sources", sources)
        .set("swaps", Vec::<Value>::new())
        .set("fstab", Vec::<Value>::new());
    whole_report(sys, generated, os, firmware, storage, boot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fatfs::Kind;
    use crate::fatfs::testimg::{Geometry, Node, dir, fat, file};
    use crate::json::parse;
    use crate::parttable::ESP;
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    use crate::probe::{ext, redoxfs, xfs};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const NOW: &str = "2026-12-03T00:00:00Z";
    const FAT: Geometry = Geometry {
        kind: Kind::Fat12,
        total: 128,
        spc: 1,
        reserved: 1,
        fatsz: 1,
        root_entries: 32,
        first: 2,
    };

    /// The partition WORD: its GPT and MBR types, its GPT name, what it holds.
    fn part(word: &str) -> (&str, u8, &str, Vec<u8>) {
        // autorewritten
        const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        let esp = |nodes: &[Node]| (ESP, 0xef, "ESP", fat(FAT, 1, "GRUB2", nodes));
        let efi_boot = |node| dir("efi", vec![dir("boot", vec![node])]);
        let loader = || efi_boot(file("bootx64.efi", "MZ"));
        let ext = |name, compat, incompat| {
            let mut img = ext::sample::image(compat, incompat, 0, "TINYHAT");
            img[1028..1032].copy_from_slice(&16u32.to_le_bytes()); // blocks: 64 KiB
            (LINUX, 0x83, name, img)
        };
        let limine = "/x\ncmdline: wkg_uuid=10111213-1415-1617-1819-1a1b1c1d1e1f wkg_dir=easyos\n";
        match word {
            "bios" => (BIOS_BOOT, 0x83, "", vec![0xa5; 512]),
            "esp" => esp(&[loader()]),
            "esp-empty" => esp(&[]),
            "esp-dir" => esp(&[efi_boot(dir("bootx64.efi", vec![]))]),
            "esp-limine" => esp(&[file("limine.conf", limine)]),
            "fat" => (LINUX, 0x0c, "", fat(FAT, 1, "GRUB2", &[loader()])),
            "redox" => (LINUX, 0x83, "GENODE", redoxfs::sample::image()),
            "genode" => ext("GENODE*", 0, 2),
            _ => match word.split_once('=').unwrap() {
                ("xfs", name) => (LINUX, 0x83, name, xfs::sample::image(name)),
                (_, name) => ext(name, 4, 0x40),
            },
        }
    }

    /// A disk by SPEC: "gpt" or an MBR's id, "code" for GRUB's in the MBR, and
    /// the partitions, 128 sectors each, the first at sector 64; "casaos-boot"
    /// in a GPT has `ZimaOS`'s PARTUUID.
    fn disk(spec: &str) -> Vec<u8> {
        // autorewritten
        let words = spec.split(' ').skip(1).filter(|word| *word != "code");
        let parts: Vec<_> = words.map(part).collect();
        let mut img = vec![0u8; (128 + parts.len() * 128) * 512];
        let mut entries = Vec::new();
        let zimaos = crate::zimaos::GUIDS[0];
        let ids = ["11111111-2222-3333-4444-555555555555", zimaos];
        let starts = (64u32..).step_by(128);
        for (n, (start, (kind, mbr_kind, name, holds))) in starts.zip(&parts).enumerate() {
            img[start as usize * 512..][..holds.len()].copy_from_slice(holds);
            mbr_entry(&mut img, n, 0, *mbr_kind, start, 128);
            let id = ids[usize::from(*name == "casaos-boot")];
            let start = u64::from(start);
            entries.push((*kind, id, start, start + 127, 0, *name));
        }
        if spec.starts_with("gpt") {
            let (disk_guid, parts) = (ids[0], entries);
            write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
        } else {
            let id = u32::from_str_radix(&spec[..8], 16).unwrap();
            img[440..444].copy_from_slice(&id.to_le_bytes());
        }
        if spec.contains(" code") {
            img[..12].copy_from_slice(b"\xeb\x63\x90GRUB Geom");
        }
        img
    }

    fn no_files() -> Sys {
        Sys::new("/nonexistent", Box::new(FakeRunner::default()), true)
    }

    fn dump_by(t: &Tree, devs: &[&str], runner: FakeRunner) -> Result<Value, String> {
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let devs: Vec<String> = devs.iter().map(ToString::to_string).collect();
        report(&sys, &devs, NOW)
    }

    /// The report of IMGS as vdb, vdc and vdd, which sysfs doesn't show.
    fn dump(imgs: &[Vec<u8>]) -> Result<Value, String> {
        let t = Tree::new("offline");
        let devs = &["/dev/vdb", "/dev/vdc", "/dev/vdd"][..imgs.len()];
        for (dev, img) in devs.iter().zip(imgs) {
            t.file(dev, img);
        }
        dump_by(&t, devs, FakeRunner::default())
    }

    fn dump_of(specs: &str) -> Result<Value, String> {
        dump(&specs.split(" | ").map(disk).collect::<Vec<_>>())
    }

    fn has(v: &Value, parts: &[&str]) {
        let text = v.compact();
        for part in parts {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    /// V is the JSON WANT, in the same order.
    fn same(v: &Value, want: &str) {
        assert_eq!(v.pretty(), parse(want).expect(want).pretty());
    }

    fn warned(v: &Value, starts: &[&str]) {
        let texts = v.arr_at(&["warnings"]);
        assert_eq!(texts.len(), starts.len(), "{texts:#?}");
        for (text, start) in texts.iter().zip(starts) {
            assert!(text.as_str().unwrap().starts_with(start), "{texts:#?}");
        }
    }

    fn same_report(v: &Value, rest: &str) {
        let start = r#"{"format": "bko-holt", "schema": 1, "tool": {"name": "bko-holt", "version": "VERSION"}, "generated": "2026-12-03T00:00:00Z", "privileged": true, "host": {"hostname": null}, "#;
        let start = start.replace("VERSION", env!("CARGO_PKG_VERSION"));
        same(v, &(start + rest + "}"));
    }

    /// Every key of a whole report, in its place.
    #[test]
    fn whole_report_of_sculpt() {
        // autorewritten
        let mut v = dump_of("gpt code bios esp genode").unwrap();
        let vdb = std::mem::replace(v.at_mut(&["storage", "disks"]).unwrap(), Value::Null);
        let parts = [
            r#"[{"name":"vdb","path":"/dev/vdb","kind":"disk","size_bytes":262144,"size":"256 KiB","logical_sector_size":512,"partition_table":{"type":"gpt","#,
            r#"},"partitions":[{"name":"vdb1","number":1,"#,
            r#","content":null,"boot_code":{"kind":"bios-boot","image_b64":"paWl"#,
            r#"paU="},"mounted_at":[]},{"name":"vdb2","#,
            r#""boot_sector_label":"GRUB2"},"esp_image":[{"offset":0,"b64":"6zyQ"#,
            r#"}],"esp_image_format":{"version":2,"kind":"fat","#,
            r#"},"mounted_at":[]},{"name":"vdb3","#,
            r#""last_mounted_on":"/"},"mounted_at":[]}],"boot_code":{"kind":"grub2","first_bytes":"eb6390475255422047656f6d00000000","code_b64":"62OQ"#,
            r#"=","gap_b64":null},"mounted_at":[]}]"#,
        ];
        has(&vdb, &parts);
        let rest = r#""os": {"family": "genode", "id": "sculpt", "version_id": null, "pretty_name": "Sculpt OS", "read_offline": true, "architecture": "x86_64"}, "firmware": {"mode": "bios", "boots": ["bios", "uefi"]},
            "storage": {"disks": null, "mounts": [], "swaps": [], "fstab": [{"spec": "/dev/vdb3", "file": "/", "type": "ext2", "options": "", "freq": 0, "passno": 0, "resolves_to": "vdb3", "made_up": true}]},
            "boot": {"loader": {"name": "sculpt", "firmware": "bios", "evidence": ["read off the disks: their boot areas are kept byte for byte", "vdb2: EFI/BOOT/BOOTX64.EFI", "vdb: MBR boot code (grub2)"]}}, "warnings": []"#;
        same_report(&v, rest);
    }

    /// The system of disks: its family, id, root (device and type), firmware's
    /// mode and what boots; or why none.  Of several roots it is Sculpt's first,
    /// Redox's last, and Redox's before Sculpt's; both go before the live
    /// systems but Tiny Hat.  Every disk's boot areas count.  A row that
    /// ends in a full stop has all that is said, any other its start.
    #[test]
    fn systems_in_the_order_looked_for() {
        // autorewritten
        let none = "the disks hold neither RedoxFS (Redox), a GENODE partition with ext2 (Sculpt OS), ZimaOS's installer layout (its fixed PARTUUIDs), EasyOS's drive image, a Puppy Linux frugal install, nor Tiny Hat's TINYHAT: bko-holt dump --disk reads only those";
        let rows = "gpt esp genode: genode sculpt /dev/vdb2 ext2 uefi uefi.
            gpt code esp genode: genode sculpt /dev/vdb2 ext2 bios bios uefi.
            gpt code esp-empty genode: genode sculpt /dev/vdb2 ext2 bios bios.
            gpt esp-dir genode: genode sculpt /dev/vdb2 ext2 bios.
            gpt ext4=GENODE: genode sculpt /dev/vdb1 ext4 bios.
            00000001 esp redox: redox redox /dev/vdb2 redoxfs uefi uefi.
            00000001 fat redox: redox redox /dev/vdb2 redoxfs bios.
            gpt ext4=x genode genode: genode sculpt /dev/vdb2 ext2 bios.
            gpt redox redox ext4=x: redox redox /dev/vdb2 redoxfs bios.
            gpt genode | gpt redox: redox redox /dev/vdc1 redoxfs bios.
            gpt redox | gpt genode: redox redox /dev/vdb1 redoxfs bios.
            gpt code | gpt genode | gpt esp: genode sculpt /dev/vdc1 ext2 bios bios uefi.
            gpt esp ext4=casaos-boot | gpt genode: genode sculpt /dev/vdc1 ext2 uefi uefi.
            00000001 esp-limine ext4=x | gpt genode: genode sculpt /dev/vdc1 ext2 bios.
            gpt esp ext4=x | gpt genode: genode sculpt /dev/vdc1 ext2 uefi uefi.
            gpt redox | 7417a700 ext4=x xfs=TINYHAT: Tiny Hat:
            gpt esp ext4=x | 00000001 esp-limine ext4=x | gpt esp ext4=casaos-boot: ZimaOS:
            gpt esp ext4=x | 00000001 esp-limine ext4=x: while looking for EasyOS's working partition:
            gpt esp ext4=x: while looking for a Puppy Linux frugal install
            gpt: NONE.
            gpt esp xfs=GENODE: NONE.
            gpt ext4=genode ext4=A-GENODE: NONE.";
        let keys = "os/family os/id storage/fstab/0/spec storage/fstab/0/type boot/loader/firmware";
        for (disks, says) in rows.lines().filter_map(|row| row.trim().split_once(": ")) {
            let said = dump_of(disks).map(|v| {
                let at = |path: &str| v.str_at(&path.split('/').collect::<Vec<_>>());
                let boots = v.arr_at(&["firmware", "boots"]).iter();
                let said = keys.split(' ').filter_map(at);
                let said: Vec<_> = said.chain(boots.filter_map(Value::as_str)).collect();
                said.join(" ")
            });
            let said = said.unwrap_or_else(|why| why);
            let says = says.replace("NONE", none);
            assert!((said.clone() + ".").starts_with(&says), "{disks}: {said}");
        }
        let v = dump_of("00000001 code redox").unwrap();
        let name = r#""pretty_name":"Redox""#;
        let loader = r#""name":"redox","firmware":"bios","evidence":["read off the disks: their boot areas are kept byte for byte","vdb: MBR boot code (grub2)"]"#;
        has(&v, &[name, loader]);
        assert_eq!(dump(&[vec![0; 65536]]), Err(none.into()));
        let no_node = dump_by(&Tree::new("offline"), &["/dev/x"], FakeRunner::default());
        assert!(no_node.unwrap_err().starts_with("/dev/x: No such file"));
    }

    /// The gap after the MBR, and areas that can't be read whole (past the end of
    /// an image cut short, a bad sector): each says why, and the report warns.
    #[test]
    fn boot_areas_whole_or_said() {
        // autorewritten
        let full: Vec<u8> = (0..100).flat_map(|n| [n; 512]).collect();
        let gap = |end: usize| format!("{:?}", crate::bytes::base64(&full[512..end * 512]));
        let cut = r#"null, "gap_error": "reading stopped at byte 14848 of 31744""#;
        let same_code = |starts: &[u32], sectors: usize, gap: &str| {
            let mut img = full[..sectors * 512].to_vec();
            for (n, start) in starts.iter().enumerate() {
                mbr_entry(&mut img, n, 0, 0x83, *start, 5);
            }
            let v = dump(&[img, disk("gpt genode")]).unwrap();
            let code = v.at(&["storage", "disks", "0", "boot_code"]).unwrap();
            let want = r#"{"kind": "none", "first_bytes": "00000000000000000000000000000000", "code_b64": null, "gap_b64": GAP}"#;
            same(code, &want.replace("GAP", gap));
        };
        same_code(&[63, 1], 100, "null");
        same_code(&[2], 100, &gap(2));
        same_code(&[80, 40, 63], 100, &gap(40));
        same_code(&[63], 30, cut);
        let img = disk("gpt genode bios esp");
        let (code, no_esp) = ("vdb2: the dump has no", "vdb3: this EFI system");
        let in_esp = r#"},"esp_image_error":"reading stopped at byte 512 of 65536","mounted_at"#;
        let unread = r#"{"kind":"unread","image_b64":null,"error":"reading stopped at byte 4096"#;
        let no_root = "vdb3: the ESP can't be read (the root directory can't be read), so whether UEFI boots it isn't known";
        let v = dump(&[img[..321 * 512].to_vec()]).unwrap();
        has(&v, &[r#""boot_code":{"kind":"bios-boot","#, in_esp]);
        warned(&v, &[no_root, no_esp]);
        let v = dump(&[img[..200 * 512].to_vec()]).unwrap();
        has(&v, &[unread]);
        warned(&v, &["vdb3: the ESP can't be read", code, no_esp]);

        let t = Tree::new("offline-bad");
        t.file("/dev/vdb", disk("gpt ext4=x genode"));
        crate::bytes::fail_read(&t.p("/dev/vdb"), 64 * 512);
        let v = dump_by(&t, &["/dev/vdb"], FakeRunner::default()).unwrap();
        warned(&v, &["/dev/vdb: can't be read at byte 32768 "]);
    }

    /// The kernel writes a changed ESP (the UEFI loader added) out only when the
    /// ESP's own node is flushed.  The report has the name given, not the node's.
    #[test]
    fn nodes_are_flushed_before_the_disk_is_read() {
        // autorewritten
        for (dev, kernel, esp) in [
            ("/dev/vdb", "vdb", "vdb1"),
            ("/dev/nvme0n1", "nvme0n1", "nvme0n1p1"),
            ("/dev/disk/by-id/x", "sdc", "disk/by-id/x1"),
        ] {
            let t = Tree::new("offline-flush");
            t.symlink(dev, &format!("../../{kernel}"));
            let node = t.p(&format!("/dev/{kernel}"));
            let _ = std::fs::remove_file(&node);
            std::fs::write(&node, disk("gpt esp-empty genode")).unwrap();
            for entry in ["a1/partition", "a10/partition", "a2/partition", "queue/x"] {
                t.file(&format!("/sys/class/block/{kernel}/{entry}"), "");
                t.file(&format!("/sys/class/block/{entry}"), "");
            }
            let flushes = [kernel, "a1", "a2", "a10"];
            let flushes = flushes.map(|n| format!("blockdev --flushbufs /dev/{n}"));
            let mut runner = FakeRunner::default();
            let calls = runner.calls.clone();
            runner.act = Some(std::rc::Rc::new(move |command, _| {
                if command.ends_with("/a10") {
                    std::fs::write(&node, disk("gpt esp genode")).unwrap();
                }
            }));
            let v = dump_by(&t, &[dev], runner).unwrap();
            assert_eq!(*calls.borrow(), flushes);
            let disk = format!(r#""name":"{}","path":"{dev}","#, &dev[5..]);
            has(&v, &[&disk, &format!(r#","{esp}: {FALLBACK}"]"#)]);
        }
    }

    /// Only the partitions named lose their ESP's image, and nothing else.
    #[test]
    fn esp_images_dropped() {
        // autorewritten
        let image = r#""esp_image": [], "esp_image_too_big": true, "esp_image_error": "e", "esp_image_format": {},"#;
        let disks = r#"[{"name": "vdb2", "esp_image": []}, {"partitions": [{KEPT "name": "vdb1", "x": 1}, 5, {LOST "name": "vdb2", "x": 1}, {KEPT "name": "vdb20"}]},
            {"partitions": [{LOST "name": "vdc1", "esp": 1}, {KEPT "x": 1}]}]"#;
        let disks = disks.replace("KEPT", image);
        let all = parse(&disks.replace("LOST", image)).unwrap();
        let named = ["vdc1", "vdb2", "vdb"].map(String::from);
        let left = drop_esp_images(all.arr_at(&[]).to_vec(), &named);
        same(&left.into(), &disks.replace("LOST", ""));
    }

    /// A Tiny Hat disk is told by its id and its second partition alone.
    #[test]
    fn tiny_hat_disk() {
        // autorewritten
        let is = |spec: &str| {
            let vdb = RawDisk {
                name: "vdb".into(),
                path: "/dev/vdb".into(),
                size: 0,
                sector: 512,
                model: None,
                serial: None,
            };
            let src = crate::bytes::MemSource(disk(spec));
            let (table, found) = read_disk(&src, &vdb, &|n, _| format!("vdb{n}"));
            is_tinyhat(table.as_ref(), &found)
        };
        assert!(is("7417a700 ext4=x xfs=TINYHAT"));
        let others = "7417a701 ext4=x xfs=TINYHAT | 7417a700 ext4=x xfs=THDATA | 7417a700 ext4=x ext4=TINYHAT | 7417a700 xfs=TINYHAT ext4=x | gpt ext4=x xfs=TINYHAT";
        for other in others.split(" | ") {
            assert!(!is(other), "{other}");
        }
    }

    /// Whole reports, with an os-release and architecture and without.  Puppy's
    /// shim makes it UEFI's, whatever else is on the disk.
    #[test]
    fn live_systems() {
        // autorewritten
        let source = |path: &str| crate::report::BackupSource {
            path: path.into(),
            from: None,
            device: None,
            fstype: "ext4".into(),
            source: "s".into(),
            subvol: None,
            mount: None,
            note: None,
        };
        let rel = "ID=i\nID_LIKE=l\nVERSION_ID=1\nVERSION_CODENAME=c\nVARIANT_ID=v\nPRETTY_NAME=p";
        macro_rules! live {
            ($of:ident, $report:ident, $rows:expr) => {
                $rows.map(|(full, shim, firmware): (bool, bool, _)| {
                    let dump = crate::$of::Dump {
                        json: Obj::new().set("esp", Obj::new().set("shim", shim)).build(),
                        sources: ["/b", "/a"].map(source).into(),
                        devices: vec![],
                        os: full.then(|| crate::osrel::parse(rel)),
                        arch: full.then(|| "i686".into()),
                        refusals: vec![],
                    };
                    let (disks, evidence) = (vec!["vdb".into()], vec!["e".into()]);
                    $report(&no_files(), &dump, disks, firmware, evidence, NOW)
                })
            };
        }
        let whole = |[full, bare]: [Value; 2], loader: &str, name: &str, os: &str| {
            let want = r#""os": {"id": "i", OS, "pretty_name": "p", "read_offline": true, "architecture": "i686", "machine": "i686"}, "firmware": {"mode": "uefi", "boots": ["uefi"]},
                "storage": {"disks": ["vdb"], "mounts": [], "backup_sources": [{"path": "/b", "from": null, "device": null, "fstype": "ext4", "source": "s", "subvol": null}, {"path": "/a", "from": null, "device": null, "fstype": "ext4", "source": "s", "subvol": null}], "swaps": [], "fstab": []},
                "boot": {"loader": {"name": "LOADER", "firmware": "uefi", "evidence": ["e"]}, "NAME": {"esp": {"shim": false}}}, "warnings": []"#;
            let want = want.replace("OS", os).replace("LOADER", loader);
            let want = want.replace("NAME", name);
            same_report(&full, &want);
            let null = |want: String, v| want.replace(&format!(": \"{v}\""), ": null");
            let want = ["i", "l", "1", "c", "v", "p"].into_iter().fold(want, null);
            let want = want.replace(r#"["uefi"]"#, r#"["bios", "uefi"]"#);
            let want = want.replace(r#": "uefi""#, r#": "bios""#);
            same_report(&bare, &want.replace("i686", "x86_64"));
        };
        let rows = [(true, false, (false, true)), (false, false, (true, true))];
        let os = r#""id_like": "l", "version_id": "1""#;
        whole(live!(tinyhat, tinyhat_report, rows), "grub", "tinyhat", os);
        let os = r#""version_id": "1", "version_codename": "c""#;
        whole(live!(easyos, easyos_report, rows), "limine", "easyos", os);
        let os = r#""version_id": "1", "variant_id": "v""#;
        whole(live!(puppy, puppy_report, rows), "grub", "puppy", os);
        let rows = [(true, true, (true, false)), (true, true, (false, false))];
        let [both, uefi] = live!(puppy, puppy_report, rows);
        let shim = r#""firmware":"uefi","evidence":["e","the ESP: EFI/Puppy/bootx64.efi"]}"#;
        has(&both, &[r#""mode":"uefi","boots":["bios","uefi"]}"#, shim]);
        has(&uefi, &[r#""mode":"uefi","boots":["uefi"]}"#, shim]);
    }

    /// In order: a boot area not read, an XFS bigger than its partition or whose
    /// internal log load refuses, and a disk not in the backup, or a number no
    /// device has.  A running BSD's dump marks the XFS and the number too.
    #[test]
    fn what_load_refuses_is_marked() {
        // autorewritten
        let json = r#"{"format": "bko-holt", "schema": 1, "os": {"id": "easyos", "version_id": "7.5.3"}, "boot": {"easyos": {"disk": "vdb", "boot_areas_error": "x"}},
            "storage": {"backup_sources": [{"device": "vdb"}], "disks": [{"name": "vdb", "partition_table": {"type": "dos"}},
            {"name": "vdc", "size_bytes": 2147483648, "content": {"type": "x"}, "logical_sector_size": 512, "partitions": [{"name": "vdc1", "number": 1, "type": "0x83", "start_lba": 1,
            "sectors": SECTORS, "content": {"type": "xfs", "block_size": 4096, "blocks": 262144, "ag_count": 4, "ag_blocks": 65536, "log_blocks": LOG, "log_internal": true}}]}]}}"#;
        let area = "EasyOS: the dump has no copy of vdb's boot areas";
        let other = "EasyOS: nothing of the backup's tree is on vdc";
        let log = "vdc1: the dump's xfs has an internal log of log_blocks 65530";
        let big = "vdc1: the dump's xfs is 1 GiB (1073741824 bytes), bigger";
        let number = "vdc1: the layout gives sectors ";
        let left_out = r#","accept":"--leave-out-disk"}]}"#;
        let refused = r#"; bko-holt load refuses this layout","accept":null}]}"#;
        for (log_blocks, sectors, starts, end) in [
            ("16384", "2097152", &[area, other][..], left_out),
            ("65530", "2097152", &[area, log, other], left_out),
            ("16384", "2097151", &[area, big, other], left_out),
            ("16384", "36028797018963969", &[area, number], refused),
        ] {
            let v = json.replace("SECTORS", sectors).replace("LOG", log_blocks);
            let v = parse(&v).unwrap();
            let fields = |v: &Value| Obj(v.as_object().unwrap().clone());
            let offline = with_warnings(&no_files(), fields(&v));
            warned(&offline, starts);
            assert_eq!(offline.arr_at(&["restore_refused"]).len(), starts.len());
            has(&offline, &[r#","accept":"--accept-empty"},"#, end]);
            // (Beside FreeBSD load makes no XFS, so refuses no log of one.)
            let storage = fields(v.get("storage").unwrap());
            let (bsd, boot) = (Family::NetBsd, Obj::new());
            let running = crate::other::frame(&no_files(), bsd, None, NOW, None, "", storage, boot);
            let own = starts.iter().filter(|start| start.starts_with("vdc1"));
            warned(&running, &own.copied().collect::<Vec<_>>());
        }
    }
}
