//! Tests of commands/efidirs.rs.

use super::{built_from, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::names::s;
use crate::load::layout::sample;

#[test]
fn bootloader_id_comes_from_the_layouts_own_disks() {
    let id_of = |efi: &str, esps: &str| {
        let j = sample::bios_mbr()
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {efi}, "esps": {esps},"#),
            );
        let t = text(built_from(&j, &[]).stage(Stage::Boot));
        let at = t.find("--bootloader-id=").expect(&t) + "--bootloader-id=".len();
        t[at..].split_whitespace().next().unwrap().to_string()
    };
    let win = r#"{"number": "0000", "description": "Windows", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"}"#;
    let zorin = r#"{"number": "0002", "description": "Zorin", "file": "\\EFI\\zorin\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let ubuntu = r#"{"number": "0003", "description": "Ubuntu", "file": "\\EFI\\ubuntu\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    // A stale entry listed first, on no disk of the layout.
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}, {ubuntu}], "boot_order": ["0000", "0003"]}}"#),
            "[]"
        ),
        "ubuntu"
    );
    // The entry that booted beats BootOrder and the listing.
    assert_eq!(
        id_of(
            &format!(
                r#"{{"entries": [{zorin}, {ubuntu}], "boot_current": "0003", "boot_order": ["0002", "0003"]}}"#
            ),
            "[]"
        ),
        "ubuntu"
    );
    // Then BootOrder.
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{zorin}, {ubuntu}], "boot_order": ["0003", "0002"]}}"#),
            "[]"
        ),
        "ubuntu"
    );
    // Nothing on the layout's disks: what's on the ESP.
    let esps = r#"[{"contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/ubuntu/shimx64.efi"}]}}]"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            esps
        ),
        "ubuntu"
    );
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            "[]"
        ),
        "debian"
    );
    // The source's spelling, from the entry or the ESP (BigLinux's);
    // EFI and BOOT still matched without case.
    let big = r#"{"number": "0004", "description": "BigLinux", "file": "\\EFI\\BigLinux\\grubx64.efi", "partition": {"device": "vda1"}}"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{big}], "boot_order": ["0004"]}}"#),
            "[]"
        ),
        "BigLinux"
    );
    let esps = r#"[{"contents": {"files": [{"path": "efi/Boot/bootx64.efi"}, {"path": "efi/BigLinux/grubx64.efi"}]}}]"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            esps
        ),
        "BigLinux"
    );
    // elementary OS (docs/design/elementary.md): distinst maps "elementary
    // OS" to ubuntu, so the entry it labels "elementary OS 8" is shim in
    // EFI/ubuntu.
    let elementary = r#"{"number": "0001", "description": "elementary OS 8", "file": "\\EFI\\ubuntu\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    assert_eq!(
        id_of(
            &format!(
                r#"{{"entries": [{win}, {elementary}], "boot_current": "0001", "boot_order": ["0000", "0001"]}}"#
            ),
            "[]"
        ),
        "ubuntu"
    );
}

/// No NVRAM entry on the layout's disks and several ESP directories
/// holding the loader (docs/design/sparky.md): the one Calamares's
/// GRUB_DISTRIBUTOR (with a space, '/', '(' or ')', mapped as its
/// efi_label does) names, else the
/// one the os-release ID names, else the one GRUB_DISTRIBUTOR's first word
/// names (a value without $ or backtick), else, of those the fallback
/// loader is a copy of (when it is of any), one other than "debian" that
/// holds the same image (esp_inventory's same_as), else the first; spelled
/// as the ESP spells it.  Never another system's directory when the
/// source's is named, even a stale one of its own winning (user,
/// 2026-12-13).  One directory is taken whatever the rest says.
#[test]
fn bootloader_id_of_several_esp_dirs() {
    // BOOT_ON_ROOT: the sample's /boot a /srv, so GRUB reads /boot from /.
    let json_of = |os: &str, distributor: Option<&str>, files: &str, boot_on_root: bool| {
        let dg = distributor
            .map(|d| format!(r#", "default_grub": {{"GRUB_DISTRIBUTOR": "{d}"}}"#))
            .unwrap_or_default();
        // A VERSION_ID the load supports for each.
        let ver = match os {
            "debian" => "13",
            "sparky" => "8",
            "linuxmint" => "22",
            "ubuntu" => "24.04",
            "fedora" => "44",
            "kali" => "2026.1",
            _ => "",
        };
        let j = sample::bios_mbr()
            .replace(
                r#""os": {"id": "debian", "version_id": "13"}"#,
                &format!(r#""os": {{"id": "{os}", "version_id": "{ver}"}}"#),
            )
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {{"entries": []}}, "esps": [{{"contents": {{"files": [{files}]}}}}],"#),
            )
            .replace(
                r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#,
                &format!(r#""grub": {{"debconf": {{"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}{dg}}}"#),
            );
        if boot_on_root {
            j.replace(r#""file": "/boot""#, r#""file": "/srv""#)
        } else {
            j
        }
    };
    let built_of =
        |os: &str, distributor: Option<&str>, files: &str, extra: &[&str], boot_on_root: bool| {
            built_from(&json_of(os, distributor, files, boot_on_root), extra)
        };
    let boot_of = |os: &str, distributor: Option<&str>, files: &str| {
        text(built_of(os, distributor, files, &[], false).stage(Stage::Boot))
    };
    let id_of = |os: &str, distributor: Option<&str>, files: &str| {
        let t = boot_of(os, distributor, files);
        let at = t.find("--bootloader-id=").expect(&t) + "--bootloader-id=".len();
        t[at..].split_whitespace().next().unwrap().to_string()
    };
    // The plan's notes, with no --reformat.
    let notes_of = |os: &str, distributor: Option<&str>, files: &str| {
        built_of(os, distributor, files, &[], false)
            .notes
            .join("\n")
    };
    let unrenewed = |other: &str| {
        format!(
            "the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s loader, not renewed"
        )
    };
    let lsb = Some("`lsb_release -i -s 2> /dev/null || echo Debian`");
    // SparkyLinux: securebootfix's EFI/debian a copy of EFI/sparky, listed
    // first (Sys::list is case-sensitive), the fallback a copy of GRUB.
    // Its ID names EFI/sparky, spelled as the ESP spells it (Calamares
    // passed --bootloader-id=Sparky: the same directory on FAT), whatever
    // the fallback is a copy of.
    let sparky = r#"{"path": "EFI/boot/bootx64.efi", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/sparky/shimx64.efi"},
        {"path": "EFI/sparky/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"},
        {"path": "EFI/sparky/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    assert_eq!(id_of("sparky", Some("Sparky"), sparky), "sparky");
    assert_eq!(id_of("sparky", Some("sparky linux"), sparky), "sparky");
    assert_eq!(id_of("sparky", lsb, sparky), "sparky");
    assert_eq!(id_of("sparky", None, sparky), "sparky");
    // The fallback a copy of GRUB in EFI/sparky too: nothing said.
    assert!(!notes_of("sparky", lsb, sparky).contains("booting fallback"));
    let sparky_deb_fb = sparky.replace(
        r#"{"path": "EFI/sparky/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"}"#,
        r#"{"path": "EFI/sparky/grubx64.efi"}"#,
    );
    assert_eq!(id_of("sparky", lsb, &sparky_deb_fb), "sparky");
    // The fallback a copy of EFI/debian's GRUB alone: said, not renewed.
    let n = notes_of("sparky", lsb, &sparky_deb_fb);
    assert!(n.contains(&unrenewed("debian")), "{n}");
    // An ID naming neither: GRUB_DISTRIBUTOR's, else not "debian" (the
    // same image), as the ESP spells them.
    assert_eq!(id_of("linuxmint", Some("Sparky"), sparky), "sparky");
    assert_eq!(id_of("linuxmint", lsb, sparky), "sparky");
    // The same layout with the fallback a copy of EFI/debian's GRUB alone:
    // the fallback's directory (step 3), not the one holding EFI/debian's
    // image (step 5, which would say "sparky").
    assert_eq!(id_of("linuxmint", lsb, &sparky_deb_fb), "debian");
    // The os-release ID matched without case, whatever the dump's order:
    // EFI/Sparky (another image) over EFI/debian listed first.
    let sparky_upper = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/Sparky/grubx64.efi"}"#;
    assert_eq!(id_of("sparky", lsb, sparky_upper), "Sparky");
    // A Debian install: EFI/debian alone, or with the fallback copy.
    let debian = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/shimx64.efi"}"#;
    assert_eq!(id_of("debian", lsb, debian), "debian");
    assert_eq!(id_of("debian", Some("Sparky"), debian), "debian");
    let debian_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    assert_eq!(id_of("debian", lsb, debian_boot), "debian");
    // Debian beside a derivative using Debian's signed shim (Kali's
    // EFI/kali, the shims byte copies, its own GRUB; GRUB_DISTRIBUTOR as
    // Kali's runs the shell): each its own, the fallback a copy of the
    // shim or not.  Debian's GRUB is never written into EFI/kali.
    let kali = r#"{"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/kali/shimx64.efi"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    let kali_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    let filtered = Some("( . /etc/os-release && echo ${NAME} )");
    // The fallback a copy of Debian's GRUB alone: each still its own.
    let kali_deb_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/kali/shimx64.efi"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    for files in [kali, kali_boot, kali_deb_boot] {
        assert_eq!(id_of("debian", filtered, files), "debian");
        assert_eq!(id_of("debian", lsb, files), "debian");
        assert_eq!(id_of("kali", filtered, files), "kali");
    }
    // Arch installed with --bootloader-id=GRUB, its GRUB also copied to
    // EFI/BOOT, beside a leftover EFI/arch, GRUB_DISTRIBUTOR="Arch", the
    // fallback a copy of EFI/GRUB's image: the ID's, the stale "arch", and the booting
    // fallback is not renewed, which the plan says.  The price of the
    // user's rule (2026-12-13): never another system's directory, so a
    // directory the ID names is taken over the one the fallback copies,
    // which can be another system's on a shared ESP (below).
    let arch = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/GRUB/grubx64.efi"},
        {"path": "EFI/GRUB/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Arch"), arch), "arch");
    let t = boot_of("arch", Some("Arch"), arch);
    assert!(!t.contains("EFI/BOOT/BOOTX64.EFI"), "{t}");
    assert!(!t.contains("EFI/GRUB"), "{t}");
    let n = notes_of("arch", Some("Arch"), arch);
    assert!(n.contains(&unrenewed("GRUB")), "{n}");
    // With --reformat of the filesystem GRUB reads /boot from (the
    // sample's /boot made a /srv, so /), also a problem; of another (that
    // /srv), the note alone; with --removable, neither (the source's GRUB
    // is written to the fallback path).
    let reformat_problem = "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/GRUB's GRUB, not renewed";
    let said = |extra: &[&str]| {
        let b = built_of("arch", Some("Arch"), arch, extra, true);
        (b.problems.join("\n"), b.notes.join("\n"))
    };
    let (p, n) = said(&["--reformat", "/=ext4"]);
    assert!(
        p.contains(reformat_problem) && n.contains(&unrenewed("GRUB")),
        "{p}\n{n}"
    );
    let (p, n) = said(&["--reformat", "/srv=xfs"]);
    assert!(
        !p.contains("booting fallback") && n.contains(&unrenewed("GRUB")),
        "{p}\n{n}"
    );
    let (p, n) = said(&["--reformat", "/=ext4", "--removable"]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert!(!said(&[]).0.contains("booting fallback"));
    // The layout not saying which device / is on (no resolves_to, as a
    // gpt-auto root's): any --reformat is taken to reach it.
    let unresolved = json_of("arch", Some("Arch"), arch, true).replacen(
        r#""file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3""#,
        r#""file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0"#,
        1,
    );
    assert!(!unresolved.contains(r#""resolves_to": "vda3""#));
    let p = built_from(&unresolved, &["--reformat", "/srv=xfs"])
        .problems
        .join("\n");
    assert!(p.contains(reformat_problem), "{p}");
    // A boot entry on the layout's disks names GRUB's directory: the
    // fallback, whatever it copies, is nobody's question here (no note,
    // no problem, even under --reformat).
    let entry = r#""efi": {"entries": [{"number": "0001", "description": "Arch", "file": "\\EFI\\arch\\grubx64.efi", "partition": {"device": "vda1"}}], "boot_order": ["0001"]}"#;
    let with_entry =
        json_of("arch", Some("Arch"), arch, true).replacen(r#""efi": {"entries": []}"#, entry, 1);
    assert!(with_entry.contains(entry));
    let b = built_from(&with_entry, &["--reformat", "/=ext4"]);
    let (p, n) = (b.problems.join("\n"), b.notes.join("\n"));
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert!(text(b.stage(Stage::Boot)).contains("--bootloader-id=arch"));
    // Without that fallback, the same, and nothing said.
    let arch_no_fb = r#"{"path": "EFI/GRUB/grubx64.efi"}, {"path": "EFI/arch/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Arch"), arch_no_fb), "arch");
    assert!(!notes_of("arch", Some("Arch"), arch_no_fb).contains("booting fallback"));
    // Arch installed with grub-install --removable alone: its GRUB only at
    // EFI/BOOT/BOOTX64.EFI, a stale EFI/arch the single candidate.  The
    // fallback, a copy of no found directory's loader, is left as restored
    // (`renew`'s compare finds it unlike EFI/arch's GRUB): under a
    // --reformat reaching GRUB's filesystem, said, never a problem; nothing
    // without --reformat or with --removable.
    let removable_only = r#"{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/arch/grubx64.efi"}"#;
    let left = "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is no copy of EFI/arch's loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there";
    let said_of = |files: &str, extra: &[&str]| {
        let b = built_of("arch", Some("Arch"), files, extra, true);
        (b.problems.join("\n"), b.notes.join("\n"))
    };
    let (p, n) = said_of(removable_only, &["--reformat", "/=ext4"]);
    assert!(
        n.contains(left) && !p.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert_eq!(id_of("arch", Some("Arch"), removable_only), "arch");
    let (p, n) = said_of(removable_only, &[]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    let (p, n) = said_of(removable_only, &["--reformat", "/srv=xfs"]);
    assert!(!n.contains("is no copy of"), "{p}\n{n}");
    let (p, n) = said_of(removable_only, &["--reformat", "/=ext4", "--removable"]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    // No directory found at all: GRUB goes to EFI/debian, the same said.
    let (_, n) = said_of(
        r#"{"path": "EFI/BOOT/BOOTX64.EFI"}"#,
        &["--reformat", "/=ext4"],
    );
    assert!(
        n.contains(&left.replace("EFI/arch's", "EFI/debian's")),
        "{n}"
    );
    // Windows's fallback (a copy of bootmgfw.efi, either way round): its
    // own, nothing said.
    for win in [
        r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi"},
        {"path": "EFI/Microsoft/Boot/bootmgfw.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#,
        r#"{"path": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/Microsoft/Boot/bootmgfw.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#,
    ] {
        let (p, n) = said_of(win, &["--reformat", "/=ext4"]);
        assert!(
            !p.contains("booting fallback") && !n.contains("booting fallback"),
            "{p}\n{n}"
        );
    }
    // pearOS NiceC0re (ID arch; Calamares's GRUB_DISTRIBUTOR 'pearOS
    // NiceC0re' and --bootloader-id=pearOS_NiceC0re) beside a real Arch's
    // EFI/arch: its own directory, as the ESP spells it, though the ID
    // names Arch's.  Arch's own GRUB_DISTRIBUTOR (one word) beside
    // pearOS's: Arch's.
    let pear = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/pearOS_NiceC0re/grubx64.efi"}"#;
    assert_eq!(
        id_of("arch", Some("pearOS NiceC0re"), pear),
        "pearOS_NiceC0re"
    );
    // Matched without case, spelled as the ESP spells it.
    let pear_low = pear.replace("pearOS_NiceC0re", "pearos_nicec0re");
    assert_eq!(
        id_of("arch", Some("pearOS NiceC0re"), &pear_low),
        "pearos_nicec0re"
    );
    // Calamares's efi_label maps char by char: two spaces and a trailing
    // one would have made EFI/pearOS__NiceC0re_, so the EFI/pearOS_NiceC0re
    // beside it is not that name, and the ID's step decides ("arch").
    assert_eq!(id_of("arch", Some("pearOS  NiceC0re "), pear), "arch");
    // '/', '(' and ')' made '-', '_' and '_', as efi_label does.
    let parens = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/Foo_Lx__x-y_/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Foo Lx (x/y)"), parens), "Foo_Lx__x-y_");
    assert_eq!(id_of("arch", Some("Arch"), pear), "arch");
    // Only a literal value: one the shell computes is not guessed at.
    assert_eq!(id_of("arch", Some("pearOS $(echo NiceC0re)"), pear), "arch");
    // Debian beside another system's different GRUB or shim, whether that
    // sorts first or not and whether the fallback is a copy of Debian's
    // loader, of the other's, or of neither: always Debian's.  Debian's
    // GRUB is never written into the other system's directory; a fallback
    // that is the other's is left, and said.  Arch's fallback is a copy
    // of its GRUB (Arch ships no shim), Zorin's of its shim.
    for (other, their_loader) in [("arch", "grubx64.efi"), ("zorin", "shimx64.efi")] {
        let shared = format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"}},
            {{"path": "EFI/{other}/grubx64.efi"}},
            {{"path": "EFI/debian/grubx64.efi"}},
            {{"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
        );
        assert_eq!(id_of("debian", lsb, &shared), "debian");
        assert!(!notes_of("debian", lsb, &shared).contains("booting fallback"));
        let theirs = if their_loader == "shimx64.efi" {
            format!(
                r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{other}/shimx64.efi"}},
                {{"path": "EFI/debian/grubx64.efi"}},
                {{"path": "EFI/debian/shimx64.efi"}},
                {{"path": "EFI/{other}/grubx64.efi"}},
                {{"path": "EFI/{other}/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
            )
        } else {
            format!(
                r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{other}/grubx64.efi"}},
                {{"path": "EFI/debian/grubx64.efi"}},
                {{"path": "EFI/debian/shimx64.efi"}},
                {{"path": "EFI/{other}/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
            )
        };
        assert_eq!(id_of("debian", lsb, &theirs), "debian");
        let n = notes_of("debian", lsb, &theirs);
        assert!(n.contains(&unrenewed(other)), "{n}");
        // With --reformat of the filesystem GRUB reads /boot from: a
        // fallback that is the other's shim is said only (no problem, whose
        // only escape, --removable, would overwrite it); one that is the
        // other's GRUB is a problem too, since it may as well be this
        // system's own (Arch's is the false positive of the open item in
        // docs/design/sparky.md).
        let b = built_of("debian", lsb, &theirs, &["--reformat", "/=btrfs"], true);
        let (p, n) = (b.problems.join("\n"), b.notes.join("\n"));
        assert!(n.contains(&unrenewed(other)), "{n}");
        assert_eq!(
            p.contains(&format!(
                "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, not renewed"
            )),
            their_loader == "grubx64.efi",
            "{p}"
        );
        assert!(!n.contains("is no copy of"), "{n}");
        let no_fb = format!(
            r#"{{"path": "EFI/{other}/grubx64.efi"}}, {{"path": "EFI/debian/grubx64.efi"}}"#
        );
        assert_eq!(id_of("debian", lsb, &no_fb), "debian");
    }
    // Ubuntu's grub-install writes the fallback by default, but is told not
    // to over another directory's loader (--no-extra-removable): the plan
    // says what Debian's does, not renewed, and a --reformat that reaches
    // GRUB's filesystem is refused alike.  A fallback that is a copy of
    // nothing found is written as ever: from 2.12 on (by grub2-common's
    // version), nothing says it is left as restored.
    let ubuntu_beside = |fb: &str| {
        format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI"{fb}}}, {{"path": "EFI/arch/grubx64.efi"}}, {{"path": "EFI/ubuntu/grubx64.efi"}}, {{"path": "EFI/ubuntu/shimx64.efi"}}"#
        )
    };
    let with_grub = |files: &str, version: &str, extra: &[&str]| {
        let j = json_of("ubuntu", lsb, files, true).replacen(
            r#""efi": {"entries": []}"#,
            &format!(r#""packages": {{"grub2-common": "{version}"}}, "efi": {{"entries": []}}"#),
            1,
        );
        assert!(j.contains(version));
        let b = built_from(&j, extra);
        (
            b.problems.join("\n"),
            b.notes.join("\n"),
            text(b.stage(Stage::Boot)),
        )
    };
    let refused =
        "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/arch's GRUB, ";
    let arch_fb = ubuntu_beside(r#", "same_as": "EFI/arch/grubx64.efi""#);
    let lone_fb = ubuntu_beside("");
    let reformat: &[&str] = &["--reformat", "/=ext4"];
    let plain = "\nchroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n";
    let kept = "--bootloader-id=ubuntu --no-nvram\n";
    for (v, ubuntus) in [
        ("2.12-1ubuntu7.3", true),
        ("2.14-2ubuntu2.1", true),
        ("2.06-2ubuntu7.2", true),
        ("2.12-9+deb13u2", false),
    ] {
        let (p, n, t) = with_grub(&arch_fb, v, &[]);
        assert!(
            n.contains(&unrenewed("arch")) && !n.contains("overwritten") && !p.contains("fallback"),
            "{p}\n{n}"
        );
        assert_eq!(t.contains("--no-extra-removable"), ubuntus, "{t}");
        assert_eq!(t.contains(plain), !ubuntus, "{t}");
        assert!(t.contains(kept), "{t}");
        let (p, n, _) = with_grub(&arch_fb, v, reformat);
        assert!(
            n.contains(&unrenewed("arch")) && p.contains(&format!("{refused}not renewed")),
            "{p}\n{n}"
        );
        let (p, n, t) = with_grub(&lone_fb, v, reformat);
        assert!(!p.contains("fallback"), "{p}");
        // Ubuntu's before 2.12, and Debian's: said to be left.
        assert_eq!(
            n.contains("left as restored"),
            !(v.starts_with("2.12-1ubuntu") || v.starts_with("2.14")),
            "{n}"
        );
        assert!(t.contains(plain), "{t}");
    }
    // Ubuntu beside Fedora: the ID's, though EFI/fedora comes first.
    let ubuntu = r#"{"path": "EFI/fedora/shimx64.efi"}, {"path": "EFI/ubuntu/shimx64.efi"}"#;
    assert_eq!(id_of("ubuntu", lsb, ubuntu), "ubuntu");
    // Linux Mint (ID linuxmint, GRUB_DISTRIBUTOR by lsb_release) in
    // EFI/ubuntu beside Debian's EFI/debian, different images: the
    // directory the booting fallback is a copy of (step 3); with no
    // fallback copy, the first, "debian" (the open item in
    // docs/design/sparky.md).
    let mint = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/ubuntu/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    assert_eq!(id_of("linuxmint", lsb, mint), "ubuntu");
    let mint_no_fb = r#"{"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi"}"#;
    assert_eq!(id_of("linuxmint", lsb, mint_no_fb), "debian");
    // EndeavourOS: its ID over GRUB_DISTRIBUTOR's 'Arch' (a leftover
    // EFI/arch beside it).
    let endeavour = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/endeavouros/grubx64.efi"}"#;
    assert_eq!(id_of("endeavouros", Some("Arch"), endeavour), "endeavouros");
    // The same with the fallback a copy of EFI/arch's GRUB: still its own.
    let endeavour_fb = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/arch/grubx64.efi"},
        {"path": "EFI/arch/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/endeavouros/grubx64.efi"}"#;
    assert_eq!(
        id_of("endeavouros", Some("Arch"), endeavour_fb),
        "endeavouros"
    );
    // Beside another system's different GRUB, with no ID naming either,
    // GRUB_DISTRIBUTOR's first word (the ESP's spelling), else the first.
    let two = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/other/grubx64.efi"}"#;
    assert_eq!(id_of("linuxmint", Some("Other"), two), "other");
    assert_eq!(id_of("linuxmint", Some("Other Linux"), two), "other");
    assert_eq!(id_of("linuxmint", None, two), "debian");
    // GRUB_DISTRIBUTOR's directory is not hidden by a fallback that is a
    // copy of another system's loader.
    let two_fb = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/other/grubx64.efi"}"#;
    assert_eq!(id_of("linuxmint", Some("Other"), two_fb), "other");
    // A Debian ID ranks above GRUB_DISTRIBUTOR's first word (the previous
    // rule gave "Other" here; EndeavourOS's 'Arch' shows GRUB_DISTRIBUTOR
    // can be a parent's).
    assert_eq!(id_of("debian", Some("Other"), two), "debian");
    // Two non-Debian directories, nothing to choose by: the first.
    let neither = r#"{"path": "EFI/one/grubx64.efi"}, {"path": "EFI/two/grubx64.efi", "same_as": "EFI/one/grubx64.efi"}"#;
    assert_eq!(id_of("debian", Some("Debian"), neither), "one");
    // A distributor computed by the shell is not guessed at, even where
    // its first word is literal.
    assert_eq!(id_of("fedora", Some("Two"), neither), "two");
    assert_eq!(
        id_of("fedora", Some("Two $(cat /etc/edition)"), neither),
        "one"
    );
    assert_eq!(
        id_of("fedora", Some("Two `cat /etc/edition`"), neither),
        "one"
    );
}

/// c1-holt-d13stack-esp (OtterGrind1 20261208): a source with two ESPs,
/// /boot/efi and a copy at /boot/efi2 (debian13-stack), lists them in the
/// dump in its mount order, which its boot decides: /boot/efi2 first
/// there.  The boot stage's grub-install goes on /boot/efi all the same,
/// the ESP the source's own grub-install uses (its default
/// --efi-directory, and what Debian's grub-efi package hook runs), so the
/// restore leaves /boot/efi2 as the source had it, not half renewed
/// (EFI/debian/grubx64.efi the installed package's, EFI/BOOT's the old).
#[test]
fn grub_install_goes_on_boot_efi_whatever_the_mount_order() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let boot_of = |json: &str| text(built_from(json, &[]).stage(Stage::Boot));
    let want = "grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n";
    let t = boot_of(&j);
    assert!(t.contains(want), "{t}");
    let mut v = crate::json::parse(&j).unwrap();
    let Some(Value::Arr(esps)) = v.at_mut(&["boot", "esps"]) else {
        panic!("no boot.esps")
    };
    assert_eq!(esps.len(), 2);
    esps.reverse();
    let t = boot_of(&v.compact());
    assert!(t.contains(want), "{t}");
    assert!(!t.contains("--efi-directory=/boot/efi2"), "{t}");
}

/// Review D1 of c1-holt-d13stack-esp: with no NVRAM entry naming a file,
/// --bootloader-id is read off GRUB's own ESP (`grub_esp`, /boot/efi), the
/// one --efi-directory names, not off whichever ESP the dump lists first:
/// else a /boot/efi2 listed first, its loader in EFI/other, would have the
/// plan write EFI/other onto /boot/efi, which the source never had there.
#[test]
fn bootloader_id_comes_from_grub_esp_whatever_the_mount_order() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    let Some(Value::Arr(esps)) = v.at_mut(&["boot", "esps"]) else {
        panic!("no boot.esps")
    };
    assert_eq!(esps.len(), 2);
    esps.reverse();
    assert_eq!(s(&esps[0], "mounted_at").as_deref(), Some("/boot/efi2"));
    let Some(Value::Arr(files)) = esps[0].at_mut(&["contents", "files"]) else {
        panic!("no files on /boot/efi2")
    };
    let mut renamed = 0;
    for f in files {
        if let Some(Value::Str(p)) = f.get_mut("path") {
            if let Some(rest) = p.strip_prefix("EFI/debian/") {
                *p = format!("EFI/other/{rest}");
                renamed += 1;
            }
        }
    }
    assert!(renamed > 0);
    let t = text(built_from(&v.compact(), &[]).stage(Stage::Boot));
    assert!(
        t.contains("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n"),
        "{t}"
    );
    assert!(!t.contains("--bootloader-id=other"), "{t}");
}
