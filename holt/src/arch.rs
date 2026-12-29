//! The machine's architecture (docs/design/arm64.md, A3): what `dump`
//! records of it, what `load` holds a dump to, and the one table of the
//! names a UEFI boot's files, GRUB's platforms and the boot packages have on
//! each architecture.
//!
//! `dump` records `os.machine` (`uname -m`: `x86_64`, aarch64) and, on UEFI,
//! `firmware.efi_arch` (UEFI's own name for the firmware: x64, ia32, aa64).
//! A dump made before A3 has no `os.machine`: its machine is
//! `os.architecture`, the dumping binary's own (`x86_64` in every such dump),
//! or else `x86_64`.
//!
//! `load` refuses a dump of another architecture than the rescue system it
//! runs on (`check_load`), before it plans, reads or writes any disk.  The
//! one exception: Tiny Hat's 32-bit (i686) image, dumped offline from the
//! 64-bit rescue image, is restored from that `x86_64` image
//! (docs/design/tinyhat.md, TH9); bko-holt has no 32-bit build.
//!
//! Every boot path reads its names from `Names`, one row an architecture,
//! and names no x64 file itself.  `x86_64`'s row is the names bko-holt used
//! before A3, unchanged, so an `x86_64` system dumps and loads as it did.
//! ARM64 boots by UEFI only: its row has no BIOS platform and no BIOS
//! packages.

use crate::json::Value;
use crate::sys::Sys;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arch {
    X86_64,
    Aarch64,
}

/// One architecture's names.
#[derive(Debug)]
pub(crate) struct Names {
    /// Whose row it is: the tests hold the names to `Arch::parse` with it.
    #[cfg(test)]
    pub arch: Arch,
    /// `uname -m`'s name.
    pub machine: &'static str,
    /// Debian's name (and the rescue image's: backotter-live-linux-VERSION-arm64.img).
    pub debian: &'static str,
    /// How the messages name it.
    pub label: &'static str,
    /// UEFI's name, in every file name below: x64, aa64.
    pub efi: &'static str,
    /// The removable-media fallback path, on the ESP.
    pub fallback: &'static str,
    /// Its file name, in EFI/BOOT.
    pub fallback_file: &'static str,
    /// GRUB's EFI image, as grub-install names it.
    pub grub: &'static str,
    /// shim, as shim's packages name it.  (`MokManager`, mmx64.efi or
    /// mmaa64.efi, and shim's fallback, fbx64.efi or fbaa64.efi, come back
    /// with the ESP; only a WARNING of load's looks for the latter.)
    pub shim: &'static str,
    /// systemd-boot's EFI binary, as bootctl installs it.
    pub systemd_boot: &'static str,
    /// rEFInd's EFI binary.  (Limine's, BOOTX64.EFI or BOOTAA64.EFI, has
    /// the fallback path's name, at EFI/BOOT or in EFI/limine.)
    pub refind: &'static str,
    /// GRUB's UEFI platform (`grub-install --target`, /boot/grub/PLATFORM).
    pub grub_efi_target: &'static str,
    /// GRUB's BIOS platform: none on ARM64.
    pub grub_bios_target: Option<&'static str>,
    /// UEFI GRUB's packages, most specific first (the one `detect_loader` names).
    pub grub_efi_packages: &'static [&'static str],
    /// BIOS GRUB's packages.
    pub grub_bios_packages: &'static [&'static str],
    /// shim's packages.
    pub shim_packages: &'static [&'static str],
    /// The loader an installed package means when nothing else says (package, loader).
    pub last_resort_packages: &'static [(&'static str, &'static str)],
}

/// `x86_64`: the names bko-holt has always used (so grub-efi-arm64 is in its
/// UEFI GRUB list, as it was before A3).
pub(crate) const X86_64: Names = Names {
    #[cfg(test)]
    arch: Arch::X86_64,
    machine: "x86_64",
    debian: "amd64",
    label: "x86_64",
    efi: "x64",
    fallback: "EFI/BOOT/BOOTX64.EFI",
    fallback_file: "BOOTX64.EFI",
    grub: "grubx64.efi",
    shim: "shimx64.efi",
    systemd_boot: "systemd-bootx64.efi",
    refind: "refind_x64.efi",
    grub_efi_target: "x86_64-efi",
    grub_bios_target: Some("i386-pc"),
    grub_efi_packages: &[
        "anduinos-grub",
        "grub-efi-amd64-signed",
        "grub-efi-amd64",
        "grub-efi-ia32",
        "grub-efi-arm64",
        "grub-x86_64-efi",
        "grub2-efi-x64",
        // Mageia's and PCLinuxOS's: only they have the name, and
        // detect_loader names PCLinuxOS's.  Their BIOS "grub2" is openSUSE's
        // name too, so it isn't in grub_bios_packages.
        "grub2-efi",
    ],
    grub_bios_packages: &["grub-pc", "grub-i386-pc"],
    shim_packages: &["shim-signed", "shim-x64", "anduinos-shim-signed"],
    last_resort_packages: &[
        ("grub-efi-amd64", "grub"),
        ("grub-pc", "grub"),
        ("systemd-boot", "systemd-boot"),
        ("extlinux", "syslinux"),
    ],
};

/// ARM64 (aarch64): Debian's and Ubuntu's grub-efi-arm64(-signed) and
/// shim-signed, Fedora's grub2-efi-aa64 and shim-aa64, Chimera's and Void's
/// grub-arm64-efi.
pub(crate) const AARCH64: Names = Names {
    #[cfg(test)]
    arch: Arch::Aarch64,
    machine: "aarch64",
    debian: "arm64",
    label: "ARM64",
    efi: "aa64",
    fallback: "EFI/BOOT/BOOTAA64.EFI",
    fallback_file: "BOOTAA64.EFI",
    grub: "grubaa64.efi",
    shim: "shimaa64.efi",
    systemd_boot: "systemd-bootaa64.efi",
    refind: "refind_aa64.efi",
    grub_efi_target: "arm64-efi",
    grub_bios_target: None,
    grub_efi_packages: &[
        "grub-efi-arm64-signed",
        "grub-efi-arm64",
        "grub-arm64-efi",
        "grub2-efi-aa64",
    ],
    grub_bios_packages: &[],
    shim_packages: &["shim-signed", "shim-aa64"],
    last_resort_packages: &[("grub-efi-arm64", "grub"), ("systemd-boot", "systemd-boot")],
};

/// Every row, for what lists them all.
pub(crate) const ALL: [&Names; 2] = [&X86_64, &AARCH64];

impl Arch {
    /// From `uname -m`'s name (Linux's; the BSDs' amd64 and arm64;
    /// illumos's i86pc, which is 64-bit only), or Debian's.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "x86_64" | "amd64" | "i86pc" => Some(Self::X86_64),
            "aarch64" | "arm64" => Some(Self::Aarch64),
            _ => None,
        }
    }

    pub(crate) fn names(self) -> &'static Names {
        match self {
            Self::X86_64 => &X86_64,
            Self::Aarch64 => &AARCH64,
        }
    }
}

impl Names {
    /// The fallback path as a UEFI device path's file names it, upper case
    /// (`\EFI\BOOT\BOOTX64.EFI`).
    pub(crate) fn fallback_dp(&self) -> String {
        format!("/{}", self.fallback)
            .replace('/', "\\")
            .to_ascii_uppercase()
    }
}

/// The machine SYS runs on, as `uname -m` names it: the kernel's
/// /proc/sys/kernel/arch, else `uname -m`.  Where neither says, a fake system
/// (a tree other than /) is `x86_64`, as every one was before A3, and the
/// running system is of this binary's own architecture.
pub(crate) fn machine(sys: &Sys) -> String {
    // autorewritten
    if let Some(name) = sys.read_trim("/proc/sys/kernel/arch") {
        return name;
    }
    let uname = sys.run("uname", &["-m"]).unwrap_or_default();
    match uname.trim() {
        "" if sys.root() == std::path::Path::new("/") => std::env::consts::ARCH,
        "" => "x86_64",
        name => name,
    }
    .to_string()
}

/// The names for the machine SYS runs on (`x86_64`'s for one bko-holt
/// doesn't know).
pub(crate) fn names_of(sys: &Sys) -> &'static Names {
    Arch::parse(&machine(sys)).unwrap_or(Arch::X86_64).names()
}

/// UEFI's name for the firmware of a MACHINE whose
/// `/sys/firmware/efi/fw_platform_size` is `PLATFORM_SIZE`; None for a
/// machine bko-holt doesn't know.
pub(crate) fn efi_arch(machine: &str, platform_size: Option<u64>) -> Option<&'static str> {
    match (Arch::parse(machine)?, platform_size) {
        // Mixed mode: an x86_64 kernel on 32-bit firmware.
        (Arch::X86_64, Some(32)) => Some("ia32"),
        (arch, _) => Some(arch.names().efi),
    }
}

/// The machine a dump V is of: its `os.machine`, else (a dump made before
/// A3) `os.architecture`, else `x86_64`.
pub(crate) fn dump_machine(v: &Value) -> String {
    ["machine", "architecture"]
        .iter()
        .filter_map(|key| v.str_at(&["os", key]))
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or("x86_64")
        .to_string()
}

/// The names for the machine a dump V is of.  One that has no row gets
/// `x86_64`'s: load uses them for Tiny Hat's 32-bit (i686) image, and refuses
/// the others (`check_load`).
pub(crate) fn names_of_dump(v: &Value) -> &'static Names {
    Arch::parse(&dump_machine(v))
        .unwrap_or(Arch::X86_64)
        .names()
}

/// 32-bit x86 as `uname -m` names it.
const X86_32: [&str; 4] = ["i386", "i486", "i586", "i686"];

/// The machine of the rescue system load restores the dump V from: the
/// dump's own (`dump_machine`), but `x86_64` for a 32-bit x86 one (Tiny
/// Hat's 32-bit image, which `check_load` takes from the 64-bit rescue image
/// only).
pub(crate) fn rescue_machine(v: &Value) -> String {
    let machine = dump_machine(v);
    if X86_32.contains(&machine.as_str()) {
        "x86_64".into()
    } else {
        machine
    }
}

/// Whether `load` may restore the dump V from the rescue system SYS: both
/// are of one architecture, one load knows, and an ARM64 source booted by
/// UEFI; or the dump is Tiny Hat's 32-bit image, dumped offline, and the
/// rescue system `x86_64` (`check_x86_32`).  The error names the machine at
/// fault, or both where they don't match.
pub(crate) fn check_load(v: &Value, sys: &Sys) -> Result<(), String> {
    // autorewritten
    let (source, rescue) = (dump_machine(v), machine(sys));
    if X86_32.contains(&source.as_str()) {
        return check_x86_32(v, &source, &rescue);
    }
    let Some(source_arch) = Arch::parse(&source) else {
        return Err(format!(
            "the source system's architecture is {source}; bko-holt load restores {} systems only",
            known_machines()
        ));
    };
    let Some(rescue_arch) = Arch::parse(&rescue) else {
        return Err(format!(
            "this rescue system's architecture is {rescue}; bko-holt load runs on {} only",
            known_machines()
        ));
    };
    let Names { label, debian, .. } = source_arch.names();
    if source_arch != rescue_arch {
        return Err(format!(
            "the dump is of an {label} system ({source}), and this rescue system is {} ({rescue}): load restores a system only from a rescue system of its own architecture; boot BackOtter's {debian} image (backotter-live-linux-VERSION-{debian}.img) on the target machine",
            rescue_arch.names().label
        ));
    }
    let uefi_only = source_arch.names().grub_bios_target.is_none();
    let mode = v.str_at(&["firmware", "mode"]).unwrap_or("unknown");
    if uefi_only && mode != "uefi" {
        return Err(format!(
            "the dump is of an {label} system ({source}) that didn't boot by UEFI (firmware mode {mode}): bko-holt load restores {label} systems that boot by UEFI only (no U-Boot or devicetree boot)"
        ));
    }
    Ok(())
}

/// `check_load` of a dump of a 32-bit x86 machine, SOURCE, on the rescue
/// system's, RESCUE.  Only Tiny Hat's 32-bit image passes (its arch.cfg says
/// i686), only dumped offline (`boot.tinyhat.live` is false), and only on
/// `x86_64`: load restores it as files and the MBR's code and gap, and runs
/// nothing in it.
fn check_x86_32(v: &Value, source: &str, rescue: &str) -> Result<(), String> {
    // autorewritten
    let arch_cfg = v.str_at(&["boot", "tinyhat", "boot", "arch_cfg", "arch"]);
    if (source, arch_cfg) != ("i686", Some("i686")) {
        return Err(format!(
            "the source system's architecture is {source} (32-bit x86): bko-holt has no 32-bit build, so it can't dump a 32-bit system live, and load restores {} systems only; the one 32-bit system it restores is Tiny Hat's 32-bit image, dumped offline with `bko-holt dump --disk` from BackOtter's 64-bit rescue image",
            known_machines()
        ));
    }
    // A dump that doesn't say counts as made live.
    if v.bool_at(&["boot", "tinyhat", "live"]) != Some(false) {
        return Err("the dump is of Tiny Hat's 32-bit (i686) image, and says it was made live, on the running system: bko-holt is a 64-bit program, which its 32-bit kernel can't run; dump its disk offline with `bko-holt dump --disk /dev/DISK` from BackOtter's 64-bit rescue image, and load that dump".into());
    }
    if Arch::parse(rescue) != Some(Arch::X86_64) {
        return Err(format!(
            "the dump is of Tiny Hat's 32-bit (i686) image, and this rescue system is {rescue}: load restores it only from BackOtter's 64-bit x86_64 rescue image (backotter-live-linux-VERSION-amd64.img)"
        ));
    }
    Ok(())
}

/// The architectures load knows, as its errors list them.
fn known_machines() -> String {
    ALL.map(|names| names.machine).join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The fake system T: root's, with RUNNER's answers for its commands.
    fn sys_of(t: &Tree, runner: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// `check_load` of the dump JSON on a rescue system whose kernel says
    /// its machine is RESCUE.
    fn load_on(rescue: &str, json: &str) -> Result<(), String> {
        let t = Tree::new("arch-load");
        t.file("/proc/sys/kernel/arch", format!("{rescue}\n"));
        check_load(&parse(json).unwrap(), &sys_of(&t, FakeRunner::default()))
    }

    // --- The names ----------------------------------------------------------

    #[test]
    fn every_row_names_its_own_architecture() {
        // autorewritten
        for n in ALL {
            assert_eq!(Arch::parse(n.machine), Some(n.arch));
            assert_eq!(Arch::parse(n.debian), Some(n.arch));
            assert_eq!(n.arch.names().machine, n.machine);
            let efi = n.efi;
            assert_eq!(n.fallback_file, format!("BOOT{}.EFI", efi.to_uppercase()));
            assert_eq!(n.fallback, format!("EFI/BOOT/{}", n.fallback_file));
            assert_eq!(n.grub, format!("grub{efi}.efi"));
            assert_eq!(n.shim, format!("shim{efi}.efi"));
            assert_eq!(n.systemd_boot, format!("systemd-boot{efi}.efi"));
            assert_eq!(n.refind, format!("refind_{efi}.efi"));
        }
        assert_eq!(X86_64.fallback_dp(), r"\EFI\BOOT\BOOTX64.EFI");
        assert_eq!(AARCH64.fallback_dp(), r"\EFI\BOOT\BOOTAA64.EFI");
        assert_eq!(X86_64.grub_efi_target, "x86_64-efi");
        assert_eq!(AARCH64.grub_efi_target, "arm64-efi");
        assert_eq!(X86_64.grub_bios_target, Some("i386-pc"));
        // ARM64 has no BIOS path at all.
        assert_eq!(AARCH64.grub_bios_target, None);
        assert!(AARCH64.grub_bios_packages.is_empty());
    }

    /// The order counts: a dump names the first package that is installed.
    #[test]
    fn the_boot_packages_most_specific_first() {
        // autorewritten
        assert_eq!(
            X86_64.grub_efi_packages,
            [
                "anduinos-grub",
                "grub-efi-amd64-signed",
                "grub-efi-amd64",
                "grub-efi-ia32",
                "grub-efi-arm64",
                "grub-x86_64-efi",
                "grub2-efi-x64",
                "grub2-efi"
            ]
        );
        assert_eq!(X86_64.grub_bios_packages, ["grub-pc", "grub-i386-pc"]);
        assert_eq!(
            X86_64.shim_packages,
            ["shim-signed", "shim-x64", "anduinos-shim-signed"]
        );
        assert_eq!(
            X86_64.last_resort_packages,
            [
                ("grub-efi-amd64", "grub"),
                ("grub-pc", "grub"),
                ("systemd-boot", "systemd-boot"),
                ("extlinux", "syslinux")
            ]
        );
        assert_eq!(
            AARCH64.grub_efi_packages,
            [
                "grub-efi-arm64-signed",
                "grub-efi-arm64",
                "grub-arm64-efi",
                "grub2-efi-aa64"
            ]
        );
        assert_eq!(AARCH64.shim_packages, ["shim-signed", "shim-aa64"]);
        assert_eq!(
            AARCH64.last_resort_packages,
            [("grub-efi-arm64", "grub"), ("systemd-boot", "systemd-boot")]
        );
    }

    #[test]
    fn an_architecture_from_any_of_its_names() {
        // autorewritten
        // Linux's, the BSDs' (and Debian's), illumos's.
        for name in ["x86_64", "amd64", "i86pc", " x86_64\n"] {
            assert_eq!(Arch::parse(name), Some(Arch::X86_64), "{name:?}");
        }
        for name in ["aarch64", "arm64", "\tarm64 "] {
            assert_eq!(Arch::parse(name), Some(Arch::Aarch64), "{name:?}");
        }
        for name in ["riscv64", "i686", "armv7l", "X86_64", "AMD64", "x86", ""] {
            assert_eq!(Arch::parse(name), None, "{name:?}");
        }
    }

    // --- The machine --------------------------------------------------------

    #[test]
    fn the_machine_from_the_kernel_then_uname() {
        // autorewritten
        let t = Tree::new("arch-machine");
        // The machine, and the commands run to learn it.
        let ask = |uname: Option<&str>| {
            let mut runner = FakeRunner::default();
            if let Some(answer) = uname {
                runner = runner.with("uname -m", answer);
            }
            let calls = runner.calls.clone();
            let name = machine(&sys_of(&t, runner));
            (name, calls.take().join(", "))
        };
        let says = |name: &str, calls: &str| (name.to_string(), calls.to_string());

        assert_eq!(ask(Some(" aarch64\n")), says("aarch64", "uname -m"));
        // A fake system that says nothing is x86_64, wherever the tests run.
        assert_eq!(ask(None), says("x86_64", "uname -m"));
        assert_eq!(ask(Some(" \n")), says("x86_64", "uname -m"));

        t.file("/proc/sys/kernel/arch", " \n");
        assert_eq!(ask(Some("aarch64\n")), says("aarch64", "uname -m"));
        // Once the kernel has said it, uname isn't run.
        t.file("/proc/sys/kernel/arch", "aarch64\n");
        assert_eq!(ask(Some("x86_64\n")), says("aarch64", ""));
        // The name is the system's own, not the table's.
        t.file("/proc/sys/kernel/arch", "amd64\n");
        assert_eq!(ask(None), says("amd64", ""));

        // The running system is its own.
        assert_eq!(
            Arch::parse(&machine(&Sys::host())),
            Arch::parse(std::env::consts::ARCH)
        );
    }

    #[test]
    fn the_names_for_the_machine() {
        let t = Tree::new("arch-names");
        for (machine, efi) in [("aarch64", "aa64"), ("amd64", "x64"), ("riscv64", "x64")] {
            t.file("/proc/sys/kernel/arch", format!("{machine}\n"));
            let sys = sys_of(&t, FakeRunner::default());
            assert_eq!(names_of(&sys).efi, efi, "{machine}");
        }
    }

    #[test]
    fn efi_arch_from_machine_and_platform_size() {
        // autorewritten
        for (machine, size, want) in [
            ("x86_64", Some(64), Some("x64")),
            ("x86_64", None, Some("x64")),
            ("x86_64", Some(32), Some("ia32")),
            ("amd64", Some(32), Some("ia32")),
            ("aarch64", Some(64), Some("aa64")),
            ("aarch64", None, Some("aa64")),
            // Mixed mode is x86's alone.
            ("aarch64", Some(32), Some("aa64")),
            ("riscv64", Some(64), None),
            ("i686", Some(32), None),
        ] {
            assert_eq!(efi_arch(machine, size), want, "{machine} {size:?}");
        }
    }

    // --- The dump's machine -------------------------------------------------

    #[test]
    fn the_dumps_machine_then_its_architecture() {
        // autorewritten
        for (json, want) in [
            (
                r#"{"os": {"architecture": "x86_64", "machine": "aarch64"}}"#,
                "aarch64",
            ),
            (r#"{"os": {"machine": " arm64\n"}}"#, "arm64"),
            (r#"{"os": {"machine": "riscv64"}}"#, "riscv64"),
            // A machine that names none is passed over.
            (
                r#"{"os": {"architecture": " aarch64 ", "machine": " "}}"#,
                "aarch64",
            ),
            (
                r#"{"os": {"architecture": "aarch64", "machine": 64}}"#,
                "aarch64",
            ),
            (r#"{"os": {"architecture": "", "machine": null}}"#, "x86_64"),
            // A dump made before A3 has no os.machine: it is
            // os.architecture's (x86_64 in every one), or x86_64 with neither.
            (
                r#"{"os": {"id": "debian", "architecture": "x86_64"}}"#,
                "x86_64",
            ),
            (r#"{"os": {"id": "debian"}}"#, "x86_64"),
            ("{}", "x86_64"),
        ] {
            assert_eq!(dump_machine(&parse(json).unwrap()), want, "{json}");
        }
    }

    #[test]
    fn a_dumps_names_and_its_rescue_machine() {
        // autorewritten
        for (machine, names, rescue) in [
            ("x86_64", "x86_64", "x86_64"),
            ("amd64", "x86_64", "amd64"),
            ("aarch64", "aarch64", "aarch64"),
            // An architecture load refuses.
            ("riscv64", "x86_64", "riscv64"),
            // Tiny Hat's 32-bit image is restored from the 64-bit one.
            ("i386", "x86_64", "x86_64"),
            ("i486", "x86_64", "x86_64"),
            ("i586", "x86_64", "x86_64"),
            ("i686", "x86_64", "x86_64"),
        ] {
            let v = parse(&format!(r#"{{"os": {{"machine": "{machine}"}}}}"#)).unwrap();
            assert_eq!(names_of_dump(&v).machine, names, "{machine}");
            assert_eq!(rescue_machine(&v), rescue, "{machine}");
        }
        let before_a3 = parse(r#"{"os": {"id": "debian"}}"#).unwrap();
        assert_eq!(names_of_dump(&before_a3).efi, "x64");
        assert_eq!(rescue_machine(&before_a3), "x86_64");
    }

    // --- What load takes ----------------------------------------------------

    const AMD64_DUMP: &str = r#"{"os": {"id": "debian", "architecture": "x86_64", "machine": "x86_64"}, "firmware": {"mode": "uefi", "efi_arch": "x64"}}"#;
    const ARM64_DUMP: &str = r#"{"os": {"id": "debian", "architecture": "aarch64", "machine": "aarch64"}, "firmware": {"mode": "uefi", "efi_arch": "aa64"}}"#;

    #[test]
    fn load_takes_its_own_architecture() {
        // autorewritten
        for (rescue, json) in [
            ("x86_64", AMD64_DUMP),
            ("aarch64", ARM64_DUMP),
            // One architecture by two names.
            ("amd64", AMD64_DUMP),
            ("arm64", ARM64_DUMP),
            // Dumps made before A3, as before; x86_64 boots any way it likes.
            (
                "x86_64",
                r#"{"os": {"id": "debian", "architecture": "x86_64"}, "firmware": {"mode": "bios"}}"#,
            ),
            ("x86_64", r#"{"firmware": {"mode": "uefi"}}"#),
            ("x86_64", "{}"),
        ] {
            assert_eq!(load_on(rescue, json), Ok(()), "{json} on {rescue}");
        }
    }

    #[test]
    fn load_refuses_another_architecture_both_ways() {
        // autorewritten
        assert_eq!(
            load_on("aarch64", AMD64_DUMP).unwrap_err(),
            "the dump is of an x86_64 system (x86_64), and this rescue system is ARM64 (aarch64): load restores a system only from a rescue system of its own architecture; boot BackOtter's amd64 image (backotter-live-linux-VERSION-amd64.img) on the target machine"
        );
        assert_eq!(
            load_on("x86_64", ARM64_DUMP).unwrap_err(),
            "the dump is of an ARM64 system (aarch64), and this rescue system is x86_64 (x86_64): load restores a system only from a rescue system of its own architecture; boot BackOtter's arm64 image (backotter-live-linux-VERSION-arm64.img) on the target machine"
        );
        // Each machine by the name it has itself; and the architecture is
        // judged before how the source booted.
        let e = load_on(
            "amd64",
            r#"{"os": {"machine": "arm64"}, "firmware": {"mode": "bios"}}"#,
        )
        .unwrap_err();
        assert!(
            e.starts_with(
                "the dump is of an ARM64 system (arm64), and this rescue system is x86_64 (amd64): "
            ),
            "{e}"
        );
        // A dump made before A3 is x86_64's.
        let e = load_on(
            "aarch64",
            r#"{"os": {"id": "debian"}, "firmware": {"mode": "uefi"}}"#,
        )
        .unwrap_err();
        assert!(
            e.starts_with(
                "the dump is of an x86_64 system (x86_64), and this rescue system is ARM64 (aarch64): "
            ),
            "{e}"
        );
    }

    #[test]
    fn load_refuses_architectures_it_does_not_know() {
        // autorewritten
        let riscv64 = r#"{"os": {"machine": "riscv64"}, "firmware": {"mode": "uefi"}}"#;
        // With both unknown, the source's is the one named.
        for rescue in ["x86_64", "ppc64le"] {
            assert_eq!(
                load_on(rescue, riscv64).unwrap_err(),
                "the source system's architecture is riscv64; bko-holt load restores x86_64 and aarch64 systems only"
            );
        }
        for json in [AMD64_DUMP, ARM64_DUMP] {
            assert_eq!(
                load_on("ppc64le", json).unwrap_err(),
                "this rescue system's architecture is ppc64le; bko-holt load runs on x86_64 and aarch64 only"
            );
        }
    }

    #[test]
    fn load_takes_arm64_booted_by_uefi_only() {
        // autorewritten
        for (firmware, mode) in [
            (r#"{"mode": "bios"}"#, "bios"),
            (r#"{"mode": "UEFI"}"#, "UEFI"),
            (r#"{"mode": ""}"#, ""),
            (r#"{"mode": 1}"#, "unknown"),
            ("{}", "unknown"),
        ] {
            let json = format!(r#"{{"os": {{"machine": "arm64"}}, "firmware": {firmware}}}"#);
            assert_eq!(
                load_on("aarch64", &json).unwrap_err(),
                format!(
                    "the dump is of an ARM64 system (arm64) that didn't boot by UEFI (firmware mode {mode}): bko-holt load restores ARM64 systems that boot by UEFI only (no U-Boot or devicetree boot)"
                )
            );
        }
    }

    /// 32-bit x86 (docs/design/tinyhat.md, TH9): only Tiny Hat's 32-bit
    /// image dumped offline, and only on an `x86_64` rescue system; every
    /// other i686 dump is refused, saying why.
    #[test]
    fn load_takes_tiny_hats_i686_offline_dump_only() {
        // autorewritten
        const OFFLINE: &str =
            r#"{"tinyhat": {"live": false, "boot": {"arch_cfg": {"arch": "i686"}}}}"#;
        let dump = |machine: &str, boot: &str| {
            format!(
                r#"{{"os": {{"machine": "{machine}"}}, "firmware": {{"mode": "bios"}}, "boot": {boot}}}"#
            )
        };
        let offline = dump("i686", OFFLINE);
        assert_eq!(load_on("x86_64", &offline), Ok(()));
        assert_eq!(load_on("amd64", &offline), Ok(()));
        for rescue in ["aarch64", "i686", "riscv64"] {
            assert_eq!(
                load_on(rescue, &offline).unwrap_err(),
                format!(
                    "the dump is of Tiny Hat's 32-bit (i686) image, and this rescue system is {rescue}: load restores it only from BackOtter's 64-bit x86_64 rescue image (backotter-live-linux-VERSION-amd64.img)"
                )
            );
        }

        // Dumped live (which the 32-bit kernel can't run), or not saying it
        // wasn't: refused on any rescue system.
        for live in [r#""live": true, "#, r#""live": "false", "#, ""] {
            let json = dump(
                "i686",
                &format!(r#"{{"tinyhat": {{{live}"boot": {{"arch_cfg": {{"arch": "i686"}}}}}}}}"#),
            );
            for rescue in ["x86_64", "aarch64"] {
                assert_eq!(
                    load_on(rescue, &json).unwrap_err(),
                    "the dump is of Tiny Hat's 32-bit (i686) image, and says it was made live, on the running system: bko-holt is a 64-bit program, which its 32-bit kernel can't run; dump its disk offline with `bko-holt dump --disk /dev/DISK` from BackOtter's 64-bit rescue image, and load that dump",
                    "{json}"
                );
            }
        }

        // A 32-bit system that isn't Tiny Hat's 32-bit image, or one whose
        // arch.cfg doesn't say i686.
        let x86_64_cfg =
            r#"{"tinyhat": {"live": false, "boot": {"arch_cfg": {"arch": "x86_64"}}}}"#;
        for (machine, boot) in [
            ("i686", "{}"),
            ("i686", r#"{"tinyhat": null}"#),
            ("i686", r#"{"tinyhat": {"live": false}}"#),
            ("i686", x86_64_cfg),
            ("i586", "{}"),
            ("i586", r#"{"tinyhat": null}"#),
            ("i586", OFFLINE),
            ("i486", OFFLINE),
            ("i386", OFFLINE),
        ] {
            assert_eq!(
                load_on("x86_64", &dump(machine, boot)).unwrap_err(),
                format!(
                    "the source system's architecture is {machine} (32-bit x86): bko-holt has no 32-bit build, so it can't dump a 32-bit system live, and load restores x86_64 and aarch64 systems only; the one 32-bit system it restores is Tiny Hat's 32-bit image, dumped offline with `bko-holt dump --disk` from BackOtter's 64-bit rescue image"
                ),
                "{boot}"
            );
        }
    }

    // --- Whole fake ARM64 systems: dump, then load's plan -----------------

    use crate::efi::{GLOBAL, LOADER, SHIM};
    use crate::parttable::ESP;
    use crate::parttable::build::{GptSpec, write_gpt};
    use crate::probe::{ext, fat};

    const MIB: usize = 1 << 20;
    const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const KERNEL: &str = "6.12.57+deb13-arm64";
    const ROOT_UUID: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";

    // The disk, vda: an ESP (vda1) and an ext4 root (vda2), in sectors.
    const ESP_UUID: &str = "0b5f04ed-e731-4ac6-933e-83ff25657722";
    const ESP_START: u64 = 2048;
    const ESP_SECTORS: u64 = 71680;
    const ROOT_START: u64 = 73728;
    const ROOT_SECTORS: u64 = 57311;

    /// The file of the firmware variable NAME of the vendor GUID.
    fn efivar(name: &str, guid: &str) -> String {
        format!("/sys/firmware/efi/efivars/{name}-{guid}")
    }

    fn utf16z(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    /// A text variable's bytes, after efivarfs's 4 attribute bytes.
    fn utf16_var(text: &str) -> Vec<u8> {
        [vec![6, 0, 0, 0], utf16z(text)].concat()
    }

    /// A UEFI Boot#### variable (with efivarfs's 4 attribute bytes): DESC,
    /// on the ESP (partition 1 of the disk, its GUID `ESP_UUID`), FILE.
    fn load_option(desc: &str, file: &str) -> Vec<u8> {
        // autorewritten
        let len = |n: usize| u16::try_from(n).unwrap().to_le_bytes();
        // ESP_UUID as GPT stores it.
        let esp_guid = [
            0xed, 0x04, 0x5f, 0x0b, 0x31, 0xe7, 0xc6, 0x4a, 0x93, 0x3e, 0x83, 0xff, 0x25, 0x65,
            0x77, 0x22,
        ];
        let partition = [
            &[4, 1, 42, 0][..],
            &1u32.to_le_bytes(),
            &ESP_START.to_le_bytes(),
            &ESP_SECTORS.to_le_bytes(),
            &esp_guid,
            &[2, 2], // a GPT, and the signature a GUID
        ]
        .concat();
        let name = utf16z(file);
        let path = [&[4, 4][..], &len(4 + name.len()), &name].concat();
        let end = [0x7f, 0xff, 4, 0];
        [
            &[7, 0, 0, 0][..],
            &1u32.to_le_bytes(), // active
            &len(partition.len() + path.len() + end.len()),
            &utf16z(desc),
            &partition,
            &path,
            &end,
        ]
        .concat()
    }

    /// The firmware of T booted its one NVRAM entry, `Boot000N`: DESC, FILE.
    fn booted_entry(t: &Tree, n: u8, desc: &str, file: &str) {
        t.file(
            &efivar(&format!("Boot000{n}"), GLOBAL),
            load_option(desc, file),
        )
        .file(&efivar("BootOrder", GLOBAL), [7, 0, 0, 0, n, 0])
        .file(&efivar("BootCurrent", GLOBAL), [6, 0, 0, 0, n, 0]);
    }

    /// dpkg's status file with PACKAGES (name, version) installed.
    fn dpkg(t: &Tree, packages: &[(&str, &str)]) {
        // autorewritten
        let status: Vec<String> = packages
            .iter()
            .map(|(name, version)| {
                format!(
                    "Package: {name}\nStatus: install ok installed\nArchitecture: arm64\nVersion: {version}\n"
                )
            })
            .collect();
        t.file("/var/lib/dpkg/status", status.join("\n"));
    }

    /// Debian's grub.cfg, cut down to its one entry.
    fn grub_cfg() -> String {
        format!(
            "menuentry 'Debian GNU/Linux' {{\n\tlinux /boot/vmlinuz-{KERNEL} root=UUID={ROOT_UUID} ro\n}}\n"
        )
    }

    /// Debian 13 arm64 on UEFI as its installer (and its cloud image) lays
    /// it out: GPT with an ESP at `ESP_AT` and an ext4 root, the kernel's
    /// machine aarch64.  Without files on the ESP: the callers add the
    /// loader's.
    fn arm64_debian(tag: &str, esp_at: &str) -> Tree {
        // autorewritten
        let mut img = vec![0u8; 64 * MIB];
        let part = |kind, guid, start, sectors| (kind, guid, start, start + sectors - 1, 0, "");
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "6f1c2c3d-0000-4000-8000-0000000aa064",
                parts: vec![
                    part(ESP, ESP_UUID, ESP_START, ESP_SECTORS),
                    part(
                        LINUX,
                        "11112222-3333-4444-5555-666677778888",
                        ROOT_START,
                        ROOT_SECTORS,
                    ),
                ],
            },
        );
        // ext::sample's superblock is a full 64 MiB filesystem: this one is
        // what mke2fs makes on vda2 (57311 sectors, so 7163 4 KiB blocks),
        // holding a small root (a dump of an ext bigger than its partition,
        // or with no free block or inode, is no source a restore can fit).
        let mut root = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
        let (blocks, free_blocks, free_inodes) = ((4, 7163u32), (12, 5500), (16, 8150));
        for (field, value) in [blocks, free_blocks, free_inodes] {
            root[1024 + field..][..4].copy_from_slice(&value.to_le_bytes());
        }
        let esp = fat::sample::fat32(71680, 0x1234_abcd, "");
        for (start, data) in [(ESP_START, esp), (ROOT_START, root)] {
            img[usize::try_from(start * 512).unwrap()..][..data.len()].copy_from_slice(&data);
        }

        let t = Tree::new(tag);
        t.debian13()
            .disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, ESP_START, ESP_SECTORS, &img)
            .partition("vda", "vda2", "254:2", 2, ROOT_START, ROOT_SECTORS, &img)
            .symlink(&format!("/dev/disk/by-partuuid/{ESP_UUID}"), "../../vda1")
            .file("/proc/sys/kernel/arch", "aarch64\n")
            .file("/proc/sys/kernel/osrelease", format!("{KERNEL}\n"))
            .file(
                "/proc/cmdline",
                format!("BOOT_IMAGE=/boot/vmlinuz-{KERNEL} root=UUID={ROOT_UUID} ro\n"),
            )
            .file(
                "/proc/self/mountinfo",
                format!(
                    "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw,errors=remount-ro\n\
                     27 26 254:1 / {esp_at} rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077\n"
                ),
            )
            .file(
                "/etc/fstab",
                format!(
                    "UUID={ROOT_UUID} / ext4 errors=remount-ro 0 1\n\
                     PARTUUID={ESP_UUID} {esp_at} vfat umask=0077 0 1\n"
                ),
            )
            .file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&efivar("SecureBoot", GLOBAL), [6, 0, 0, 0, 0])
            .file(&format!("/boot/vmlinuz-{KERNEL}"), "k")
            .file(&format!("/boot/initrd.img-{KERNEL}"), "i")
            .dir(&format!("/usr/lib/modules/{KERNEL}/kernel"));
        t
    }

    /// GRUB through shim, Debian's arm64 packages; the firmware booted
    /// shim's NVRAM entry.
    fn arm64_grub_shim() -> Tree {
        // autorewritten
        let t = arm64_debian("arch-arm64-grub", "/boot/efi");
        let (shim, mok_manager) = ([1; 300], [3; 200]);
        booted_entry(&t, 1, "debian", r"\EFI\debian\shimaa64.efi");
        t.file(&efivar("LoaderInfo", LOADER), utf16_var("GRUB 2.12-9"))
            .file(&efivar("MokListRT", SHIM), [0; 8])
            .file("/boot/efi/EFI/debian/shimaa64.efi", shim)
            .file("/boot/efi/EFI/debian/grubaa64.efi", [2; 400])
            .file("/boot/efi/EFI/debian/mmaa64.efi", mok_manager)
            .file(
                "/boot/efi/EFI/debian/BOOTAA64.CSV",
                "shimaa64.efi,debian,,This is the boot entry for debian\n",
            )
            .file(
                "/boot/efi/EFI/debian/grub.cfg",
                format!(
                    "search.fs_uuid {ROOT_UUID} root \n\
                     set prefix=($root)'/boot/grub'\n\
                     configfile $prefix/grub.cfg\n"
                ),
            )
            .file("/boot/efi/EFI/BOOT/BOOTAA64.EFI", shim)
            .file("/boot/efi/EFI/BOOT/fbaa64.efi", [4; 100])
            .file("/boot/efi/EFI/BOOT/mmaa64.efi", mok_manager)
            .file("/boot/grub/arm64-efi/normal.mod", "x")
            .file("/boot/grub/grub.cfg", grub_cfg());
        dpkg(
            &t,
            &[
                ("grub-efi-arm64-signed", "1+2.12+9+deb13u2"),
                ("grub-efi-arm64-bin", "2.12-9+deb13u2"),
                ("grub-efi-arm64", "2.12-9+deb13u2"),
                ("shim-signed", "1.47+15.8-1"),
                ("linux-image-arm64", "6.12.57-1"),
                ("initramfs-tools", "0.148.3"),
            ],
        );
        t
    }

    /// systemd-boot with the ESP as /boot (the Fedora and Arch layout):
    /// bootctl's systemd-bootaa64.efi and its fallback copy, the firmware
    /// booted its NVRAM entry.
    fn arm64_systemd_boot() -> Tree {
        // autorewritten
        let t = arm64_debian("arch-arm64-sdboot", "/boot");
        let systemd_boot = [5; 300];
        booted_entry(
            &t,
            1,
            "Linux Boot Manager",
            r"\EFI\systemd\systemd-bootaa64.efi",
        );
        t.file(
            &efivar("LoaderInfo", LOADER),
            utf16_var("systemd-boot 257.9-1~deb13u1"),
        )
        .file("/boot/EFI/systemd/systemd-bootaa64.efi", systemd_boot)
        .file("/boot/EFI/BOOT/BOOTAA64.EFI", systemd_boot)
        .file("/boot/loader/loader.conf", "timeout 3\n")
        .file(
            "/boot/loader/entries/debian-6.12.57.conf",
            format!(
                "title Debian GNU/Linux 13 (trixie)\n\
                 linux /vmlinuz-{KERNEL}\n\
                 initrd /initrd.img-{KERNEL}\n\
                 options root=UUID={ROOT_UUID} ro\n"
            ),
        );
        dpkg(
            &t,
            &[
                ("systemd-boot", "257.9-1~deb13u1"),
                ("systemd-boot-efi", "257.9-1~deb13u1"),
                ("linux-image-arm64", "6.12.57-1"),
                ("initramfs-tools", "0.148.3"),
            ],
        );
        t
    }

    /// T dumped on the running system (OFFLINE false) or chrooted into a
    /// source the rescue stick opened (`Sys::source`, stick-stacks S3).
    fn dump_src(t: &Tree, offline: bool) -> Value {
        // autorewritten
        let source = crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            etc_upper: None,
            ..Default::default()
        };
        let sys = sys_of(t, FakeRunner::default()).with_source(offline.then_some(source));
        let os = crate::osrel::read(&sys);
        crate::osrel::check_supported(os.as_ref()).unwrap();
        crate::report::build(&sys, os.as_ref(), "2026-11-14T00:00:00Z")
    }

    /// T dumped on the running system.  Redacted for a bug report it plans
    /// the same (on a rescue system of its own architecture, as
    /// `check_plan`'s is).
    fn dump(t: &Tree) -> Value {
        let v = dump_src(t, false);
        if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
            panic!("redaction: {e}");
        }
        v
    }

    fn str_at<'a>(v: &'a Value, path: &[&str]) -> &'a str {
        v.str_at(path)
            .unwrap_or_else(|| panic!("no string at {path:?}: {}", v.compact()))
    }

    fn loader(v: &Value) -> &Value {
        v.at(&["boot", "loader"]).unwrap()
    }

    /// Why the dump V names the loader it names.
    fn evidence(v: &Value) -> Vec<&str> {
        let said = loader(v).get_arr("evidence").unwrap();
        said.iter().filter_map(Value::as_str).collect()
    }

    /// What `bko-holt load ARGS` asks for.
    fn load_opts(args: &str) -> crate::load::Options {
        let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
        match crate::load::parse_args(&args) {
            Ok(crate::load::Parsed::Run(opts)) => opts,
            _ => panic!("{args:?}"),
        }
    }

    /// The boot stage's script onto vdb, with EXTRA load arguments, and the
    /// plan's problems.
    fn boot_stage(v: &Value, extra: &str) -> (String, Vec<String>) {
        // autorewritten
        use crate::load::{Stage, commands, layout::Layout, target::Mapping};
        let built = commands::build(
            &Layout::from_json(v.clone()).unwrap(),
            &load_opts(&format!("l.json {extra}")),
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        let script = built
            .stage(Stage::Boot)
            .iter()
            .map(commands::Cmd::shell)
            .collect();
        (script, built.problems)
    }

    /// SCRIPT with bko-holt's own path (this test binary's, quoted as a plan
    /// quotes it, or bare inside a quoted command) put as BKO-HOLT: under
    /// `cargo test --target x86_64-unknown-linux-gnu` it lies in
    /// target/x86_64-unknown-linux-gnu/, an x86 name that isn't the plan's.
    fn without_exe(script: &str) -> String {
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        script
            .replace(&crate::load::shell_quote(&exe), "BKO-HOLT")
            .replace(&exe, "BKO-HOLT")
    }

    #[track_caller]
    fn assert_has(text: &str, parts: &[&str]) {
        for part in parts {
            assert!(text.contains(part), "no {part:?} in: {text}");
        }
    }

    #[track_caller]
    fn assert_has_none(text: &str, parts: &[&str]) {
        for part in parts {
            assert!(!text.contains(part), "{part:?} in: {text}");
        }
    }

    /// Offline (a source the stick opened), the loader is read from the
    /// disks and NVRAM's entries for the system's ESPs: never from what the
    /// stick's own boot left (`BootCurrent`, `LoaderInfo`, shim's MOK
    /// variables), which on the running system say how it booted, as before.
    #[test]
    fn offline_loader_from_the_disks_not_the_sticks_boot() {
        // autorewritten
        // The machine's NVRAM holds its own entry for the ESP.
        let t = arm64_grub_shim();
        t.file("/proc/sys/kernel/hostname", "backotter\n")
            .file("/etc/hostname", "deb13\n");
        let (run, off) = (dump_src(&t, false), dump_src(&t, true));
        assert_eq!(str_at(&run, &["host", "hostname"]), "backotter");
        assert_eq!(str_at(&off, &["host", "hostname"]), "deb13");
        assert_eq!(
            evidence(&run),
            [
                r"firmware booted \EFI\debian\shimaa64.efi",
                "LoaderInfo says \"GRUB 2.12-9\"",
                "shim's MOK variables are set",
                "package grub-efi-arm64-signed is installed"
            ]
        );
        assert_eq!(
            evidence(&off),
            [
                r"NVRAM's first boot entry for the system's ESPs boots \EFI\debian\shimaa64.efi",
                "package grub-efi-arm64-signed is installed"
            ]
        );
        for k in ["name", "firmware", "via_shim", "package", "shim_package"] {
            assert_eq!(loader(&run).get(k), loader(&off).get(k), "{k}");
        }
        assert_eq!(run.get("firmware"), off.get("firmware"));

        // QEMU's fresh NVRAM under the stick (S3): no entry of the
        // system's; the stick booted GRUB through shim, which set the MOK
        // variables and LoaderInfo.
        let t = arm64_debian("arch-arm64-stick", "/boot/efi");
        t.file(&efivar("LoaderInfo", LOADER), utf16_var("GRUB 2.12-1"))
            .file(&efivar("MokListRT", SHIM), [0; 8])
            .file("/boot/efi/EFI/debian/grubaa64.efi", [2; 400])
            .file("/boot/grub/grub.cfg", grub_cfg());
        // GRUB alone on the ESP (Alpine): not through shim, whatever the
        // stick's boot set.
        let (run, off) = (dump_src(&t, false), dump_src(&t, true));
        assert_eq!(loader(&run).get_bool("via_shim"), Some(true));
        assert_eq!(loader(&off).get_bool("via_shim"), Some(false));
        assert_eq!(evidence(&off), ["an ESP holds grubaa64.efi"]);
        assert_eq!(str_at(&off, &["firmware", "mode"]), "uefi");
        // With shim beside it.
        t.file("/boot/efi/EFI/debian/shimaa64.efi", [1; 300]);
        let (run, off) = (dump_src(&t, false), dump_src(&t, true));
        assert_eq!(
            evidence(&run),
            [
                "LoaderInfo says \"GRUB 2.12-1\"",
                "shim's MOK variables are set"
            ]
        );
        assert_eq!(
            evidence(&off),
            [
                "an ESP holds grubaa64.efi",
                "shim (EFI/debian/shimaa64.efi) is beside it"
            ]
        );
        assert_eq!(str_at(loader(&off), &["name"]), "grub");
        assert_eq!(loader(&off).get_bool("via_shim"), Some(true));
    }

    #[test]
    fn arm64_grub_shim_dump_and_plan() {
        // autorewritten
        let v = dump(&arm64_grub_shim());
        for (path, want) in [
            (&["os", "machine"][..], "aarch64"),
            (&["firmware", "efi_arch"], "aa64"),
            (&["boot", "loader", "name"], "grub"),
            (&["boot", "loader", "package"], "grub-efi-arm64-signed"),
            (&["boot", "loader", "shim_package"], "shim-signed"),
            (
                &["boot", "efi", "entries", "0", "file"],
                r"\EFI\debian\shimaa64.efi",
            ),
            (&["boot", "grub", "installed_platforms", "0"], "arm64-efi"),
            (
                &["boot", "packages", "grub-efi-arm64-bin"],
                "2.12-9+deb13u2",
            ),
            (&["boot", "packages", "linux-image-arm64"], "6.12.57-1"),
        ] {
            assert_eq!(str_at(&v, path), want, "{path:?}");
        }
        assert_eq!(loader(&v).get_bool("via_shim"), Some(true));
        let on_esp = |path: &str| {
            v.arr_at(&["boot", "esps", "0", "contents", "files"])
                .iter()
                .find(|f| f.get_str("path") == Some(path))
                .unwrap_or_else(|| panic!("no {path} on the ESP"))
        };
        on_esp("EFI/BOOT/fbaa64.efi");
        on_esp("EFI/debian/mmaa64.efi");
        assert_eq!(
            str_at(on_esp("EFI/BOOT/BOOTAA64.EFI"), &["same_as"]),
            "EFI/debian/shimaa64.efi"
        );

        // load: GRUB's arm64-efi platform, the bootloader id from shim's
        // entry, NVRAM's entry for shimaa64.efi; no x86 name, no BIOS.
        let (script, problems) = boot_stage(&v, "");
        assert!(problems.is_empty(), "{problems:?}");
        assert_has(
            &script,
            &[
                "chroot /mnt/bko-target grub-install --target=arm64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n",
                "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label debian --loader '\\EFI\\debian\\shimaa64.efi'\n",
            ],
        );
        assert_has_none(
            &without_exe(&script),
            &["x86_64", "x64", "i386-pc", "BOOTX64"],
        );
        // --removable: grub-install's own copy at BOOTAA64.EFI.
        let (script, _) = boot_stage(&v, "--removable");
        assert_has(
            &script,
            &[
                "grub-install --target=arm64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram --force-extra-removable ;; ",
                "cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTAA64.EFI /mnt/bko-target/boot/efi/EFI/debian/shimaa64.efi",
            ],
        );
        // --reformat: the fallback, a copy of GRUB, renewed with it.
        let (script, _) = boot_stage(&v, "--reformat /=xfs");
        assert_has(
            &script,
            &[
                "[ ! -f /mnt/bko-target/boot/efi/EFI/BOOT/BOOTAA64.EFI ] || ! cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTAA64.EFI /mnt/bko-target/boot/efi/EFI/debian/grubaa64.efi",
            ],
        );
    }

    #[test]
    fn arm64_systemd_boot_dump_and_plan() {
        // autorewritten
        let v = dump(&arm64_systemd_boot());
        for (path, want) in [
            (&["os", "machine"][..], "aarch64"),
            (&["firmware", "efi_arch"], "aa64"),
            (&["boot", "loader", "name"], "systemd-boot"),
            (&["boot", "loader", "package"], "systemd-boot"),
            (&["boot", "esps", "0", "mounted_at"], "/boot"),
        ] {
            assert_eq!(str_at(&v, path), want, "{path:?}");
        }
        assert_eq!(loader(&v).get_bool("via_shim"), Some(false));
        let (script, problems) = boot_stage(&v, "");
        assert!(problems.is_empty(), "{problems:?}");
        assert_has(
            &script,
            &[
                "chroot /mnt/bko-target bootctl install --no-variables\n",
                "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootaa64.efi'\n",
            ],
        );
        assert_has_none(&without_exe(&script), &["grub", "x64"]);
    }

    /// An ARM64 Debian whose ESP (at /boot/efi) holds FILES (path,
    /// contents), with dpkg's PACKAGES.
    fn esp_case(files: &[(&str, &str)], packages: &[&str]) -> Tree {
        let t = arm64_debian("arch-esp", "/boot/efi");
        for (path, contents) in files {
            t.file(&format!("/boot/efi/{path}"), contents);
        }
        let packages: Vec<_> = packages.iter().map(|&name| (name, "1")).collect();
        dpkg(&t, &packages);
        t
    }

    /// The firmware booted the fallback path, a copy of shim (no NVRAM
    /// entry of its own, no MOK variables): shim and GRUB are known by
    /// ARM64's names.
    #[test]
    fn arm64_detection_from_the_fallback() {
        // autorewritten
        let t = esp_case(
            &[
                ("EFI/debian/shimaa64.efi", "shim"),
                ("EFI/BOOT/BOOTAA64.EFI", "shim"),
                ("EFI/debian/grubaa64.efi", "grub"),
            ],
            &[
                "grub-efi-arm64-signed",
                "shim-signed",
                "grub-efi-amd64-signed",
            ],
        );
        booted_entry(&t, 2, "UEFI Misc Device", r"\EFI\BOOT\BOOTAA64.EFI");
        let v = dump(&t);
        let why = loader(&v).compact();
        assert_eq!(str_at(loader(&v), &["name"]), "grub", "{why}");
        assert_eq!(loader(&v).get_bool("via_shim"), Some(true), "{why}");
        // ARM64's own GRUB package, though x86_64's is listed too.
        assert_eq!(str_at(loader(&v), &["package"]), "grub-efi-arm64-signed");
        assert_has(
            &evidence(&v).join("\n"),
            &[
                "that is the removable-media fallback path",
                "EFI/BOOT/BOOTAA64.EFI is a copy of EFI/debian/shimaa64.efi",
                "an ESP holds grubaa64.efi",
            ],
        );
        // The same files on x86_64 (its names) say nothing of shim or GRUB.
        t.file("/proc/sys/kernel/arch", "x86_64\n");
        let v = dump(&t);
        let why = loader(&v).compact();
        assert_eq!(str_at(loader(&v), &["name"]), "unknown", "{why}");
        assert_eq!(loader(&v).get_bool("via_shim"), Some(false), "{why}");
    }

    /// Nothing names the loader but the ESP's files or the packages: the
    /// names are ARM64's.
    #[test]
    fn arm64_detection_from_the_esp_or_a_package_alone() {
        // autorewritten
        for (files, packages, want) in [
            (&["EFI/debian/grubaa64.efi"][..], &[][..], "grub"),
            (&["EFI/systemd/systemd-bootaa64.efi"], &[], "systemd-boot"),
            (&["EFI/refind/refind_aa64.efi"], &[], "refind"),
            // Limine's BOOTAA64.EFI at the fallback path, its limine.conf
            // beside it, or in EFI/limine.
            (
                &["EFI/BOOT/BOOTAA64.EFI", "EFI/BOOT/limine.conf"],
                &[],
                "limine",
            ),
            (&["EFI/limine/BOOTAA64.EFI"], &[], "limine"),
            (&["EFI/debian/grubx64.efi"], &[], "unknown"),
            // Only a package: ARM64's GRUB; BIOS GRUB's means nothing there.
            (&[], &["grub-efi-arm64"], "grub"),
            (&[], &["grub-pc"], "unknown"),
        ] {
            // Each file its own contents: its path.
            let files: Vec<_> = files.iter().map(|&path| (path, path)).collect();
            let v = dump(&esp_case(&files, packages));
            assert_eq!(
                str_at(loader(&v), &["name"]),
                want,
                "{files:?} {packages:?}"
            );
        }
    }

    /// load refuses another architecture's dump in every mode (plan,
    /// status, a committed whole restore), before it runs anything, reads
    /// a target disk or writes one: both directions.
    #[test]
    fn load_refuses_another_architecture_before_any_disk() {
        // autorewritten
        let arm64 = dump(&arm64_grub_shim()).pretty();
        let amd64 = crate::load::layout::sample::bios_mbr();
        let blank = vec![0u8; 64 * MIB];
        for (layout, rescue, want) in [
            (
                &arm64,
                "x86_64",
                "the dump is of an ARM64 system (aarch64), and this rescue system is x86_64 (x86_64)",
            ),
            (
                &amd64,
                "aarch64",
                "the dump is of an x86_64 system (x86_64), and this rescue system is ARM64 (aarch64)",
            ),
        ] {
            for mode in [
                "",
                "--only status",
                "--through close --commit --erase /dev/vdb --repo /srv/r",
            ] {
                let t = Tree::new("arch-refused");
                t.file("/proc/sys/kernel/arch", format!("{rescue}\n"))
                    .disk("vdb", "254:16", &blank, 512);
                let runner = FakeRunner::default();
                let calls = runner.calls.clone();
                let opts = load_opts(&format!("layout.json --map vda=vdb {mode}"));
                let (code, out, err) = crate::load::run(&opts, layout, &sys_of(&t, runner));
                assert_eq!(code, crate::load::EXIT_UNSUPPORTED, "{mode}: {out}{err}");
                assert_eq!(out, "", "{mode}");
                assert_has(&err, &[want]);
                assert!(calls.borrow().is_empty(), "{mode} ran {calls:?}");
                assert!(std::fs::read(t.p("/dev/vdb")).unwrap() == blank, "{mode}");
            }
        }
        // Each on a rescue system of its own architecture gets past it.
        for (layout, rescue) in [(&arm64, "aarch64"), (&amd64, "x86_64")] {
            let t = Tree::new("arch-allowed");
            t.file("/proc/sys/kernel/arch", format!("{rescue}\n"));
            let sys = sys_of(&t, FakeRunner::default());
            let (_, _, err) = crate::load::run(&load_opts("layout.json"), layout, &sys);
            assert_has_none(&err, &["rescue system of its own architecture"]);
        }
    }

    /// A mount's usage is statvfs's of the directory the tree is in: the
    /// test host's, so the fixtures have none.
    fn drop_usage(v: &mut Value) {
        // autorewritten
        match v {
            Value::Arr(items) => items.iter_mut().for_each(drop_usage),
            Value::Obj(fields) => {
                if fields.iter().any(|(k, _)| k == "super_options") {
                    fields.retain(|(k, _)| {
                        !matches!(k.as_str(), "size_bytes" | "used_bytes" | "available_bytes")
                    });
                }
                fields.iter_mut().for_each(|(_, field)| drop_usage(field));
            }
            _ => {}
        }
    }

    /// A dump's TEXT without the tool's version, its first "version" line.
    fn without_tool_version(text: &str) -> String {
        let version = text
            .lines()
            .find(|l| l.trim_start().starts_with("\"version\": "))
            .unwrap();
        text.replacen(version, "", 1)
    }

    /// The corpus's two ARM64 fixtures (holt/tests/corpus/arm64-grub-shim
    /// and arm64-systemd-boot, its README) are these trees' dumps, which
    /// `golden_plans.rs` plans as it plans every guest's.  The tool's version
    /// and features aside (the fixtures are from before it had any), they
    /// must be the same; `BKO_HOLT_GOLDEN=bless` writes them.
    #[test]
    fn arm64_corpus_fixtures_are_these_dumps() {
        // autorewritten
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let bless = std::env::var("BKO_HOLT_GOLDEN").as_deref() == Ok("bless");
        for (name, t) in [
            ("arm64-grub-shim", arm64_grub_shim()),
            ("arm64-systemd-boot", arm64_systemd_boot()),
        ] {
            let mut v = crate::wholedisk::as_before::unmarked(dump(&t));
            drop_usage(&mut v);
            // os.architecture is the dumping binary's own: on the machine,
            // the aarch64 bko-holt's, wherever these tests run.
            let own = format!("\"architecture\": \"{}\",", std::env::consts::ARCH);
            let text = v
                .pretty()
                .replacen(&own, "\"architecture\": \"aarch64\",", 1);
            assert_has(
                &text,
                &["\"architecture\": \"aarch64\",\n    \"machine\": \"aarch64\"\n"],
            );
            assert!(
                !text.contains(&t.root().display().to_string()),
                "{name}: the dump names its tree's path"
            );
            let fixture = corpus.join(name).join("src.json");
            let path = fixture.display();
            if bless {
                std::fs::create_dir_all(fixture.parent().unwrap()).unwrap();
                std::fs::write(&fixture, &text).unwrap();
            }
            let kept = std::fs::read_to_string(&fixture)
                .unwrap_or_else(|e| panic!("{path}: {e} (BKO_HOLT_GOLDEN=bless writes it)"));
            assert!(
                without_tool_version(&kept) == without_tool_version(&text),
                "{path}: not this tree's dump (BKO_HOLT_GOLDEN=bless rewrites it)"
            );
            // index.tsv's check_plan_raw and check_plan.
            let (ids, lines) = crate::bugreport::check_plan(&kept).unwrap();
            println!("{name}\tok:{ids}:{lines}");
        }
    }
}
