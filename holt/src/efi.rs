//! UEFI state from /sys/firmware/efi: boot mode, Secure Boot, the boot
//! entries (Boot####, `BootOrder`, `BootCurrent`) with their device paths
//! decoded, and the variables boot loaders leave behind (systemd's Boot
//! Loader Interface, which Debian's GRUB and systemd-boot both set, and
//! shim's MOK variables).

use crate::bytes::{guid, hex, le16, le32, le64, sub, u8_at, utf16le};
use crate::json::{Obj, Value};
use crate::sys::Sys;

pub(crate) const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
pub(crate) const LOADER: &str = "4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
pub(crate) const SHIM: &str = "605dab50-e046-4300-abb6-3dd810dd8b23";
const EFIVARS: &str = "/sys/firmware/efi/efivars";

/// A variable's data (without its 4-byte attributes).
pub(crate) fn var(sys: &Sys, name: &str, vendor: &str) -> Option<Vec<u8>> {
    let file = sys.read_bytes(&format!("{EFIVARS}/{name}-{vendor}"))?;
    file.get(4..).map(<[u8]>::to_vec)
}

/// `LoaderEntrySelected`: the entry systemd-boot booted (`crate::sysupdate`).
pub(crate) fn loader_entry_selected(sys: &Sys) -> Option<String> {
    var_utf16(sys, "LoaderEntrySelected", LOADER)
}

/// UTF-16 string variable (systemd's `LoaderInfo` and friends); None when
/// it's empty.
fn var_utf16(sys: &Sys, name: &str, vendor: &str) -> Option<String> {
    let text = utf16le(&var(sys, name, vendor)?);
    (!text.is_empty()).then_some(text)
}

/// The first byte of one of UEFI's own variables.
fn var_u8(sys: &Sys, name: &str) -> Option<u8> {
    var(sys, name, GLOBAL)?.first().copied()
}

/// The PARTUUID of the partition that the running system's boot loader was
/// started from (`LoaderDevicePartUUID`), in lower case.  None in a source the
/// stick opened: that is the stick's.
pub(crate) fn loader_device_partuuid(sys: &Sys) -> Option<String> {
    if sys.offline_source() {
        return None;
    }
    var_utf16(sys, "LoaderDevicePartUUID", LOADER).map(|id| id.to_lowercase())
}

/// One step of a device path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Pci {
        device: u8,
        function: u8,
    },
    Acpi {
        hid: u32,
        uid: u32,
    },
    Scsi {
        target: u16,
        lun: u16,
    },
    Usb {
        port: u8,
        interface: u8,
    },
    Sata {
        port: u16,
        multiplier: u16,
        lun: u16,
    },
    Nvme {
        namespace: u32,
    },
    Mac,
    Ipv4,
    Ipv6,
    Uri(String),
    HardDrive {
        partition: u32,
        start: u64,
        size: u64,
        /// A GPT partition's GUID, or an MBR disk's signature in 8 hex digits.
        signature: String,
        /// The partition table: 1 is MBR, 2 is GPT.
        format: u8,
    },
    CdRom {
        entry: u32,
    },
    File(String),
    FvFile(String),
    Fv(String),
    Vendor {
        kind: u8,
        guid: String,
    },
    Bbs {
        device_type: u16,
        description: String,
    },
    Other {
        kind: u8,
        subtype: u8,
    },
}

/// The ACPI ids (`Node::Acpi`'s `hid`) of a PCI and a PCI Express root bridge,
/// PNP0A03 and PNP0A08.
const PCI_ROOT: u32 = 0x0a03_41d0;
const PCIE_ROOT: u32 = 0x0a08_41d0;

impl Node {
    /// The node of KIND and SUBTYPE that holds DATA.  What a node too short
    /// for its kind lacks is 0 or empty.
    fn new(kind: u8, subtype: u8, data: &[u8]) -> Self {
        // autorewritten
        match (kind, subtype) {
            (1, 1) => Self::Pci {
                function: u8_at(data, 0),
                device: u8_at(data, 1),
            },
            (2, 1) => Self::Acpi {
                hid: le32(data, 0),
                uid: le32(data, 4),
            },
            (3, 0x02) => Self::Scsi {
                target: le16(data, 0),
                lun: le16(data, 2),
            },
            (3, 0x05) => Self::Usb {
                port: u8_at(data, 0),
                interface: u8_at(data, 1),
            },
            (3, 0x0b) => Self::Mac,
            (3, 0x0c) => Self::Ipv4,
            (3, 0x0d) => Self::Ipv6,
            (3, 0x12) => Self::Sata {
                port: le16(data, 0),
                multiplier: le16(data, 2),
                lun: le16(data, 4),
            },
            (3, 0x17) => Self::Nvme {
                namespace: le32(data, 0),
            },
            (3, 0x18) => Self::Uri(String::from_utf8_lossy(data).into_owned()),
            (4, 1) => Self::HardDrive {
                partition: le32(data, 0),
                start: le64(data, 4),
                size: le64(data, 12),
                // The signature's own type, which needn't fit the table's.
                signature: match u8_at(data, 37) {
                    1 => format!("{:08x}", le32(data, 20)),
                    2 => guid(sub(data, 20, 16)),
                    _ => String::new(),
                },
                format: u8_at(data, 36),
            },
            (4, 2) => Self::CdRom {
                entry: le32(data, 0),
            },
            (4, 4) => Self::File(utf16le(data)),
            (4, 6) => Self::FvFile(guid(data)),
            (4, 7) => Self::Fv(guid(data)),
            // Not the UEFI spec's list: its media vendor node is (4, 3), an
            // `Other` here, and its (3, 4) is IEEE 1394 (RustAudit1 H3-08).
            (1 | 3, 4) | (1 | 3 | 4, 0x0a) => Self::Vendor {
                kind,
                guid: guid(data),
            },
            (5, 1) => Self::Bbs {
                device_type: le16(data, 0),
                // The node's text isn't read: dumps have always had it empty.
                description: String::new(),
            },
            _ => Self::Other { kind, subtype },
        }
    }

    /// The node as the UEFI spec writes device paths, or nearly.
    pub(crate) fn text(&self) -> String {
        // autorewritten
        match self {
            Self::Pci { device, function } => format!("Pci(0x{device:x},0x{function:x})"),
            Self::Acpi { hid: PCI_ROOT, uid } => format!("PciRoot(0x{uid:x})"),
            Self::Acpi {
                hid: PCIE_ROOT,
                uid,
            } => format!("PcieRoot(0x{uid:x})"),
            Self::Acpi { hid, uid } => format!("Acpi(0x{hid:08x},0x{uid:x})"),
            Self::Scsi { target, lun } => format!("Scsi(0x{target:x},0x{lun:x})"),
            Self::Usb { port, interface } => format!("USB(0x{port:x},0x{interface:x})"),
            Self::Sata {
                port,
                multiplier,
                lun,
            } => format!("Sata(0x{port:x},0x{multiplier:x},0x{lun:x})"),
            Self::Nvme { namespace } => format!("NVMe(0x{namespace:x})"),
            Self::Mac => "MAC()".into(),
            Self::Ipv4 => "IPv4()".into(),
            Self::Ipv6 => "IPv6()".into(),
            Self::Uri(uri) => format!("Uri({uri})"),
            Self::HardDrive {
                partition,
                start,
                size,
                signature,
                format,
            } => {
                let table = match format {
                    1 => "MBR",
                    2 => "GPT",
                    _ => "?",
                };
                format!("HD({partition},{table},{signature},0x{start:x},0x{size:x})")
            }
            Self::CdRom { entry } => format!("CDROM(0x{entry:x})"),
            Self::File(path) => format!("File({path})"),
            Self::FvFile(guid) => format!("FvFile({guid})"),
            Self::Fv(guid) => format!("Fv({guid})"),
            Self::Vendor { kind, guid } => {
                let kind = match kind {
                    1 => "Hw",
                    3 => "Msg",
                    4 => "Media",
                    _ => "",
                };
                format!("Ven{kind}({guid})")
            }
            Self::Bbs {
                device_type,
                description,
            } => format!("BBS(0x{device_type:x},{description})"),
            Self::Other { kind, subtype } => format!("Path({kind},{subtype})"),
        }
    }
}

/// The device paths in a load option's `FilePathList` (usually one; some
/// firmware writes a vendor path before the real one).
pub(crate) fn parse_device_paths(b: &[u8]) -> Vec<Vec<Node>> {
    // autorewritten
    let mut paths = Vec::new();
    let mut path = Vec::new();
    let mut rest = b;
    // Each node: its kind, its subtype, its length (these 4 bytes too), data.
    while let [kind, subtype, len_low, len_high, ..] = *rest {
        let len = usize::from(u16::from_le_bytes([len_low, len_high]));
        // A length under 4 or past the end: the nodes before it still count.
        let Some(data) = rest.get(4..len) else {
            break;
        };
        rest = &rest[len..];
        if kind != 0x7f {
            path.push(Node::new(kind, subtype, data));
        } else if !path.is_empty() {
            // The end of this instance (subtype 0x01) or of the whole path
            // (0xff): either way another path may follow.
            paths.push(std::mem::take(&mut path));
        }
    }
    if !path.is_empty() {
        paths.push(path);
    }
    paths
}

/// A boot entry's variable (`EFI_LOAD_OPTION`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoadOption {
    pub attributes: u32,
    pub description: String,
    pub paths: Vec<Vec<Node>>,
    /// How many bytes follow the paths (what the loader is passed).
    pub optional_data: usize,
}

/// The attributes (4 bytes), the paths' length (2), the description (UTF-16,
/// ended by a NUL), the paths, the optional data.
pub(crate) fn parse_load_option(b: &[u8]) -> Option<LoadOption> {
    // autorewritten
    let (header, rest) = b.split_at_checked(6)?;
    // A description that never ends is a damaged option.
    let nul = rest.chunks_exact(2).position(|unit| unit == [0, 0])?;
    let (description, rest) = rest.split_at(2 * nul + 2);
    let (paths, optional) = rest.split_at_checked(le16(header, 4).into())?;
    Some(LoadOption {
        attributes: le32(header, 0),
        description: utf16le(description),
        paths: parse_device_paths(paths),
        optional_data: optional.len(),
    })
}

impl LoadOption {
    /// The first partition any of the paths names.
    pub(crate) fn hard_drive(&self) -> Option<&Node> {
        let mut nodes = self.paths.iter().flatten();
        nodes.find(|node| matches!(node, Node::HardDrive { .. }))
    }

    /// The first file any of the paths names.
    pub(crate) fn file(&self) -> Option<&str> {
        let mut nodes = self.paths.iter().flatten();
        nodes.find_map(|node| match node {
            Node::File(path) => Some(path.as_str()),
            _ => None,
        })
    }

    /// Each path's text, its nodes joined by "/".
    pub(crate) fn text(&self) -> Vec<String> {
        self.paths
            .iter()
            .map(|path| path.iter().map(Node::text).collect::<Vec<_>>().join("/"))
            .collect()
    }
}

pub(crate) fn is_uefi(sys: &Sys) -> bool {
    sys.is_dir("/sys/firmware/efi")
}

/// The boot code kinds (`crate::bootcode`) of a BIOS loader in a disk's
/// MBR: those `crate::boot::detect_loader_on` names, a generic MBR's
/// (`windows`: ms-sys's, chaining a partition's boot sector) and one not
/// known (`unknown`: Limine's BIOS stage, say).  Not `none` (a GPT disk's
/// protective MBR) or `isohybrid`.
const BIOS_LOADER_CODES: [&str; 6] = [
    "grub2",
    "grub-legacy",
    "syslinux",
    "lilo",
    "windows",
    "unknown",
];

/// Whether the machine boots by UEFI.  On the running system: whether it
/// booted so (`is_uefi`), as always.  In a source the rescue stick opened
/// (`Sys::source`), /sys/firmware/efi says only how the stick booted, so
/// the disks say: a boot entry in NVRAM (EFI_BOOT's entries, read when the
/// stick booted by UEFI) for one of the system's ESPs (ESP_DEVS) means
/// UEFI; else boot code in a disk's MBR (MBR_CODES, (disk, kind),
/// `BIOS_LOADER_CODES`) and no ESP means BIOS, an ESP and no such code
/// UEFI; with both or neither, as the stick booted.
pub(crate) fn machine_is_uefi(
    sys: &Sys,
    efi_boot: &Value,
    mbr_codes: &[(String, String)],
    esp_devs: &[String],
) -> bool {
    let booted = is_uefi(sys);
    if !sys.offline_source() {
        return booted;
    }
    let nvram = efi_boot
        .get("entries")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter().any(|e| {
                e.at(&["partition", "device"])
                    .and_then(Value::as_str)
                    .is_some_and(|d| esp_devs.iter().any(|x| x == d))
            })
        });
    if nvram {
        return true;
    }
    let code = mbr_codes
        .iter()
        .any(|(_, k)| BIOS_LOADER_CODES.contains(&k.as_str()));
    match (code, !esp_devs.is_empty()) {
        (true, false) => false,
        (false, true) => true,
        _ => booted,
    }
}

/// EFI_BOOT (`boot_json`) as a dump in a source the stick opened keeps it:
/// what the stick's own boot set is dropped (BootCurrent; the loader
/// interface's volatile variables, LoaderInfo, LoaderDevicePartUUID,
/// LoaderImageIdentifier, LoaderEntrySelected, StubInfo; shim's runtime
/// copies, Mok*RT and the like), so nothing reads them as the system's.
/// NVRAM's persistent variables stay: the boot entries and order, and
/// what bootctl stored (LoaderEntryDefault, LoaderConfigTimeout,
/// LoaderEntryOneShot, LoaderSystemToken).  On the running system, or with
/// no boot entries read: EFI_BOOT as it is.
pub(crate) fn offline_boot(sys: &Sys, mut efi_boot: Value) -> Value {
    if !sys.offline_source() || !matches!(efi_boot, Value::Obj(_)) {
        return efi_boot;
    }
    if let Some(v) = efi_boot.get_mut("boot_current") {
        *v = Value::Null;
    }
    if let Some(li) = efi_boot.get_mut("loader_interface") {
        for k in [
            "loader_info",
            "loader_device_partuuid",
            "loader_image_identifier",
            "loader_entry_selected",
            "stub_info",
        ] {
            if let Some(v) = li.get_mut(k) {
                *v = Value::Null;
            }
        }
    }
    if let Some(Value::Arr(a)) = efi_boot.get_mut("shim_variables") {
        a.retain(|v| v.as_str().is_some_and(|s| !s.ends_with("RT")));
    }
    efi_boot
}

/// The firmware section of the system as it booted (the tests' word for
/// `firmware_json_as` on the running system).
#[cfg(test)]
pub(crate) fn firmware_json(sys: &Sys) -> Value {
    firmware_json_as(sys, is_uefi(sys))
}

/// The firmware section for a machine that boots by UEFI or not
/// (`machine_is_uefi`): on the running system, `firmware_json`'s.  For a
/// source the stick opened after booting by BIOS, a UEFI machine's
/// variables weren't readable: its mode alone.
pub(crate) fn firmware_json_as(sys: &Sys, uefi: bool) -> Value {
    if !uefi {
        return Obj::new().set("mode", "bios").build();
    }
    if !is_uefi(sys) {
        sys.warn("the rescue system booted by BIOS, so this UEFI machine's firmware variables (Secure Boot, boot entries) weren't read");
        return Obj::new()
            .set("mode", "uefi")
            .set("platform_size", Value::Null)
            .set(
                "efi_arch",
                crate::arch::efi_arch(&crate::arch::machine(sys), None),
            )
            .set("secure_boot", Value::Null)
            .set("setup_mode", Value::Null)
            .set("efivars_readable", false)
            .build();
    }
    let vars = sys.is_dir(EFIVARS) && !sys.list(EFIVARS).is_empty();
    if !vars {
        sys.warn("/sys/firmware/efi/efivars is empty or not mounted: no UEFI variables read");
    }
    Obj::new()
        .set("mode", "uefi")
        .set(
            "platform_size",
            sys.read_u64("/sys/firmware/efi/fw_platform_size"),
        )
        // UEFI's name for the firmware's architecture (x64, aa64): its
        // files' names (BOOTAA64.EFI), crate::arch.
        .set(
            "efi_arch",
            crate::arch::efi_arch(
                &crate::arch::machine(sys),
                sys.read_u64("/sys/firmware/efi/fw_platform_size"),
            ),
        )
        .set("secure_boot", var_u8(sys, "SecureBoot").map(|b| b == 1))
        .set("setup_mode", var_u8(sys, "SetupMode").map(|b| b == 1))
        .set("efivars_readable", vars)
        .build()
}

/// The boot manager's entries and the loader's own variables.
pub(crate) fn boot_json(sys: &Sys, partuuid_to_dev: &dyn Fn(&str) -> Option<String>) -> Value {
    if !is_uefi(sys) {
        return Value::Null;
    }
    let order: Vec<u16> = var(sys, "BootOrder", GLOBAL)
        .map(|b| b.chunks_exact(2).map(|c| le16(c, 0)).collect())
        .unwrap_or_default();
    let current = var(sys, "BootCurrent", GLOBAL)
        .filter(|b| b.len() >= 2)
        .map(|b| le16(&b, 0));
    let next = var(sys, "BootNext", GLOBAL)
        .filter(|b| b.len() >= 2)
        .map(|b| le16(&b, 0));
    let timeout = var(sys, "Timeout", GLOBAL)
        .filter(|b| b.len() >= 2)
        .map(|b| le16(&b, 0));
    let mut nums: Vec<u16> = sys
        .list(EFIVARS)
        .iter()
        .filter_map(|n| n.strip_suffix(&format!("-{GLOBAL}")))
        .filter_map(|n| n.strip_prefix("Boot"))
        .filter(|n| n.len() == 4 && n.chars().all(|c| c.is_ascii_hexdigit()))
        .filter_map(|n| u16::from_str_radix(n, 16).ok())
        .collect();
    nums.sort_unstable();
    let mut entries = Vec::new();
    for n in nums {
        let name = format!("Boot{n:04X}");
        let Some(raw) = var(sys, &name, GLOBAL) else {
            continue;
        };
        let mut o = Obj::new().set("number", format!("{n:04X}"));
        // The whole load option as the firmware stores it (attributes,
        // description, device path, optional data), so an entry whose
        // path isn't a plain HD/File pair can be written back as it was.
        o.put("load_option_hex", hex(&raw));
        match parse_load_option(&raw) {
            Some(lo) => {
                o.put("description", lo.description.as_str());
                o.put("active", lo.attributes & 1 != 0);
                o.put("hidden", lo.attributes & 8 != 0);
                o.put(
                    "category",
                    if lo.attributes & 0x1f00 == 0x100 {
                        "app"
                    } else {
                        "boot"
                    },
                );
                o.put("in_boot_order", order.iter().position(|&x| x == n));
                o.put("device_path", lo.text());
                if let Some(Node::HardDrive {
                    partition,
                    start,
                    size,
                    signature,
                    format,
                }) = lo.hard_drive()
                {
                    o.put(
                        "partition",
                        Obj::new()
                            .set("number", *partition)
                            .set("table", if *format == 2 { "gpt" } else { "dos" })
                            .set("uuid", signature.as_str())
                            .set("start_lba", *start)
                            .set("sectors", *size)
                            .set(
                                "device",
                                match *format {
                                    2 => partuuid_to_dev(signature),
                                    // MBR: the kernel's PARTUUID of a
                                    // primary partition, SIGNATURE-NN.  A
                                    // logical one (5 on) isn't looked up:
                                    // the firmware's and the kernel's
                                    // numbers of those needn't agree.  Nor
                                    // is a zero signature, which names no
                                    // one disk.
                                    1 if signature.len() == 8
                                        && signature != "00000000"
                                        && (1..=4).contains(partition) =>
                                    {
                                        partuuid_to_dev(&format!("{signature}-{partition:02x}"))
                                    }
                                    _ => None,
                                },
                            ),
                    );
                }
                o.put("file", lo.file());
                o.put("optional_data_bytes", lo.optional_data);
            }
            None => o.put("error", "unparsable load option"),
        }
        entries.push(o.build());
    }
    let shim_vars: Vec<String> = sys
        .list(EFIVARS)
        .iter()
        .filter_map(|n| n.strip_suffix(&format!("-{SHIM}")).map(str::to_string))
        .collect();
    Obj::new()
        .set("boot_current", current.map(|c| format!("{c:04X}")))
        .set("boot_next", next.map(|c| format!("{c:04X}")))
        .set(
            "boot_order",
            order.iter().map(|n| format!("{n:04X}")).collect::<Vec<_>>(),
        )
        .set("timeout_seconds", timeout)
        .set("entries", entries)
        .set(
            "loader_interface",
            Obj::new()
                .set("loader_info", var_utf16(sys, "LoaderInfo", LOADER))
                .set(
                    "loader_device_partuuid",
                    var_utf16(sys, "LoaderDevicePartUUID", LOADER).map(|s| s.to_lowercase()),
                )
                .set(
                    "loader_image_identifier",
                    var_utf16(sys, "LoaderImageIdentifier", LOADER),
                )
                .set(
                    "loader_entry_selected",
                    var_utf16(sys, "LoaderEntrySelected", LOADER),
                )
                .set(
                    "loader_entry_default",
                    var_utf16(sys, "LoaderEntryDefault", LOADER),
                )
                .set("stub_info", var_utf16(sys, "StubInfo", LOADER))
                // Only when set, so a dump without them is as before: the
                // hidden menu's timeout (KDE Linux's auto-hide-bootloader
                // sets it to 0), a one-shot entry, and whether systemd-boot
                // has a system token for its random seed
                // (docs/design/kde-linux.md, "dump").  None is restored.
                .set_some(
                    "loader_config_timeout",
                    var_utf16(sys, "LoaderConfigTimeout", LOADER),
                )
                .set_some(
                    "loader_entry_oneshot",
                    var_utf16(sys, "LoaderEntryOneShot", LOADER),
                )
                .set_some(
                    "loader_system_token",
                    sys.exists(&format!("{EFIVARS}/LoaderSystemToken-{LOADER}"))
                        .then_some(true),
                ),
        )
        .set("shim_variables", shim_vars)
        .build()
}

#[cfg(test)]
pub(crate) mod real {
    /// Chopin's actual variables (Debian 13, `MoreFine` S500+ firmware), with
    /// the 4-byte attribute prefix as efivarfs shows it.
    pub(crate) fn unhex(s: &str) -> Vec<u8> {
        let h: String = s.chars().filter(char::is_ascii_hexdigit).collect();
        (0..h.len() / 2)
            .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }
    pub(crate) const BOOT0000_WINDOWS: &str = "07000000 0900 0000 8c00 5700 6900 6e00 6400 6f00 7700 7300 2000 4200 6f00 6f00 7400 2000 4d00 6100 6e00 6100 6700 6500 7200 0000 0104 1400 e775 e299 a075 374b a2e6 c538 5e6c 00cb 7fff 0400 0401 2a00 0100 0000 0008 0000 0000 0000 0020 0800 0000 0000 8ec2 fcd4 1039 7648 86f2 564a 396c 6a27 0202 0404 4600 5c00 4500 4600 4900 5c00 4d00 6900 6300 7200 6f00 7300 6f00 6600 7400 5c00 4200 6f00 6f00 7400 5c00 6200 6f00 6f00 7400 6d00 6700 6600 7700 2e00 6500 6600 6900 0000 7fff 0400";
    pub(crate) const BOOT0001_SHIM: &str = "07000000 0100 0000 6200 6400 6500 6200 6900 6100 6e00 0000 0401 2a00 0100 0000 0008 0000 0000 0000 0000 1000 0000 0000 ed04 5f0b 31e7 c64a 933e 83ff 2565 7722 0202 0404 3400 5c00 4500 4600 4900 5c00 4400 4500 4200 4900 4100 4e00 5c00 5300 4800 4900 4d00 5800 3600 3400 2e00 4500 4600 4900 0000 7fff 0400";
    pub(crate) const BOOT0002_GRUB: &str = "07000000 0100 0000 6200 6400 6500 6200 6900 6100 6e00 0000 0401 2a00 0100 0000 0008 0000 0000 0000 0000 1000 0000 0000 ed04 5f0b 31e7 c64a 933e 83ff 2565 7722 0202 0404 3400 5c00 4500 4600 4900 5c00 4400 4500 4200 4900 4100 4e00 5c00 4700 5200 5500 4200 5800 3600 3400 2e00 4500 4600 4900 0000 7fff 0400 0000 424f";
    pub(crate) const BOOT0003_BBS: &str = "07000000 0100 0000 0d00 5500 4500 4600 4900 3a00 4300 4400 2f00 4400 5600 4400 2000 4400 7200 6900 7600 6500 0000 0501 0900 8100 0000 007f ff04 00";
    pub(crate) const LOADER_INFO: &str = "06000000 4700 5200 5500 4200 2000 3200 2e00 3100 3200 2d00 3900 2b00 6400 6500 6200 3100 3300 7500 3200 0000";
    pub(crate) const LOADER_PARTUUID: &str = "06000000 3000 6200 3500 6600 3000 3400 6500 6400 2d00 6500 3700 3300 3100 2d00 3400 6100 6300 3600 2d00 3900 3300 3300 6500 2d00 3800 3300 6600 6600 3200 3500 3600 3500 3700 3700 3200 3200 0000";
}

#[cfg(test)]
mod tests {
    use super::real::*;
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn real_windows_entry_has_two_paths() {
        let b = unhex(BOOT0000_WINDOWS);
        let lo = parse_load_option(&b[4..]).unwrap();
        assert_eq!(lo.description, "Windows Boot Manager");
        assert_eq!(lo.attributes, 9); // active, hidden
        assert_eq!(lo.paths.len(), 2);
        assert!(matches!(lo.paths[0][0], Node::Vendor { kind: 1, .. }));
        assert_eq!(lo.file(), Some("\\EFI\\Microsoft\\Boot\\bootmgfw.efi"));
        let Some(Node::HardDrive {
            partition,
            start,
            size,
            signature,
            format,
        }) = lo.hard_drive()
        else {
            panic!()
        };
        assert_eq!((*partition, *start, *size, *format), (1, 2048, 532_480, 2));
        assert_eq!(signature, "d4fcc28e-3910-4876-86f2-564a396c6a27");
        assert_eq!(
            lo.text()[1],
            "HD(1,GPT,d4fcc28e-3910-4876-86f2-564a396c6a27,0x800,0x82000)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)"
        );
    }

    #[test]
    fn real_debian_entries() {
        let shim = parse_load_option(&unhex(BOOT0001_SHIM)[4..]).unwrap();
        assert_eq!(shim.description, "debian");
        assert_eq!(shim.file(), Some("\\EFI\\DEBIAN\\SHIMX64.EFI"));
        assert_eq!(shim.optional_data, 0);
        let grub = parse_load_option(&unhex(BOOT0002_GRUB)[4..]).unwrap();
        assert_eq!(grub.file(), Some("\\EFI\\DEBIAN\\GRUBX64.EFI"));
        assert_eq!(grub.optional_data, 4);
        let Some(Node::HardDrive { signature, .. }) = grub.hard_drive() else {
            panic!()
        };
        assert_eq!(signature, "0b5f04ed-e731-4ac6-933e-83ff25657722");
        let bbs = parse_load_option(&unhex(BOOT0003_BBS)[4..]).unwrap();
        assert_eq!(bbs.description, "UEFI:CD/DVD Drive");
        assert_eq!(
            bbs.paths[0][0],
            Node::Bbs {
                device_type: 0x81,
                description: String::new()
            }
        );
        assert_eq!(bbs.file(), None);
        assert!(bbs.hard_drive().is_none());
    }

    #[test]
    fn device_path_nodes() {
        let mut b = Vec::new();
        let mut node = |t: u8, st: u8, d: &[u8]| {
            b.push(t);
            b.push(st);
            b.extend(((d.len() + 4) as u16).to_le_bytes());
            b.extend(d);
        };
        node(2, 1, &[0xd0, 0x41, 0x03, 0x0a, 0, 0, 0, 0]);
        node(1, 1, &[0, 0x1d]);
        node(3, 0x17, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        node(3, 0x12, &[2, 0, 0xff, 0xff, 0, 0]);
        node(3, 5, &[3, 0]);
        node(3, 2, &[1, 0, 0, 0]);
        node(3, 0x0b, &[0; 33]);
        node(3, 0x18, b"http://x/");
        node(
            4,
            2,
            &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        node(4, 6, &[0x11; 16]);
        node(9, 9, &[]);
        node(0x7f, 1, &[]);
        node(2, 1, &[0xd0, 0x41, 0x08, 0x0a, 1, 0, 0, 0]);
        node(0x7f, 0xff, &[]);
        let p = parse_device_paths(&b);
        assert_eq!(p.len(), 2);
        let t: Vec<String> = p[0].iter().map(Node::text).collect();
        assert_eq!(
            t,
            vec![
                "PciRoot(0x0)",
                "Pci(0x1d,0x0)",
                "NVMe(0x1)",
                "Sata(0x2,0xffff,0x0)",
                "USB(0x3,0x0)",
                "Scsi(0x1,0x0)",
                "MAC()",
                "Uri(http://x/)",
                "CDROM(0x1)",
                "FvFile(11111111-1111-1111-1111-111111111111)",
                "Path(9,9)"
            ]
        );
        assert_eq!(p[1][0].text(), "PcieRoot(0x1)");
        // Truncated or zero-length nodes stop the walk instead of looping.
        assert!(parse_device_paths(&[4, 4, 0, 0, 1, 2]).is_empty());
        assert!(parse_device_paths(&[4, 4, 200, 0]).is_empty());
        let mbr_hd: Vec<u8> = {
            let mut d = vec![0u8; 38];
            d[0] = 2;
            d[20..24].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
            d[36] = 1;
            d[37] = 1;
            let mut v = vec![4, 1];
            v.extend(42u16.to_le_bytes());
            v.extend(d);
            v
        };
        assert_eq!(
            parse_device_paths(&mbr_hd)[0][0].text(),
            "HD(2,MBR,1234abcd,0x0,0x0)"
        );
    }

    /// rewrite-1's fix: an entry on a dos disk, HD(N,MBR,SIGNATURE,...),
    /// names its partition by the kernel's PARTUUID SIGNATURE-NN, for a
    /// primary partition and a signature that isn't zero only.
    #[test]
    fn an_mbr_entrys_partition_is_its_partuuid() {
        let ucs2 = |s: &str| -> Vec<u8> {
            s.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        let var = |part: u32, sig: u32| {
            let file = ucs2(r"\EFI\debian\shimx64.efi");
            let mut path = vec![4u8, 1, 42, 0];
            path.extend(part.to_le_bytes());
            path.extend(2048u64.to_le_bytes());
            path.extend(1_048_576u64.to_le_bytes());
            path.extend(sig.to_le_bytes());
            path.extend([0; 12]);
            path.extend([1, 1]);
            path.extend([4, 4]);
            path.extend((file.len() as u16 + 4).to_le_bytes());
            path.extend(&file);
            path.extend([0x7f, 0xff, 4, 0]);
            let mut v = vec![7u8, 0, 0, 0, 1, 0, 0, 0];
            v.extend((path.len() as u16).to_le_bytes());
            v.extend(ucs2("debian"));
            v.extend(&path);
            v
        };
        let at = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
        let t = Tree::new("efi-mbr");
        t.file(&at("Boot0000"), var(2, 0x48e4_2272))
            .file(&at("Boot0001"), var(5, 0x48e4_2272))
            .file(&at("Boot0002"), var(1, 0))
            .file(&at("BootOrder"), [7u8, 0, 0, 0, 0, 0, 1, 0, 2, 0]);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let asked = std::cell::RefCell::new(Vec::new());
        let lookup = |u: &str| {
            asked.borrow_mut().push(u.to_string());
            match u {
                "48e42272-02" => Some("vda2".to_string()),
                "48e42272-05" => Some("vda5".to_string()),
                "00000000-01" => Some("vdz1".to_string()),
                _ => None,
            }
        };
        let b = boot_json(&s, &lookup);
        let dev = |i: &str| {
            b.at(&["entries", i, "partition", "device"])
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(dev("0").as_deref(), Some("vda2"));
        assert_eq!(dev("1"), None, "a logical partition");
        assert_eq!(dev("2"), None, "a zero signature");
        assert_eq!(*asked.borrow(), vec!["48e42272-02".to_string()]);
        assert_eq!(
            b.at(&["entries", "0", "partition", "table"])
                .and_then(Value::as_str),
            Some("dos")
        );
    }

    #[test]
    fn load_option_rejects() {
        assert!(parse_load_option(&[1, 0, 0]).is_none());
        // Description never terminated.
        assert!(parse_load_option(&[1, 0, 0, 0, 0, 0, 0x41, 0]).is_none());
        // FilePathList longer than the variable.
        assert!(parse_load_option(&[1, 0, 0, 0, 0x10, 0, 0, 0]).is_none());
    }

    fn efi_tree() -> Tree {
        let t = Tree::new("efi");
        let v = |n: &str, g: &str| format!("/sys/firmware/efi/efivars/{n}-{g}");
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&v("Boot0000", GLOBAL), unhex(BOOT0000_WINDOWS))
            .file(&v("Boot0001", GLOBAL), unhex(BOOT0001_SHIM))
            .file(&v("Boot0002", GLOBAL), unhex(BOOT0002_GRUB))
            .file(&v("Boot0003", GLOBAL), unhex(BOOT0003_BBS))
            .file(&v("Boot000A", GLOBAL), [7u8, 0, 0, 0, 1])
            .file(
                &v("BootOrder", GLOBAL),
                unhex("07000000 0100 0200 0000 0300"),
            )
            .file(&v("BootCurrent", GLOBAL), unhex("06000000 0100"))
            .file(&v("Timeout", GLOBAL), unhex("07000000 0500"))
            .file(&v("SecureBoot", GLOBAL), unhex("06000000 01"))
            .file(&v("SetupMode", GLOBAL), unhex("06000000 00"))
            .file(&v("BootXYZW", GLOBAL), [0u8; 4])
            .file(&v("LoaderInfo", LOADER), unhex(LOADER_INFO))
            .file(&v("LoaderDevicePartUUID", LOADER), unhex(LOADER_PARTUUID))
            .file(&v("MokListRT", SHIM), [0u8; 8])
            .file(&v("SbatLevelRT", SHIM), [0u8; 8]);
        t
    }

    #[test]
    fn firmware_and_boot_json() {
        let t = efi_tree();
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let fw = firmware_json(&s);
        assert_eq!(fw.get("mode").and_then(Value::as_str), Some("uefi"));
        assert_eq!(fw.get("secure_boot"), Some(&Value::Bool(true)));
        assert_eq!(fw.get("setup_mode"), Some(&Value::Bool(false)));
        assert_eq!(fw.get("platform_size").and_then(Value::as_u64), Some(64));
        // A fake system that says no machine is x86_64 (crate::arch).
        assert_eq!(fw.get("efi_arch").and_then(Value::as_str), Some("x64"));
        let lookup = |u: &str| {
            (u == "0b5f04ed-e731-4ac6-933e-83ff25657722").then(|| "nvme1n1p1".to_string())
        };
        let b = boot_json(&s, &lookup);
        assert_eq!(b.get("boot_current").and_then(Value::as_str), Some("0001"));
        assert_eq!(
            b.get("boot_order"),
            Some(&Value::from(vec!["0001", "0002", "0000", "0003"]))
        );
        assert_eq!(b.get("timeout_seconds").and_then(Value::as_u64), Some(5));
        let e = b.get("entries").unwrap().as_array().unwrap();
        assert_eq!(e.len(), 5);
        assert_eq!(
            e[1].get("file").and_then(Value::as_str),
            Some("\\EFI\\DEBIAN\\SHIMX64.EFI")
        );
        assert_eq!(
            e[1].at(&["partition", "device"]).and_then(Value::as_str),
            Some("nvme1n1p1")
        );
        assert_eq!(e[1].get("in_boot_order").and_then(Value::as_u64), Some(0));
        // The raw load option, without efivarfs' 4 attribute bytes.
        assert_eq!(
            e[1].get("load_option_hex").and_then(Value::as_str),
            Some(hex(&unhex(BOOT0001_SHIM)[4..]).as_str())
        );
        assert_eq!(
            e[4].get("load_option_hex").and_then(Value::as_str),
            Some("01")
        );
        assert!(e[0].at(&["partition", "device"]).unwrap().is_null());
        assert_eq!(e[4].get("number").and_then(Value::as_str), Some("000A"));
        assert!(e[4].get("error").is_some());
        assert!(e[4].get("in_boot_order").is_none());
        assert_eq!(
            b.at(&["loader_interface", "loader_info"])
                .and_then(Value::as_str),
            Some("GRUB 2.12-9+deb13u2")
        );
        assert_eq!(
            b.at(&["loader_interface", "loader_device_partuuid"])
                .and_then(Value::as_str),
            Some("0b5f04ed-e731-4ac6-933e-83ff25657722")
        );
        assert!(
            b.at(&["loader_interface", "loader_entry_selected"])
                .unwrap()
                .is_null()
        );
        assert_eq!(
            b.get("shim_variables"),
            Some(&Value::from(vec!["MokListRT", "SbatLevelRT"]))
        );
    }

    #[test]
    fn bios_and_empty_efivars() {
        let t = Tree::new("bios");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            firmware_json(&s).get("mode").and_then(Value::as_str),
            Some("bios")
        );
        assert_eq!(boot_json(&s, &|_| None), Value::Null);
        let t = Tree::new("efi-empty");
        t.dir("/sys/firmware/efi/efivars");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let fw = firmware_json(&s);
        assert_eq!(fw.get("efivars_readable"), Some(&Value::Bool(false)));
        assert!(fw.get("secure_boot").unwrap().is_null());
        assert_eq!(s.warnings().len(), 1);
        let b = boot_json(&s, &|_| None);
        assert_eq!(b.get("entries"), Some(&Value::Arr(vec![])));
    }

    /// A source the rescue stick opened (stick-stacks S3): the disks say
    /// how the machine boots, not how the stick booted; on the running
    /// system the same inputs give what it booted by, as before.
    #[test]
    fn machine_is_uefi_offline_by_the_disks_running_as_booted() {
        let src = || {
            Some(crate::sys::SourceChroot {
                altroot: "/mnt/bko-src".into(),
                etc_upper: None,
                ..Default::default()
            })
        };
        let lookup = |u: &str| {
            (u == "0b5f04ed-e731-4ac6-933e-83ff25657722").then(|| "nvme1n1p1".to_string())
        };
        let uefi_t = efi_tree();
        let bios_t = Tree::new("efi-bios-stick");
        let grub = vec![("vda".to_string(), "grub2".to_string())];
        let none = vec![("vda".to_string(), "none".to_string())];
        let esp = vec!["nvme1n1p1".to_string()];
        let other_esp = vec!["vda1".to_string()];
        for (t, booted) in [(&uefi_t, true), (&bios_t, false)] {
            let run = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            let off = Sys::new(t.root(), Box::new(FakeRunner::default()), false).with_source(src());
            let nv = boot_json(&run, &lookup);
            // Running: as it booted, whatever the disks hold.
            for (codes, esps) in [(&grub, &vec![]), (&none, &esp), (&grub, &esp)] {
                assert_eq!(machine_is_uefi(&run, &nv, codes, esps), booted);
            }
            assert_eq!(
                firmware_json_as(&run, booted),
                firmware_json(&run),
                "running firmware section unchanged"
            );
            // Offline: a boot entry for the system's ESP says UEFI.
            if booted {
                assert!(machine_is_uefi(&off, &nv, &grub, &esp));
                // An entry for another disk's ESP (the stick's) doesn't.
                assert!(!machine_is_uefi(&off, &nv, &grub, &[]));
            }
            // A BIOS loader in the MBR and no ESP: BIOS (rocky10-lvm
            // through a UEFI stick); an ESP and no loader: UEFI.
            assert!(!machine_is_uefi(&off, &Value::Null, &grub, &[]));
            assert!(machine_is_uefi(&off, &Value::Null, &none, &other_esp));
            // Both, or neither: as the stick booted.
            assert_eq!(
                machine_is_uefi(&off, &Value::Null, &grub, &other_esp),
                booted
            );
            assert_eq!(machine_is_uefi(&off, &Value::Null, &none, &[]), booted);
            // Boot code it doesn't name (Limine's BIOS stage, a generic
            // MBR chaining a partition's) and no ESP: BIOS; with one, as
            // the stick booted.
            for k in ["unknown", "windows"] {
                let c = vec![("vda".to_string(), k.to_string())];
                assert!(!machine_is_uefi(&off, &Value::Null, &c, &[]));
                assert_eq!(machine_is_uefi(&off, &Value::Null, &c, &other_esp), booted);
            }
        }
        // A BIOS machine read from a UEFI-booted stick: no UEFI section.
        let off =
            Sys::new(uefi_t.root(), Box::new(FakeRunner::default()), false).with_source(src());
        assert_eq!(
            firmware_json_as(&off, false),
            Obj::new().set("mode", "bios").build()
        );
        // A UEFI machine read from a BIOS-booted stick: its mode, nothing
        // read of its variables, said.
        let off =
            Sys::new(bios_t.root(), Box::new(FakeRunner::default()), false).with_source(src());
        let fw = firmware_json_as(&off, true);
        assert_eq!(fw.get("mode").and_then(Value::as_str), Some("uefi"));
        assert_eq!(fw.get("efivars_readable"), Some(&Value::Bool(false)));
        assert!(fw.get("secure_boot").unwrap().is_null());
        assert_eq!(off.warnings().len(), 1);
    }

    /// Offline, the boot entries stay and what the stick's boot set goes;
    /// on the running system EFI_BOOT is as read.
    #[test]
    fn offline_boot_keeps_nvram_drops_the_sticks_boot() {
        let t = efi_tree();
        let run = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let b = boot_json(&run, &|_| None);
        assert_eq!(offline_boot(&run, b.clone()), b);
        let off = Sys::new(t.root(), Box::new(FakeRunner::default()), false).with_source(Some(
            crate::sys::SourceChroot {
                altroot: "/mnt/bko-src".into(),
                etc_upper: None,
                ..Default::default()
            },
        ));
        let o = offline_boot(&off, b.clone());
        assert!(o.get("boot_current").unwrap().is_null());
        assert!(
            o.at(&["loader_interface", "loader_info"])
                .unwrap()
                .is_null()
        );
        assert!(
            o.at(&["loader_interface", "loader_device_partuuid"])
                .unwrap()
                .is_null()
        );
        assert_eq!(o.get("shim_variables"), Some(&Value::Arr(vec![])));
        assert_eq!(o.get("entries"), b.get("entries"));
        assert_eq!(o.get("boot_order"), b.get("boot_order"));
        assert_eq!(offline_boot(&off, Value::Null), Value::Null);
    }
}
