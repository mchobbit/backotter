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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autorewritten
    if !is_uefi(sys) {
        return Value::Null;
    }
    let order: Vec<u16> = var(sys, "BootOrder", GLOBAL)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|n| le16(n, 0))
        .collect();
    let current = var_u16(sys, "BootCurrent");
    let next = var_u16(sys, "BootNext");
    let timeout = var_u16(sys, "Timeout");
    let mut entries = Vec::new();
    for number in entry_numbers(sys) {
        if let Some(raw) = var(sys, &format!("Boot{number:04X}"), GLOBAL) {
            entries.push(entry_json(number, &raw, &order, partuuid_to_dev));
        }
    }
    Obj::new()
        .set("boot_current", current.map(four_digits))
        .set("boot_next", next.map(four_digits))
        .set(
            "boot_order",
            order.into_iter().map(four_digits).collect::<Vec<_>>(),
        )
        .set("timeout_seconds", timeout)
        .set("entries", entries)
        .set("loader_interface", loader_interface(sys))
        .set("shim_variables", names_of(sys, SHIM))
        .build()
}

/// A 16-bit number among UEFI's own variables.
fn var_u16(sys: &Sys, name: &str) -> Option<u16> {
    let data = var(sys, name, GLOBAL)?;
    (data.len() >= 2).then(|| le16(&data, 0))
}

/// A boot entry's number as its variable's name has it (`Boot001A`).
fn four_digits(number: u16) -> String {
    format!("{number:04X}")
}

/// The names of VENDOR's variables, sorted.
fn names_of(sys: &Sys, vendor: &str) -> Vec<String> {
    let suffix = format!("-{vendor}");
    sys.list(EFIVARS)
        .iter()
        .filter_map(|file| file.strip_suffix(&suffix))
        .map(str::to_string)
        .collect()
}

/// The numbers of the Boot#### variables, sorted.
fn entry_numbers(sys: &Sys) -> Vec<u16> {
    // autorewritten
    let mut numbers: Vec<u16> = names_of(sys, GLOBAL)
        .iter()
        .filter_map(|name| name.strip_prefix("Boot"))
        // from_str_radix alone would take "+123" too.
        .filter(|digits| digits.len() == 4 && digits.bytes().all(|c| c.is_ascii_hexdigit()))
        .filter_map(|digits| u16::from_str_radix(digits, 16).ok())
        .collect();
    numbers.sort_unstable();
    numbers
}

/// Boot entry NUMBER, whose variable holds RAW.
fn entry_json(
    number: u16,
    raw: &[u8],
    order: &[u16],
    partuuid_to_dev: &dyn Fn(&str) -> Option<String>,
) -> Value {
    // autorewritten
    let entry = Obj::new()
        .set("number", four_digits(number))
        // The whole load option as the firmware stores it (attributes,
        // description, device path, optional data), so an entry whose
        // path isn't a plain HD/File pair can be written back as it was.
        .set("load_option_hex", hex(raw));
    let Some(option) = parse_load_option(raw) else {
        return entry.set("error", "unparsable load option").build();
    };
    let is_app = option.attributes & 0x1f00 == 0x100;
    let partition = option
        .hard_drive()
        .and_then(|node| partition_json(node, partuuid_to_dev));
    entry
        .set("description", option.description.as_str())
        .set("active", option.attributes & 1 != 0)
        .set("hidden", option.attributes & 8 != 0)
        .set("category", if is_app { "app" } else { "boot" })
        .set("in_boot_order", order.iter().position(|&n| n == number))
        .set("device_path", option.text())
        .set_some("partition", partition)
        .set("file", option.file())
        .set("optional_data_bytes", option.optional_data)
        .build()
}

/// The partition a `HardDrive` node names, and its device here.
fn partition_json(node: &Node, partuuid_to_dev: &dyn Fn(&str) -> Option<String>) -> Option<Obj> {
    // autorewritten
    let Node::HardDrive {
        partition,
        start,
        size,
        signature,
        format,
    } = node
    else {
        return None;
    };
    // MBR: the kernel's PARTUUID of a primary partition, SIGNATURE-NN.  A
    // logical one (5 on) isn't looked up: the firmware's and the kernel's
    // numbers of those needn't agree.  Nor is a zero signature, which names
    // no one disk.
    let mbr_known = signature.len() == 8 && signature != "00000000" && (1..=4).contains(partition);
    let device = match format {
        2 => partuuid_to_dev(signature),
        1 if mbr_known => partuuid_to_dev(&format!("{signature}-{partition:02x}")),
        _ => None,
    };
    Some(
        Obj::new()
            .set("number", *partition)
            .set("table", if *format == 2 { "gpt" } else { "dos" })
            .set("uuid", signature.as_str())
            .set("start_lba", *start)
            .set("sectors", *size)
            .set("device", device),
    )
}

/// What the boot loader left by systemd's Boot Loader Interface.
fn loader_interface(sys: &Sys) -> Obj {
    // autorewritten
    let text = |name| var_utf16(sys, name, LOADER);
    Obj::new()
        .set("loader_info", text("LoaderInfo"))
        .set(
            "loader_device_partuuid",
            text("LoaderDevicePartUUID").map(|id| id.to_lowercase()),
        )
        .set("loader_image_identifier", text("LoaderImageIdentifier"))
        .set("loader_entry_selected", text("LoaderEntrySelected"))
        .set("loader_entry_default", text("LoaderEntryDefault"))
        .set("stub_info", text("StubInfo"))
        // Only when set, so a dump without them is as before: the hidden
        // menu's timeout (KDE Linux's auto-hide-bootloader sets it to 0), a
        // one-shot entry, and whether systemd-boot has a system token for
        // its random seed (docs/design/kde-linux.md, "dump").  None is
        // restored.
        .set_some("loader_config_timeout", text("LoaderConfigTimeout"))
        .set_some("loader_entry_oneshot", text("LoaderEntryOneShot"))
        .set_some(
            "loader_system_token",
            sys.exists(&format!("{EFIVARS}/LoaderSystemToken-{LOADER}"))
                .then_some(true),
        )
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
    // autorewritten
    if !sys.offline_source() {
        return efi_boot;
    }
    let of_the_sticks_boot: [&[&str]; 6] = [
        &["boot_current"],
        &["loader_interface", "loader_info"],
        &["loader_interface", "loader_device_partuuid"],
        &["loader_interface", "loader_image_identifier"],
        &["loader_interface", "loader_entry_selected"],
        &["loader_interface", "stub_info"],
    ];
    for path in of_the_sticks_boot {
        if let Some(value) = efi_boot.at_mut(path) {
            *value = Value::Null;
        }
    }
    if let Some(Value::Arr(names)) = efi_boot.get_mut("shim_variables") {
        names.retain(|name| name.as_str().is_some_and(|s| !s.ends_with("RT")));
    }
    efi_boot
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
    use crate::sys::{FakeRunner, SourceChroot};
    use crate::testutil::Tree;

    // ---- building nodes, load options and systems

    fn node(kind: u8, subtype: u8, data: &[u8]) -> Vec<u8> {
        let len = u16::try_from(4 + data.len()).unwrap();
        [&[kind, subtype], &len.to_le_bytes()[..], data].concat()
    }

    const END_INSTANCE: [u8; 4] = [0x7f, 1, 4, 0];
    const END: [u8; 4] = [0x7f, 0xff, 4, 0];

    /// The node of a 512 MiB partition at 1 MiB.  FORMAT is its table's
    /// (1 MBR, 2 GPT); `SIGNATURE_TYPE` too, but a byte of its own.
    fn hard_drive(partition: u32, format: u8, signature_type: u8, signature: [u8; 16]) -> Vec<u8> {
        let mut data = partition.to_le_bytes().to_vec();
        data.extend(2048u64.to_le_bytes());
        data.extend(1_048_576u64.to_le_bytes());
        data.extend(signature);
        data.extend([format, signature_type]);
        node(4, 1, &data)
    }

    /// `hard_drive` on a dos disk with this disk signature.
    fn mbr_partition(partition: u32, signature: u32) -> Vec<u8> {
        let mut field = [0; 16];
        field[..4].copy_from_slice(&signature.to_le_bytes());
        hard_drive(partition, 1, 1, field)
    }

    /// TEXT in UTF-16 with its NUL.
    fn utf16(text: &str) -> Vec<u8> {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect()
    }

    fn load_option(attributes: u32, description: &str, paths: &[u8], optional: &[u8]) -> Vec<u8> {
        // autorewritten
        let paths_len = u16::try_from(paths.len()).unwrap();
        [
            &attributes.to_le_bytes(),
            &paths_len.to_le_bytes()[..],
            &utf16(description),
            paths,
            optional,
        ]
        .concat()
    }

    /// Each node's text, path by path.
    fn texts(b: &[u8]) -> Vec<Vec<String>> {
        let text = |path: &Vec<Node>| path.iter().map(Node::text).collect();
        parse_device_paths(b).iter().map(text).collect()
    }

    /// Sets a variable: DATA after efivarfs' 4 attribute bytes.
    fn set(t: &Tree, name: &str, vendor: &str, data: &[u8]) {
        let file = [&[7, 0, 0, 0], data].concat();
        t.file(&format!("{EFIVARS}/{name}-{vendor}"), file);
    }

    /// The system as it runs.
    fn running(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), false)
    }

    /// The same tree as a source the rescue stick opened.
    fn offline(t: &Tree) -> Sys {
        running(t).with_source(Some(SourceChroot {
            altroot: "/mnt/bko-src".into(),
            ..Default::default()
        }))
    }

    fn no_device(_: &str) -> Option<String> {
        None
    }

    /// Chopin's ESP, which its Boot0001 and Boot0002 are on.
    fn chopins_esp(partuuid: &str) -> Option<String> {
        (partuuid == "0b5f04ed-e731-4ac6-933e-83ff25657722").then(|| "nvme1n1p1".to_string())
    }

    fn compact(v: Option<&Value>) -> String {
        v.expect("the key is there").compact()
    }

    fn efi_tree() -> Tree {
        // autorewritten
        let t = Tree::new("efi");
        let file = |name: &str, vendor: &str, hex: &str| {
            t.file(&format!("{EFIVARS}/{name}-{vendor}"), unhex(hex));
        };
        t.file("/sys/firmware/efi/fw_platform_size", "64\n");
        file("Boot0000", GLOBAL, BOOT0000_WINDOWS);
        file("Boot0001", GLOBAL, BOOT0001_SHIM);
        file("Boot0002", GLOBAL, BOOT0002_GRUB);
        file("Boot0003", GLOBAL, BOOT0003_BBS);
        file("Boot000A", GLOBAL, "07000000 01");
        file("BootOrder", GLOBAL, "07000000 0100 0200 0000 0300");
        file("BootCurrent", GLOBAL, "06000000 0100");
        file("Timeout", GLOBAL, "07000000 0500");
        file("SecureBoot", GLOBAL, "06000000 01");
        file("SetupMode", GLOBAL, "06000000 00");
        file("BootXYZW", GLOBAL, "00000000");
        file("LoaderInfo", LOADER, LOADER_INFO);
        file("LoaderDevicePartUUID", LOADER, LOADER_PARTUUID);
        file("MokListRT", SHIM, "00000000 00000000");
        file("SbatLevelRT", SHIM, "00000000 00000000");
        t
    }

    // ---- variables

    #[test]
    fn a_variable_is_what_follows_its_attributes() {
        // autorewritten
        let t = Tree::new("efi-var");
        let file = |name: &str, data: &[u8]| {
            t.file(&format!("{EFIVARS}/{name}-{GLOBAL}"), data);
        };
        file("Short", &[7, 0, 0]);
        file("Empty", &[7, 0, 0, 0]);
        file("Two", &[7, 0, 0, 0, 5, 6]);
        let s = running(&t);
        assert_eq!(var(&s, "Missing", GLOBAL), None);
        assert_eq!(var(&s, "Short", GLOBAL), None);
        assert_eq!(var(&s, "Empty", GLOBAL), Some(vec![]));
        assert_eq!(var(&s, "Two", GLOBAL), Some(vec![5, 6]));
        assert_eq!(var(&s, "Two", LOADER), None, "another vendor's");
        assert_eq!(var_u8(&s, "Empty"), None);
        assert_eq!(var_u8(&s, "Two"), Some(5));
    }

    #[test]
    fn a_text_variable_ends_at_its_nul() {
        // autorewritten
        let t = Tree::new("efi-text");
        let s = running(&t);
        let read = |data: &[u8]| {
            set(&t, "LoaderEntrySelected", LOADER, data);
            loader_entry_selected(&s)
        };
        assert_eq!(loader_entry_selected(&s), None);
        assert_eq!(read(b""), None);
        assert_eq!(read(b"\0\0a\0"), None, "empty");
        assert_eq!(read(b" \0a\0\0\0b\0").as_deref(), Some(" a"));
        assert_eq!(read(b"a\0b").as_deref(), Some("a"), "an odd last byte");
        assert_eq!(read(b"\0\xd8a\0").as_deref(), Some("\u{fffd}a"));
    }

    /// In a source the stick opened, the loader's partition is the stick's.
    #[test]
    fn the_loaders_partition_is_the_running_systems_only() {
        let t = Tree::new("efi-partuuid");
        set(&t, "LoaderDevicePartUUID", LOADER, &utf16("0B5F04ED-E731"));
        let partuuid = loader_device_partuuid(&running(&t));
        assert_eq!(partuuid.as_deref(), Some("0b5f04ed-e731"));
        assert_eq!(loader_device_partuuid(&offline(&t)), None);
    }

    // ---- device paths

    #[test]
    fn device_path_nodes() {
        // autorewritten
        let guid = [0x11; 16];
        let nodes = [
            (node(1, 1, &[2, 0x1d]), "Pci(0x1d,0x2)"),
            (
                node(2, 1, &[0xd0, 0x41, 0x03, 0x0a, 0, 0, 0, 0]),
                "PciRoot(0x0)",
            ),
            (
                node(2, 1, &[0xd0, 0x41, 0x08, 0x0a, 1, 0, 0, 0]),
                "PcieRoot(0x1)",
            ),
            (
                node(2, 1, &[0xd0, 0x41, 0x01, 0x05, 0x1f, 0, 0, 0]),
                "Acpi(0x050141d0,0x1f)",
            ),
            (node(3, 2, &[1, 0, 0x10, 0]), "Scsi(0x1,0x10)"),
            (node(3, 5, &[3, 1]), "USB(0x3,0x1)"),
            (node(3, 0x0b, &[0; 33]), "MAC()"),
            (node(3, 0x0c, &[0; 23]), "IPv4()"),
            (node(3, 0x0d, &[0; 56]), "IPv6()"),
            (
                node(3, 0x12, &[2, 0, 0xff, 0xff, 1, 0]),
                "Sata(0x2,0xffff,0x1)",
            ),
            (
                node(3, 0x17, &[1, 0, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9]),
                "NVMe(0x1)",
            ),
            (node(3, 0x18, b"http://x/"), "Uri(http://x/)"),
            (node(3, 0x18, b"x\0\xff"), "Uri(x\0\u{fffd})"),
            (node(4, 2, &[1; 20]), "CDROM(0x1010101)"),
            (node(4, 4, b"\\\0a\0\0\0b\0"), r"File(\a)"),
            (
                node(4, 6, &guid),
                "FvFile(11111111-1111-1111-1111-111111111111)",
            ),
            (
                node(4, 7, &guid),
                "Fv(11111111-1111-1111-1111-111111111111)",
            ),
            (node(9, 8, &[]), "Path(9,8)"),
        ];
        let (bytes, expected): (Vec<_>, Vec<_>) = nodes.into_iter().unzip();
        assert_eq!(texts(&bytes.concat()), [expected]);
    }

    /// The nodes taken for a vendor's.  Media's by the UEFI spec, (4, 3),
    /// isn't among them.
    #[test]
    fn vendor_nodes() {
        // autorewritten
        let guid = "11111111-1111-1111-1111-111111111111";
        for (kind, subtype, name) in [
            (1, 4, "VenHw"),
            (1, 0x0a, "VenHw"),
            (3, 4, "VenMsg"),
            (3, 0x0a, "VenMsg"),
            (4, 0x0a, "VenMedia"),
        ] {
            let b = node(kind, subtype, &[0x11; 16]);
            assert_eq!(texts(&b), [[format!("{name}({guid})")]]);
        }
        assert_eq!(texts(&node(4, 3, &[0x11; 16])), [["Path(4,3)"]]);
        assert_eq!(texts(&node(2, 4, &[0x11; 16])), [["Path(2,4)"]]);
        let other = Node::Vendor {
            kind: 2,
            guid: "g".into(),
        };
        assert_eq!(other.text(), "Ven(g)");
    }

    /// The table's kind and the signature's are bytes of their own.
    #[test]
    fn hard_drive_nodes() {
        // autorewritten
        let signature = *b"\xcd\xab\x34\x12456789abcdef";
        let text = |format, signature_type| {
            texts(&hard_drive(2, format, signature_type, signature)).concat()
        };
        assert_eq!(text(1, 1), ["HD(2,MBR,1234abcd,0x800,0x100000)"]);
        assert_eq!(
            text(2, 2),
            ["HD(2,GPT,1234abcd-3534-3736-3839-616263646566,0x800,0x100000)"]
        );
        assert_eq!(text(2, 1), ["HD(2,GPT,1234abcd,0x800,0x100000)"]);
        assert_eq!(text(0, 0), ["HD(2,?,,0x800,0x100000)"]);
    }

    /// Dumps show a BBS node without its description, whatever it says.
    #[test]
    fn a_bbs_nodes_description_is_empty() {
        let bbs = Node::Bbs {
            device_type: 0x81,
            description: String::new(),
        };
        assert_eq!(bbs.text(), "BBS(0x81,)");
        let paths = parse_device_paths(&node(5, 1, b"\x81\0\0\0CD/DVD Drive\0"));
        assert_eq!(paths, [[bbs]]);
    }

    /// What a node is too short for is 0 or empty.
    #[test]
    fn short_nodes() {
        // autorewritten
        for (b, text) in [
            (node(1, 1, &[2]), "Pci(0x0,0x2)"),
            (node(2, 1, &[1, 0, 0, 0, 1, 1, 1]), "Acpi(0x00000001,0x0)"),
            (node(3, 0x17, &[1, 1, 1]), "NVMe(0x0)"),
            (node(4, 1, &[3, 0, 0, 0, 1]), "HD(3,?,,0x0,0x0)"),
            (node(4, 4, &[]), "File()"),
            (node(4, 7, &[0x11; 15]), "Fv()"),
            (node(1, 4, &[]), "VenHw()"),
            (node(5, 1, &[1]), "BBS(0x0,)"),
        ] {
            assert_eq!(texts(&b), [[text]]);
        }
    }

    #[test]
    fn end_nodes_part_the_paths() {
        // autorewritten
        let mac = node(3, 0x0b, &[]);
        let ipv4 = node(3, 0x0c, &[]);
        let long_end = node(0x7f, 0xff, &[3, 0x0d, 4, 0]);
        // An end with nothing before it is no path.
        let b = [
            &END[..],
            &mac,
            &END_INSTANCE,
            &END,
            &ipv4,
            &mac,
            &long_end,
            &ipv4,
        ]
        .concat();
        assert_eq!(
            texts(&b),
            [vec!["MAC()"], vec!["IPv4()", "MAC()"], vec!["IPv4()"]]
        );
        assert!(texts(&[]).is_empty());
        assert!(texts(&END).is_empty());
    }

    /// Truncated or zero-length nodes stop the walk instead of looping; the
    /// nodes before one are kept.
    #[test]
    fn a_damaged_node_ends_the_walk() {
        // autorewritten
        let mac = node(3, 0x0b, &[]);
        for damaged in [
            &[4, 4, 0, 0, 1, 2][..],
            &[4, 4, 3, 0],
            &[4, 4, 200, 0],
            &[4, 4, 5, 0],
            &[4, 4, 4],
            &[0x7f],
        ] {
            assert!(texts(damaged).is_empty(), "{damaged:?}");
            let b = [&mac[..], &END, &mac, damaged].concat();
            assert_eq!(texts(&b), [["MAC()"], ["MAC()"]], "{damaged:?}");
        }
        // Nothing after it is read.
        let b = [&mac[..], &[4, 4, 0, 0], &mac].concat();
        assert_eq!(texts(&b), [["MAC()"]]);
    }

    // ---- load options

    #[test]
    fn real_windows_entry_has_two_paths() {
        // autorewritten
        let option = parse_load_option(&unhex(BOOT0000_WINDOWS)[4..]).unwrap();
        assert_eq!(option.description, "Windows Boot Manager");
        assert_eq!(option.attributes, 9); // active, hidden
        assert_eq!(option.optional_data, 0);
        assert_eq!(option.file(), Some(r"\EFI\Microsoft\Boot\bootmgfw.efi"));
        let esp = Node::HardDrive {
            partition: 1,
            start: 2048,
            size: 532_480,
            signature: "d4fcc28e-3910-4876-86f2-564a396c6a27".into(),
            format: 2,
        };
        assert_eq!(option.hard_drive(), Some(&esp));
        assert!(matches!(
            option.paths[0][..],
            [Node::Vendor { kind: 1, .. }]
        ));
        assert_eq!(
            option.text(),
            [
                "VenHw(99e275e7-75a0-4b37-a2e6-c5385e6c00cb)",
                r"HD(1,GPT,d4fcc28e-3910-4876-86f2-564a396c6a27,0x800,0x82000)/File(\EFI\Microsoft\Boot\bootmgfw.efi)",
            ]
        );
    }

    #[test]
    fn real_debian_entries() {
        // autorewritten
        let shim = parse_load_option(&unhex(BOOT0001_SHIM)[4..]).unwrap();
        assert_eq!(shim.description, "debian");
        assert_eq!(shim.file(), Some(r"\EFI\DEBIAN\SHIMX64.EFI"));
        assert_eq!(shim.optional_data, 0);

        let grub = parse_load_option(&unhex(BOOT0002_GRUB)[4..]).unwrap();
        assert_eq!(grub.file(), Some(r"\EFI\DEBIAN\GRUBX64.EFI"));
        assert_eq!(grub.optional_data, 4);
        let Some(Node::HardDrive { signature, .. }) = grub.hard_drive() else {
            panic!("no HardDrive node: {grub:?}")
        };
        assert_eq!(signature, "0b5f04ed-e731-4ac6-933e-83ff25657722");

        let bbs = parse_load_option(&unhex(BOOT0003_BBS)[4..]).unwrap();
        assert_eq!(bbs.description, "UEFI:CD/DVD Drive");
        assert_eq!(bbs.text(), ["BBS(0x81,)"]);
        assert_eq!(bbs.file(), None);
        assert_eq!(bbs.hard_drive(), None);
    }

    /// The first partition and the first file count, whichever paths they
    /// are in.
    #[test]
    fn a_load_options_first_partition_and_file() {
        // autorewritten
        let file = |path: &str| node(4, 4, &utf16(path));
        let paths = [
            file("a"),
            file("b"),
            END.to_vec(),
            mbr_partition(1, 7),
            mbr_partition(2, 7),
            file("c"),
        ]
        .concat();
        let option = parse_load_option(&load_option(1, "x", &paths, &[])).unwrap();
        assert_eq!(option.file(), Some("a"));
        assert!(matches!(
            option.hard_drive(),
            Some(Node::HardDrive { partition: 1, .. })
        ));
        assert_eq!(option.text()[0], "File(a)/File(b)");
    }

    #[test]
    fn load_option_rejects() {
        // autorewritten
        assert_eq!(parse_load_option(&[1, 0, 0]), None);
        assert_eq!(parse_load_option(&[1, 0, 0, 0, 0]), None);
        // Description never terminated.
        assert_eq!(parse_load_option(&[1, 0, 0, 0, 0, 0]), None);
        assert_eq!(parse_load_option(&[1, 0, 0, 0, 0, 0, 0x41, 0]), None);
        assert_eq!(parse_load_option(&[1, 0, 0, 0, 0, 0, 0x41, 0, 0]), None);
        // FilePathList longer than the variable.
        assert_eq!(parse_load_option(&[1, 0, 0, 0, 0x10, 0, 0, 0]), None);
        let whole = load_option(1, "x", &node(3, 0x0b, &[]), &[]);
        assert_eq!(parse_load_option(&whole[..whole.len() - 1]), None);
        // One that ends with the variable is whole.
        let option = parse_load_option(&whole).unwrap();
        assert_eq!(option.paths, [[Node::Mac]]);
        assert_eq!(option.optional_data, 0);
        // The NUL is a whole unit: U+4100 U+0041 has two zero bytes in it.
        let option = parse_load_option(&load_option(1, "\u{4100}A", &[], &[])).unwrap();
        assert_eq!(option.description, "\u{4100}A");
    }

    // ---- boot mode and firmware

    #[test]
    fn firmware_of_a_uefi_system() {
        // autorewritten
        let t = efi_tree();
        let s = running(&t);
        // A fake system that says no machine is x86_64 (crate::arch).
        assert_eq!(
            firmware_json(&s).compact(),
            r#"{"mode":"uefi","platform_size":64,"efi_arch":"x64","secure_boot":true,"setup_mode":false,"efivars_readable":true}"#
        );
        assert!(s.warnings().is_empty());

        // Only 1 is on; without a value, unknown.
        t.file("/sys/firmware/efi/fw_platform_size", "32\n");
        set(&t, "SecureBoot", GLOBAL, &[2]);
        set(&t, "SetupMode", GLOBAL, &[]);
        assert_eq!(
            firmware_json(&s).compact(),
            r#"{"mode":"uefi","platform_size":32,"efi_arch":"ia32","secure_boot":false,"setup_mode":null,"efivars_readable":true}"#
        );
    }

    #[test]
    fn bios_has_no_firmware_variables() {
        let t = Tree::new("bios");
        let s = running(&t);
        assert_eq!(firmware_json(&s).compact(), r#"{"mode":"bios"}"#);
        assert_eq!(boot_json(&s, &no_device), Value::Null);
        assert!(s.warnings().is_empty());
    }

    #[test]
    fn unreadable_efivars_are_warned_of() {
        // autorewritten
        let empty = Tree::new("efi-empty");
        empty.dir(EFIVARS);
        let missing = Tree::new("efi-no-efivars");
        missing.dir("/sys/firmware/efi");
        for t in [empty, missing] {
            let s = running(&t);
            assert_eq!(
                firmware_json(&s).compact(),
                r#"{"mode":"uefi","platform_size":null,"efi_arch":"x64","secure_boot":null,"setup_mode":null,"efivars_readable":false}"#
            );
            assert_eq!(
                s.warnings(),
                ["/sys/firmware/efi/efivars is empty or not mounted: no UEFI variables read"]
            );
            assert_eq!(
                boot_json(&s, &no_device).compact(),
                r#"{"boot_current":null,"boot_next":null,"boot_order":[],"timeout_seconds":null,"entries":[],"loader_interface":{"loader_info":null,"loader_device_partuuid":null,"loader_image_identifier":null,"loader_entry_selected":null,"loader_entry_default":null,"stub_info":null},"shim_variables":[]}"#
            );
        }
    }

    /// The machine's firmware, not the stick's: a BIOS machine read from a
    /// UEFI-booted stick has no UEFI section; a UEFI machine read from a
    /// BIOS-booted one has its mode, and that its variables weren't read is
    /// said.
    #[test]
    fn firmware_of_a_machine_booted_otherwise_than_the_stick() {
        // autorewritten
        let uefi_stick = efi_tree();
        let s = offline(&uefi_stick);
        assert_eq!(firmware_json_as(&s, false).compact(), r#"{"mode":"bios"}"#);
        assert!(s.warnings().is_empty());

        let bios_stick = Tree::new("efi-bios-stick");
        let s = offline(&bios_stick);
        assert_eq!(
            firmware_json_as(&s, true).compact(),
            r#"{"mode":"uefi","platform_size":null,"efi_arch":"x64","secure_boot":null,"setup_mode":null,"efivars_readable":false}"#
        );
        assert_eq!(
            s.warnings(),
            [
                "the rescue system booted by BIOS, so this UEFI machine's firmware variables (Secure Boot, boot entries) weren't read"
            ]
        );
    }

    /// A source the rescue stick opened (stick-stacks S3): the disks say
    /// how the machine boots, not how the stick booted; on the running
    /// system the same inputs give what it booted by.
    #[test]
    fn machine_is_uefi_offline_by_the_disks_running_as_booted() {
        // autorewritten
        let code = |kind: &str| [("vda".to_string(), kind.to_string())];
        let (grub, none) = (code("grub2"), code("none"));
        let esp = ["nvme1n1p1".to_string()];
        let other_esp = ["vda1".to_string()];
        let no_entries = Value::Null;
        for (t, booted) in [(efi_tree(), true), (Tree::new("efi-bios-stick"), false)] {
            let run = running(&t);
            let off = offline(&t);
            let nvram = boot_json(&run, &chopins_esp);
            // Running: as it booted, whatever the disks hold.
            assert_eq!(machine_is_uefi(&run, &nvram, &grub, &[]), booted);
            assert_eq!(machine_is_uefi(&run, &nvram, &none, &esp), booted);
            assert_eq!(machine_is_uefi(&run, &nvram, &grub, &esp), booted);
            assert_eq!(firmware_json_as(&run, booted), firmware_json(&run));
            // Offline: a boot entry for the system's ESP says UEFI.
            if booted {
                assert!(machine_is_uefi(&off, &nvram, &grub, &esp));
                // An entry for another disk's ESP (the stick's) doesn't.
                assert!(!machine_is_uefi(&off, &nvram, &grub, &[]));
            }
            // A BIOS loader in the MBR and no ESP: BIOS (rocky10-lvm
            // through a UEFI stick); an ESP and no loader: UEFI.  With both,
            // or neither: as the stick booted.
            // `windows` is a generic MBR chaining a partition's boot code,
            // `unknown` boot code it doesn't name (Limine's BIOS stage).
            for kind in [
                "grub2",
                "grub-legacy",
                "syslinux",
                "lilo",
                "windows",
                "unknown",
            ] {
                let loader = code(kind);
                assert!(!machine_is_uefi(&off, &no_entries, &loader, &[]));
                let both = machine_is_uefi(&off, &no_entries, &loader, &other_esp);
                assert_eq!(both, booted, "{kind}");
            }
            for kind in ["none", "isohybrid"] {
                let no_loader = code(kind);
                assert!(machine_is_uefi(&off, &no_entries, &no_loader, &other_esp));
                let neither = machine_is_uefi(&off, &no_entries, &no_loader, &[]);
                assert_eq!(neither, booted, "{kind}");
            }
        }
    }

    /// Any entry for any of the ESPs will do, and it counts for more than how
    /// the stick booted and the BIOS loader on the disk.
    #[test]
    fn an_nvram_entry_outweighs_a_bios_stick() {
        // autorewritten
        let t = Tree::new("efi-nvram");
        let entry = |dev: &str| {
            let partition = Obj::new().set("device", dev);
            Obj::new().set("partition", partition).build()
        };
        let boot = Obj::new()
            .set(
                "entries",
                vec![Obj::new().build(), entry("sda1"), entry("sdb1")],
            )
            .build();
        let grub = [("sda".to_string(), "grub2".to_string())];
        let esps = |dev: &str| ["sdz1".to_string(), dev.to_string()];
        assert!(machine_is_uefi(&offline(&t), &boot, &grub, &esps("sdb1")));
        assert!(!machine_is_uefi(&offline(&t), &boot, &grub, &esps("sdc1")));
    }

    // ---- boot entries

    #[test]
    fn boot_json_of_real_variables() {
        // autorewritten
        let t = efi_tree();
        let boot = boot_json(&running(&t), &chopins_esp);
        let keys: Vec<&str> = boot
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "boot_current",
                "boot_next",
                "boot_order",
                "timeout_seconds",
                "entries",
                "loader_interface",
                "shim_variables"
            ]
        );
        assert_eq!(boot.get_str("boot_current"), Some("0001"));
        assert!(boot.get("boot_next").unwrap().is_null());
        assert_eq!(
            compact(boot.get("boot_order")),
            r#"["0001","0002","0000","0003"]"#
        );
        assert_eq!(boot.get_u64("timeout_seconds"), Some(5));
        assert_eq!(
            compact(boot.get("loader_interface")),
            r#"{"loader_info":"GRUB 2.12-9+deb13u2","loader_device_partuuid":"0b5f04ed-e731-4ac6-933e-83ff25657722","loader_image_identifier":null,"loader_entry_selected":null,"loader_entry_default":null,"stub_info":null}"#
        );
        assert_eq!(
            compact(boot.get("shim_variables")),
            r#"["MokListRT","SbatLevelRT"]"#
        );

        let entries = boot.arr_at(&["entries"]);
        let numbers: Vec<_> = entries.iter().map(|e| e.get_str("number")).collect();
        assert_eq!(numbers, ["0000", "0001", "0002", "0003", "000A"].map(Some));
        // Another disk's partition: no device here.
        assert!(entries[0].at(&["partition", "device"]).unwrap().is_null());
        // The raw load option, without efivarfs' 4 attribute bytes.
        let shim_hex = hex(&unhex(BOOT0001_SHIM)[4..]);
        assert_eq!(
            entries[1].compact(),
            [
                r#"{"number":"0001","load_option_hex":""#,
                &shim_hex,
                r#"","description":"debian","active":true,"hidden":false,"category":"boot","in_boot_order":0,"device_path":["HD(1,GPT,0b5f04ed-e731-4ac6-933e-83ff25657722,0x800,0x100000)/File(\\EFI\\DEBIAN\\SHIMX64.EFI)"],"partition":{"number":1,"table":"gpt","uuid":"0b5f04ed-e731-4ac6-933e-83ff25657722","start_lba":2048,"sectors":1048576,"device":"nvme1n1p1"},"file":"\\EFI\\DEBIAN\\SHIMX64.EFI","optional_data_bytes":0}"#,
            ]
            .concat()
        );
        assert_eq!(entries[2].get_u64("optional_data_bytes"), Some(4));
        // No partition, no file: no key and null.
        assert_eq!(entries[3].get("partition"), None);
        assert!(entries[3].get("file").unwrap().is_null());
        assert_eq!(
            entries[4].compact(),
            r#"{"number":"000A","load_option_hex":"01","error":"unparsable load option"}"#
        );
    }

    #[test]
    fn a_boot_entrys_attributes_and_place_in_the_order() {
        // autorewritten
        let t = Tree::new("efi-attributes");
        for (name, attributes) in [
            ("Boot0000", 0),
            ("Boot0001", 1),
            ("Boot0002", 8),
            ("Boot0003", 0x100),
            ("Boot0004", 0x300),
        ] {
            set(&t, name, GLOBAL, &load_option(attributes, "x", &[], &[]));
        }
        // An entry that is there twice counts where it's first; a last odd
        // byte is dropped.
        set(&t, "BootOrder", GLOBAL, &[2, 0, 1, 0, 2, 0, 9]);
        let boot = boot_json(&running(&t), &no_device);
        assert_eq!(compact(boot.get("boot_order")), r#"["0002","0001","0002"]"#);
        let column = |key: &str| -> Vec<String> {
            let entries = boot.arr_at(&["entries"]).iter();
            entries.map(|entry| compact(entry.get(key))).collect()
        };
        assert_eq!(
            column("active"),
            ["false", "true", "false", "false", "false"]
        );
        assert_eq!(
            column("hidden"),
            ["false", "false", "true", "false", "false"]
        );
        let boot_or_app = [
            r#""boot""#,
            r#""boot""#,
            r#""boot""#,
            r#""app""#,
            r#""boot""#,
        ];
        assert_eq!(column("category"), boot_or_app);
        assert_eq!(column("in_boot_order"), ["null", "1", "0", "null", "null"]);
    }

    #[test]
    fn boot_numbers_need_two_bytes() {
        // autorewritten
        let t = Tree::new("efi-numbers");
        let s = running(&t);
        for (data, number, seconds) in [
            (&[][..], "null", "null"),
            (&[0x1a], "null", "null"),
            (&[0x1a, 0], r#""001A""#, "26"),
            (&[0x1a, 0, 1], r#""001A""#, "26"),
        ] {
            for name in ["BootCurrent", "BootNext", "Timeout"] {
                set(&t, name, GLOBAL, data);
            }
            let boot = boot_json(&s, &no_device);
            assert_eq!(compact(boot.get("boot_current")), number);
            assert_eq!(compact(boot.get("boot_next")), number);
            assert_eq!(compact(boot.get("timeout_seconds")), seconds);
        }
        // Each is its own variable's.
        set(&t, "BootNext", GLOBAL, &[2, 0]);
        set(&t, "Timeout", GLOBAL, &[3, 0]);
        let boot = boot_json(&s, &no_device);
        assert_eq!(boot.get_str("boot_current"), Some("001A"));
        assert_eq!(boot.get_str("boot_next"), Some("0002"));
        assert_eq!(boot.get_u64("timeout_seconds"), Some(3));
    }

    /// Which files are boot entries: Boot and four hex digits, read by the
    /// upper-case name that UEFI gives them.
    #[test]
    fn boot_entry_names() {
        // autorewritten
        let t = Tree::new("efi-names");
        for name in [
            "Boot0123",
            "Boot00FF",
            "Boot000b",
            "Boot+123",
            "Boot123",
            "Boot00123",
            "BootOrder",
            "Boot00é",
            "boot0001",
            "XBoot0001",
        ] {
            set(&t, name, GLOBAL, &[]);
        }
        set(&t, "Boot0002", LOADER, &[]);
        // Not even the attributes are there.
        t.file(&format!("{EFIVARS}/Boot0003-{GLOBAL}"), [7, 0, 0]);
        let entries = |t: &Tree| compact(boot_json(&running(t), &no_device).get("entries"));
        let entry = |number: &str| {
            format!(
                r#"{{"number":"{number}","load_option_hex":"","error":"unparsable load option"}}"#
            )
        };
        assert_eq!(
            entries(&t),
            format!("[{},{}]", entry("00FF"), entry("0123"))
        );
        // Beside the upper-case name, the lower-case one is it once more.
        set(&t, "Boot000B", GLOBAL, &[]);
        assert_eq!(
            entries(&t),
            format!(
                "[{},{},{},{}]",
                entry("000B"),
                entry("000B"),
                entry("00FF"),
                entry("0123")
            )
        );
    }

    /// rewrite-1's fix: an entry on a dos disk, HD(N,MBR,SIGNATURE,...),
    /// names its partition by the kernel's PARTUUID SIGNATURE-NN, for a
    /// primary partition and a signature that isn't zero only.
    #[test]
    fn an_mbr_entrys_partition_is_its_partuuid() {
        // autorewritten
        let t = Tree::new("efi-mbr");
        let guid = [0x11; 16];
        for (name, partition) in [
            ("Boot0000", mbr_partition(2, 0x48e4_2272)),
            ("Boot0001", mbr_partition(5, 0x48e4_2272)),
            ("Boot0002", mbr_partition(1, 0)),
            ("Boot0003", mbr_partition(0, 0x48e4_2272)),
            ("Boot0004", mbr_partition(4, 0x0000_000a)),
            ("Boot0005", hard_drive(1, 1, 2, guid)),
            ("Boot0006", hard_drive(9, 2, 2, guid)),
            ("Boot0007", hard_drive(1, 2, 0, guid)),
            ("Boot0008", hard_drive(1, 0, 1, guid)),
        ] {
            let file = node(4, 4, &utf16(r"\EFI\debian\shimx64.efi"));
            let paths = [&partition[..], &file, &END].concat();
            set(&t, name, GLOBAL, &load_option(1, "debian", &paths, &[]));
        }
        let asked = std::cell::RefCell::new(Vec::new());
        let lookup = |partuuid: &str| {
            asked.borrow_mut().push(partuuid.to_string());
            Some(format!("dev of {partuuid}"))
        };
        let boot = boot_json(&running(&t), &lookup);
        let partition = |entry: usize| boot.arr_at(&["entries"])[entry].get("partition").unwrap();
        let device = |entry: usize| partition(entry).get("device").unwrap().as_str();
        assert_eq!(
            partition(0).compact(),
            r#"{"number":2,"table":"dos","uuid":"48e42272","start_lba":2048,"sectors":1048576,"device":"dev of 48e42272-02"}"#
        );
        assert_eq!(device(1), None, "a logical partition");
        assert_eq!(device(2), None, "a zero signature");
        assert_eq!(device(3), None, "no partition's number");
        assert_eq!(device(4), Some("dev of 0000000a-04"));
        assert_eq!(device(5), None, "a GUID on a dos disk");
        assert_eq!(
            device(6),
            Some("dev of 11111111-1111-1111-1111-111111111111")
        );
        assert_eq!(device(7), Some("dev of "), "GPT, no signature");
        assert_eq!(device(8), None, "neither table");
        assert_eq!(partition(8).get_str("table"), Some("dos"));
        assert_eq!(
            *asked.borrow(),
            [
                "48e42272-02",
                "0000000a-04",
                "11111111-1111-1111-1111-111111111111",
                ""
            ]
        );
    }

    /// Every variable the loader leaves, each in its own key: what
    /// `loader_interface_tree`'s systems have.
    const LOADER_INTERFACE: &str = r#"{"loader_info":"info","loader_device_partuuid":"partuuid","loader_image_identifier":"Image","loader_entry_selected":"Selected","loader_entry_default":"Default","stub_info":"Stub","loader_config_timeout":"0","loader_entry_oneshot":"Oneshot","loader_system_token":true}"#;

    fn loader_interface_tree() -> Tree {
        // autorewritten
        let t = Tree::new("efi-loader");
        for (name, text) in [
            ("LoaderInfo", "info"),
            ("LoaderDevicePartUUID", "PartUUID"),
            ("LoaderImageIdentifier", "Image"),
            ("LoaderEntrySelected", "Selected"),
            ("LoaderEntryDefault", "Default"),
            ("StubInfo", "Stub"),
            ("LoaderConfigTimeout", "0"),
            ("LoaderEntryOneShot", "Oneshot"),
        ] {
            set(&t, name, LOADER, &utf16(text));
        }
        // A token is there or not; what's in it isn't read.
        t.file(&format!("{EFIVARS}/LoaderSystemToken-{LOADER}"), "");
        t
    }

    #[test]
    fn the_loaders_variables() {
        let t = loader_interface_tree();
        for s in [running(&t), offline(&t)] {
            let boot = boot_json(&s, &no_device);
            assert_eq!(compact(boot.get("loader_interface")), LOADER_INTERFACE);
        }
    }

    /// Offline, NVRAM's own stays and what the stick's boot set goes; on the
    /// running system EFI_BOOT is as read.
    #[test]
    fn offline_boot_keeps_nvram_drops_the_sticks_boot() {
        // autorewritten
        let t = loader_interface_tree();
        for name in ["BootOrder", "BootCurrent", "BootNext", "Timeout"] {
            set(&t, name, GLOBAL, &[1, 0]);
        }
        set(&t, "Boot0001", GLOBAL, &unhex(BOOT0001_SHIM)[4..]);
        for name in ["MokListRT", "MokList", "SbatLevelRT", "MokRTx", "Mokrt"] {
            set(&t, name, SHIM, &[]);
        }
        let read = boot_json(&running(&t), &no_device);
        assert_eq!(offline_boot(&running(&t), read.clone()), read);

        let kept = offline_boot(&offline(&t), read.clone());
        assert!(kept.get("boot_current").unwrap().is_null());
        for key in ["boot_next", "boot_order", "timeout_seconds", "entries"] {
            assert!(!read.get(key).unwrap().is_null(), "{key}");
            assert_eq!(kept.get(key), read.get(key), "{key}");
        }
        assert_eq!(
            compact(kept.get("loader_interface")),
            r#"{"loader_info":null,"loader_device_partuuid":null,"loader_image_identifier":null,"loader_entry_selected":null,"loader_entry_default":"Default","stub_info":null,"loader_config_timeout":"0","loader_entry_oneshot":"Oneshot","loader_system_token":true}"#
        );
        assert_eq!(
            compact(kept.get("shim_variables")),
            r#"["MokList","MokRTx","Mokrt"]"#
        );
    }

    /// A key that isn't there isn't added.
    #[test]
    fn offline_boot_adds_nothing() {
        // autorewritten
        let t = Tree::new("efi-offline");
        let s = offline(&t);
        assert_eq!(offline_boot(&s, Value::Null), Value::Null);
        let empty = Obj::new().build();
        assert_eq!(offline_boot(&s, empty.clone()), empty);
        let stub = Obj::new().set("stub_info", "x");
        let boot = Obj::new()
            .set("loader_interface", stub)
            .set("shim_variables", vec![Value::Null, "Mok".into()])
            .build();
        assert_eq!(
            offline_boot(&s, boot).compact(),
            r#"{"loader_interface":{"stub_info":null},"shim_variables":["Mok"]}"#
        );
    }
}
