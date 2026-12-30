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
    use crate::load::layout::Layout;
    use crate::parttable::build::{GptSpec, write_gpt};
    use crate::sys::{FakeRunner, Runner};
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A Sculpt disk laid out as its image is (a BIOS boot partition, a
    /// 2.5 MiB FAT12 ESP holding ESP's nodes, GENODE* with ext2), with MBR
    /// boot code or none.
    fn sculpt_disk(mbr: bool, esp: &[u8]) -> Vec<u8> {
        let mut img = vec![0u8; 8 << 20];
        let spec = GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: vec![
                (
                    BIOS_BOOT,
                    "aaaaaaaa-0000-0000-0000-000000000001",
                    40,
                    140,
                    0,
                    "BIOSBOOT",
                ),
                (
                    crate::parttable::ESP,
                    "aaaaaaaa-0000-0000-0000-000000000002",
                    141,
                    5255,
                    0,
                    "GRUB2",
                ),
                (
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "aaaaaaaa-0000-0000-0000-000000000003",
                    5552,
                    16000,
                    0,
                    "GENODE*",
                ),
            ],
        };
        write_gpt(&mut img, 512, &spec);
        if mbr {
            img[..3].copy_from_slice(&[0xeb, 0x63, 0x90]);
        }
        img[141 * 512..141 * 512 + esp.len()].copy_from_slice(esp);
        let ext = crate::probe::ext::sample::image(0, 2, 1, "GENODE");
        img[5552 * 512..5552 * 512 + ext.len()].copy_from_slice(&ext);
        img
    }

    /// The dump of the disk IMG, commands run by R; with SHOWN, sysfs has it
    /// and its three partitions.
    fn dump_by(img: &[u8], shown: bool, r: impl FnOnce(&Tree) -> Box<dyn Runner>) -> Value {
        let t = Tree::new("offline");
        t.file("/dev/vdb", img);
        for n in (1..=3).filter(|_| shown) {
            t.file(
                &format!("/sys/class/block/vdb/vdb{n}/partition"),
                format!("{n}\n"),
            )
            .dir(&format!("/sys/class/block/vdb{n}"));
        }
        let sys = Sys::new(t.root(), r(&t), true);
        report(&sys, &["/dev/vdb".to_string()], "2026-12-03T00:00:00Z").unwrap()
    }

    /// The dump of `sculpt_disk`.
    fn sculpt(mbr: bool, esp: &[u8]) -> Value {
        let r = |_: &Tree| Box::new(FakeRunner::default()) as Box<dyn Runner>;
        dump_by(&sculpt_disk(mbr, esp), false, r)
    }

    fn esp(nodes: &[Node]) -> Vec<u8> {
        let g = Geometry {
            kind: Kind::Fat12,
            total: 5088,
            spc: 4,
            reserved: 1,
            fatsz: 4,
            root_entries: 512,
            first: 2,
        };
        fat(g, 1, "GRUB2", nodes)
    }

    fn loader() -> Vec<u8> {
        esp(&[dir(
            "efi",
            vec![dir("boot", vec![file("bootx64.efi", "MZ")])],
        )])
    }

    /// (`firmware.mode`, `firmware.boots`, what the plan calls it); the
    /// loader's own `firmware` says the same as the mode.
    fn firmware(v: &Value) -> (String, Vec<String>, String) {
        let l = Layout::from_json(v.clone()).unwrap();
        let mode = l.str_at(&["firmware", "mode"]).unwrap().to_string();
        assert_eq!(l.str_at(&["boot", "loader", "firmware"]), Some(&*mode));
        let boots = l
            .arr(&["firmware", "boots"])
            .iter()
            .map(|b| b.as_str().unwrap().to_string())
            .collect();
        (mode, boots, l.boots())
    }

    /// The ESP was written to (grub.cfg changed, the UEFI loader added) and
    /// the disk doesn't have that yet: the kernel writes it out when the
    /// ESP's own node is flushed, so the disk is read only then.
    #[test]
    fn an_esp_just_written_to_is_read_as_it_is_now() {
        struct Kernel {
            disk: std::path::PathBuf,
            now: Vec<u8>,
            calls: Rc<RefCell<Vec<String>>>,
        }
        impl Runner for Kernel {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                let call = format!("{prog} {}", args.join(" "));
                if call == "blockdev --flushbufs /dev/vdb2" {
                    std::fs::write(&self.disk, &self.now).unwrap();
                }
                self.calls.borrow_mut().push(call);
                Some(String::new())
            }
        }
        let grub = |cfg: &str| dir("boot", vec![dir("grub", vec![file("grub.cfg", cfg)])]);
        let old = sculpt_disk(true, &esp(&[grub("set timeout=5")]));
        let efi = dir("efi", vec![dir("boot", vec![file("bootx64.efi", "MZ")])]);
        let now = sculpt_disk(true, &esp(&[grub("set timeout=9"), efi]));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let v = dump_by(&old, true, |t| {
            Box::new(Kernel {
                disk: t.p("/dev/vdb"),
                now: now.clone(),
                calls: calls.clone(),
            })
        });
        let r = |_: &Tree| Box::new(FakeRunner::default()) as Box<dyn Runner>;
        assert_eq!(v.pretty(), dump_by(&now, false, r).pretty());
        assert_ne!(v.pretty(), dump_by(&old, false, r).pretty());
        assert_eq!(firmware(&v).1, ["bios", "uefi"]);
        let node = |n: &str| format!("blockdev --flushbufs /dev/vdb{n}");
        assert_eq!(*calls.borrow(), ["", "1", "2", "3"].map(node));

        // Without blockdev the dump says what it may lack.
        let v = dump_by(&old, true, |_| {
            Box::new(FakeRunner::default().without("blockdev"))
        });
        let w = v.get_arr("warnings").unwrap();
        let before = dump_by(&old, false, r);
        assert!(
            w[1..] == before.get_arr("warnings").unwrap()[..]
                && w[0].as_str().is_some_and(|w| w
                    .starts_with("blockdev isn't installed, so changes to the disks that weren't")),
            "{w:?}"
        );
    }

    /// What the disks boot with is read off them: Sculpt's image (GRUB in
    /// the MBR and in the ESP) both ways.
    #[test]
    fn firmware_read_off_the_disk() {
        let f = |m: &str, b: &[&str], p: &str| {
            (
                m.to_string(),
                b.iter().map(ToString::to_string).collect::<Vec<_>>(),
                p.to_string(),
            )
        };
        let v = sculpt(true, &loader());
        assert_eq!(firmware(&v), f("bios", &["bios", "uefi"], "BIOS or UEFI"));
        let ev = v.at(&["boot", "loader", "evidence"]).unwrap().compact();
        assert!(ev.contains("vdb2: EFI/BOOT/BOOTX64.EFI"), "{ev}");
        assert!(ev.contains("vdb: MBR boot code"), "{ev}");
        assert_eq!(
            firmware(&sculpt(false, &loader())),
            f("uefi", &["uefi"], "UEFI")
        );
        // An ESP with no loader, or one that's a directory, doesn't boot.
        for e in [
            esp(&[dir("efi", vec![])]),
            esp(&[dir(
                "efi",
                vec![dir("boot", vec![dir("bootx64.efi", vec![])])],
            )]),
        ] {
            assert_eq!(firmware(&sculpt(true, &e)), f("bios", &["bios"], "BIOS"));
        }
        assert_eq!(firmware(&sculpt(false, &esp(&[]))), f("bios", &[], "BIOS"));
    }

    /// A boot area with a bad sector (here past the end of an image cut
    /// short) isn't kept as if whole: the BIOS boot partition, the gap after
    /// an MBR and the ESP each say why, and the dump warns of each.
    #[test]
    fn a_boot_area_read_short_is_said() {
        let run = |img: &[u8]| {
            let t = Tree::new("offline-short");
            t.file("/dev/vdb", img);
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            report(&sys, &["/dev/vdb".to_string()], "2026-12-03T00:00:00Z").unwrap()
        };
        let warned = |v: &Value, start: &str| {
            v.get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|w| w.starts_with(start) && w.contains("refuses this layout"))
                .count()
        };
        // GENODE* first, then the two boot partitions.
        let mut img = vec![0u8; 8 << 20];
        let id = |n: u8| format!("aaaaaaaa-0000-0000-0000-{n:012}");
        let (a, b, c) = (id(1), id(2), id(3));
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "11111111-2222-3333-4444-555555555555",
                parts: vec![
                    (
                        "0fc63daf-8483-4772-8e79-3d69d8477de4",
                        &a,
                        40,
                        8000,
                        0,
                        "GENODE*",
                    ),
                    (BIOS_BOOT, &b, 8001, 8100, 0, "BIOSBOOT"),
                    (crate::parttable::ESP, &c, 8101, 13188, 0, "GRUB2"),
                ],
            },
        );
        let ext = crate::probe::ext::sample::image(0, 2, 1, "GENODE");
        img[40 * 512..40 * 512 + ext.len()].copy_from_slice(&ext);
        img[8001 * 512..8003 * 512].fill(0xa5);
        let e = loader();
        img[8101 * 512..8101 * 512 + e.len()].copy_from_slice(&e);
        let part = |v: &Value, i: &str| {
            v.at(&["storage", "disks", "0", "partitions", i])
                .unwrap()
                .clone()
        };
        let v = run(&img);
        assert_eq!(
            part(&v, "1").str_at(&["boot_code", "kind"]),
            Some("bios-boot")
        );
        assert!(part(&v, "2").get("esp_image").is_some());
        assert_eq!((warned(&v, "vdb2: "), warned(&v, "vdb3: ")), (0, 0));
        // Cut in the ESP's FAT, then in the BIOS boot partition too.
        for (sectors, bios) in [(8102, 0), (8050, 1)] {
            let v = run(&img[..sectors * 512]);
            let (p, q) = (part(&v, "1"), part(&v, "2"));
            assert_eq!(
                p.str_at(&["boot_code", "kind"]),
                Some(if bios == 1 { "unread" } else { "bios-boot" }),
                "{sectors}"
            );
            assert_eq!(p.at(&["boot_code", "error"]).is_some(), bios == 1);
            assert!(q.get("esp_image").is_none() && q.get("esp_image_error").is_some());
            assert_eq!(
                (warned(&v, "vdb2: "), warned(&v, "vdb3: ")),
                (bios, 1),
                "{sectors}"
            );
        }

        // An MBR disk beside it, cut in its gap (sectors 1-2047).
        let mut mbr = vec![0u8; 100 * 512];
        crate::parttable::build::mbr_entry(&mut mbr[..512], 0, 0x80, 0x83, 2048, 2048);
        mbr[510] = 0x55;
        mbr[511] = 0xaa;
        mbr[512..1024].fill(0xa5);
        let t = Tree::new("offline-short-gap");
        t.file("/dev/vdb", &img).file("/dev/vdc", &mbr);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let v = report(
            &sys,
            &["/dev/vdb".to_string(), "/dev/vdc".to_string()],
            "2026-12-03T00:00:00Z",
        )
        .unwrap();
        let code = v.at(&["storage", "disks", "1", "boot_code"]).unwrap();
        assert_eq!(code.get("gap_b64"), Some(&Value::Null));
        assert_eq!(
            code.str_at(&["gap_error"]),
            Some("reading stopped at byte 50688 of 1048064")
        );
        assert_eq!(warned(&v, "vdc: "), 1, "{:?}", v.get("warnings"));
    }

    /// An ESP this can't read is said, not taken for one with no loader.
    #[test]
    fn unreadable_esp_is_said() {
        let v = sculpt(true, &[0u8; 512]);
        assert_eq!(firmware(&v).1, ["bios"]);
        let w = v.get("warnings").unwrap().compact();
        assert!(w.contains("vdb2: the ESP can't be read"), "{w}");
    }

    /// An XFS whose internal log load refuses is marked too, and one bigger
    /// than its partition (load/sizes.rs `warn`), here and by the frame of a
    /// running BSD's or illumos's dump.
    #[test]
    fn an_xfs_load_refuses_is_marked() {
        let storage = |log: u64, sectors: u64| {
            let v = crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "vda", "logical_sector_size": 512, "partitions": [{{"name": "vda1", "number": 1, "type": "0x83", "start_lba": 1, "sectors": {sectors},
                    "content": {{"type": "xfs", "block_size": 4096, "blocks": 262144, "ag_count": 4, "ag_blocks": 65536, "log_blocks": {log}, "log_internal": true}}}}]}}]}}"#
            ));
            Obj::new().set("disks", v.unwrap().get("disks").cloned())
        };
        for (log, sectors, says) in [
            (16384, 2_097_152, None),
            (65530, 2_097_152, Some("has an internal log of log_blocks 65530")),
            (16384, 2_097_151, Some("is 1 GiB (1073741824 bytes), bigger than vda1 itself")),
        ] {
            let new = |name: &str| (Tree::new(name), Box::new(FakeRunner::default()));
            let (t, r) = new("other-offline-xfs-log");
            let offline = with_warnings(&Sys::new(t.root(), r, true), Obj::new().set("storage", storage(log, sectors)));
            let (t, r) = new("other-frame-xfs-log");
            let s = Sys::new(t.root(), r, true);
            // (Beside FreeBSD load makes no XFS, so refuses no log of one.)
            let running = super::super::frame(&s, super::super::Family::NetBsd, None, "x", None, "bios", storage(log, sectors), Obj::new());
            for (what, v) in [("offline", offline), ("running", running)] {
                let marks: Vec<&str> = v
                    .arr_at(&["restore_refused"])
                    .iter()
                    .filter_map(|m| m.get_str("text"))
                    .filter(|m| m.starts_with("vda1: the dump's xfs "))
                    .collect();
                assert!(
                    marks.len() == usize::from(says.is_some())
                        && marks.iter().all(|m| says.is_some_and(|s| m.contains(s))),
                    "{what}, {log}, {sectors}: {}",
                    v.compact()
                );
            }
        }
    }

    /// A layout load refuses for a number no device has gets the same mark
    /// at the dump's end as the Linux dump gives it (report.rs build_with).
    #[test]
    fn impossible_number_marked() {
        let t = Tree::new("other-offline-impossible");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let storage = |sectors: u64| {
            crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "vda", "logical_sector_size": 512, "partitions": [{{"name": "vda1", "number": 1, "type": "0x83", "start_lba": 1, "sectors": {sectors}}}]}}]}}"#
            ))
            .unwrap()
        };
        let most = 1u64 << 56;
        let v = with_warnings(&sys, Obj::new().set("storage", storage(most / 512)));
        assert!(v.get("restore_refused").is_none(), "{}", v.compact());
        let v = with_warnings(&sys, Obj::new().set("storage", storage(most / 512 + 1)));
        let w = v.get("warnings").unwrap().compact();
        assert!(
            w.contains("vda1: the layout gives sectors ")
                && w.contains("bko-holt load refuses this layout"),
            "{w}"
        );
        assert!(v.get("restore_refused").is_some());
    }
}
