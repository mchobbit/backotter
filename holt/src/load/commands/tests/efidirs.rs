//! Tests of commands/efidirs.rs.

use super::{at_mut, built_from, corpus, id_written, json, set, text, uefi_sample};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::names::s;

// GRUB's directory on the ESP, by the firmware's entries.

const WINDOWS: &str = r#"{"number": "0000", "description": "Windows", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"}"#;

/// The entry NUMBER, for LOADER in EFI/DIR on vda1.
fn entry(number: &str, dir: &str, loader: &str) -> String {
    format!(
        r#"{{"number": "{number}", "description": "{dir}", "file": "\\EFI\\{dir}\\{loader}", "partition": {{"device": "vda1"}}}}"#
    )
}

/// The directory that GRUB is written to with ENTRIES, ORDER the rest of the
/// firmware's variables, and FILES on the ESP.
fn id_by_entries(entries: &[&str], order: &str, files: &[&str]) -> String {
    let entries = entries.join(", ");
    let efi = format!(r#"{{"entries": [{entries}], {order}}}"#);
    id_written(&built_from(&uefi_sample(files, &efi), &[]))
}

#[test]
fn bootloader_id_comes_from_the_layouts_own_disks() {
    let ubuntu = entry("0003", "ubuntu", "shimx64.efi");
    // The stale entry listed first is on no disk of the layout.
    let order = r#""boot_order": ["0000", "0003"]"#;
    assert_eq!(id_by_entries(&[WINDOWS, &ubuntu], order, &[]), "ubuntu");
}

#[test]
fn bootloader_id_is_the_booted_entrys_or_the_first_in_boot_order() {
    // autorewritten
    let zorin = entry("0002", "zorin", "shimx64.efi");
    let ubuntu = entry("0003", "ubuntu", "shimx64.efi");
    for order in [
        r#""boot_current": "0003", "boot_order": ["0002", "0003"]"#,
        r#""boot_order": ["0003", "0002"]"#,
    ] {
        let id = id_by_entries(&[&zorin, &ubuntu], order, &[]);
        assert_eq!(id, "ubuntu", "{order}");
    }
}

/// Nor is there an ESP.
#[test]
fn bootloader_id_without_an_entry_or_an_esp_is_the_systems_id() {
    let efi = format!(r#"{{"entries": [{WINDOWS}], "boot_order": ["0000"]}}"#);
    let mut v = uefi_sample(&[], &efi);
    set(&mut v, "boot.esps", Value::Arr(vec![]));
    assert_eq!(id_written(&built_from(&v, &[])), "debian");
}

/// Nothing on the layout's disks: what's on the ESP, or the system's ID.  In
/// the source's spelling (`BigLinux`'s); EFI and BOOT matched without case.
#[test]
fn bootloader_id_without_an_entry_is_the_esps() {
    // autorewritten
    let order = r#""boot_order": ["0000"]"#;
    for (files, id) in [
        (
            &["EFI/BOOT/BOOTX64.EFI", "EFI/ubuntu/shimx64.efi"][..],
            "ubuntu",
        ),
        (
            &["efi/Boot/bootx64.efi", "efi/BigLinux/grubx64.efi"],
            "BigLinux",
        ),
        (&[], "debian"),
    ] {
        assert_eq!(id_by_entries(&[WINDOWS], order, files), id, "{files:?}");
    }
}

#[test]
fn bootloader_id_is_spelled_as_the_entry_has_it() {
    let big = entry("0004", "BigLinux", "grubx64.efi");
    let order = r#""boot_order": ["0004"]"#;
    assert_eq!(id_by_entries(&[&big], order, &[]), "BigLinux");
}

/// elementary OS (docs/design/elementary.md): distinst maps "elementary
/// OS" to ubuntu, so the entry it labels "elementary OS 8" is shim in
/// EFI/ubuntu.
#[test]
fn bootloader_id_is_no_entrys_label() {
    let elementary = entry("0001", "ubuntu", "shimx64.efi").replace(
        r#""description": "ubuntu""#,
        r#""description": "elementary OS 8""#,
    );
    let order = r#""boot_current": "0001", "boot_order": ["0000", "0001"]"#;
    assert_eq!(id_by_entries(&[WINDOWS, &elementary], order, &[]), "ubuntu");
}

// No NVRAM entry on the layout's disks and several ESP directories holding the
// loader (docs/design/sparky.md): the one Calamares's GRUB_DISTRIBUTOR (with a
// space, '/', '(' or ')', mapped as its efi_label does) names, else the one
// the os-release ID names, else the one GRUB_DISTRIBUTOR's first word names (a
// value without $ or backtick), else, of those the fallback loader is a copy
// of (when it is of any), one other than "debian" that holds the same image
// (esp_inventory's same_as), else the first; spelled as the ESP spells it.
// Never another system's directory when the source's is named, even a stale
// one of its own winning (user, 2026-12-13).  One directory is taken whatever
// the rest says.

/// Debian's own `GRUB_DISTRIBUTOR`.
const LSB: Option<&str> = Some("`lsb_release -i -s 2> /dev/null || echo Debian`");

/// A source of the system OS, with FILES on its ESP (`esp_files`) and no boot
/// entry.
fn source(os: &str, distributor: Option<&str>, files: &[&str]) -> Value {
    // autorewritten
    // One the load supports for each.
    let version = match os {
        "debian" => "13",
        "sparky" => "8",
        "linuxmint" => "22",
        "ubuntu" => "24.04",
        "fedora" => "44",
        "kali" => "2026.1",
        _ => "",
    };
    let mut v = uefi_sample(files, r#"{"entries": []}"#);
    set(&mut v, "os.id", os);
    set(&mut v, "os.version_id", version);
    if let Some(distributor) = distributor {
        set(&mut v, "boot.grub.default_grub", Value::Obj(vec![]));
        let variable = "boot.grub.default_grub.GRUB_DISTRIBUTOR";
        set(&mut v, variable, distributor);
    }
    v
}

/// `source` whose /boot is a /srv, so that GRUB reads /boot from /.
fn source_with_boot_on_root(os: &str, distributor: Option<&str>, files: &[&str]) -> Value {
    let mut v = source(os, distributor, files);
    set(&mut v, "storage.fstab.1.file", "/srv");
    v
}

/// The directory that GRUB is written to.
fn id(os: &str, distributor: Option<&str>, files: &[&str]) -> String {
    id_written(&built_from(&source(os, distributor, files), &[]))
}

fn notes(os: &str, distributor: Option<&str>, files: &[&str]) -> Vec<String> {
    built_from(&source(os, distributor, files), &[]).notes
}

/// The note that the fallback stays as it was.
fn not_renewed(other: &str) -> String {
    format!(
        "the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s loader, not renewed"
    )
}

/// `SparkyLinux`: securebootfix's EFI/debian a copy of EFI/sparky, listed
/// first (`Sys::list` is case-sensitive), the fallback a copy of GRUB.
const SPARKY: [&str; 5] = [
    "EFI/boot/bootx64.efi = EFI/debian/grubx64.efi",
    "EFI/debian/grubx64.efi = EFI/boot/bootx64.efi",
    "EFI/debian/shimx64.efi = EFI/sparky/shimx64.efi",
    "EFI/sparky/grubx64.efi = EFI/boot/bootx64.efi",
    "EFI/sparky/shimx64.efi = EFI/debian/shimx64.efi",
];

/// The same with the fallback a copy of EFI/debian's GRUB alone.
fn sparky_with_debians_fallback() -> [&'static str; 5] {
    let mut files = SPARKY;
    files[3] = "EFI/sparky/grubx64.efi";
    files
}

/// Its ID names EFI/sparky, spelled as the ESP spells it (Calamares passed
/// --bootloader-id=Sparky: the same directory on FAT), whatever the fallback
/// is a copy of.
#[test]
fn sparkys_directory_is_its_ids() {
    // autorewritten
    for distributor in [Some("Sparky"), Some("sparky linux"), LSB, None] {
        assert_eq!(
            id("sparky", distributor, &SPARKY),
            "sparky",
            "{distributor:?}"
        );
    }
    let debians_fallback = sparky_with_debians_fallback();
    assert_eq!(id("sparky", LSB, &debians_fallback), "sparky");
    // Without case, whatever the dump's order: another image, listed last.
    let upper = ["EFI/debian/grubx64.efi", "EFI/Sparky/grubx64.efi"];
    assert_eq!(id("sparky", LSB, &upper), "Sparky");
}

#[test]
fn a_fallback_that_isnt_renewed_is_said() {
    let sparkys = notes("sparky", LSB, &SPARKY);
    assert_lacks!(sparkys, "booting fallback");
    let debians = notes("sparky", LSB, &sparky_with_debians_fallback());
    assert_has!(debians, not_renewed("debian"));
}

/// `GRUB_DISTRIBUTOR`'s, else not "debian" (the same image), as the ESP spells
/// them.
#[test]
fn an_id_that_names_no_directory_leaves_it_to_the_images() {
    assert_eq!(id("linuxmint", Some("Sparky"), &SPARKY), "sparky");
    assert_eq!(id("linuxmint", LSB, &SPARKY), "sparky");
    // The fallback's directory (step 3), not the one holding EFI/debian's
    // image (step 5, which would say "sparky").
    let debians_fallback = sparky_with_debians_fallback();
    assert_eq!(id("linuxmint", LSB, &debians_fallback), "debian");
}

#[test]
fn a_debian_alone_is_in_its_directory() {
    // autorewritten
    let alone = ["EFI/debian/grubx64.efi", "EFI/debian/shimx64.efi"];
    assert_eq!(id("debian", LSB, &alone), "debian");
    assert_eq!(id("debian", Some("Sparky"), &alone), "debian");
    let with_fallback = [
        "EFI/BOOT/BOOTX64.EFI = EFI/debian/shimx64.efi",
        "EFI/debian/grubx64.efi",
        "EFI/debian/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
    ];
    assert_eq!(id("debian", LSB, &with_fallback), "debian");
}

/// Debian beside a derivative using Debian's signed shim (Kali's EFI/kali, the
/// shims byte copies, its own GRUB; `GRUB_DISTRIBUTOR` as Kali's runs the
/// shell): each its own.  Debian's GRUB is never written into EFI/kali.
#[test]
fn debian_and_kali_each_keep_their_own_directory() {
    // autorewritten
    let kali_filtered = Some("( . /etc/os-release && echo ${NAME} )");
    for (fallback, files) in [
        (
            "none",
            &[
                "EFI/debian/grubx64.efi",
                "EFI/debian/shimx64.efi = EFI/kali/shimx64.efi",
                "EFI/kali/grubx64.efi",
                "EFI/kali/shimx64.efi = EFI/debian/shimx64.efi",
            ][..],
        ),
        (
            "the shim",
            &[
                "EFI/BOOT/BOOTX64.EFI = EFI/debian/shimx64.efi",
                "EFI/debian/grubx64.efi",
                "EFI/debian/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
                "EFI/kali/grubx64.efi",
                "EFI/kali/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
            ],
        ),
        (
            "Debian's GRUB alone",
            &[
                "EFI/BOOT/BOOTX64.EFI = EFI/debian/grubx64.efi",
                "EFI/debian/grubx64.efi = EFI/BOOT/BOOTX64.EFI",
                "EFI/debian/shimx64.efi = EFI/kali/shimx64.efi",
                "EFI/kali/grubx64.efi",
                "EFI/kali/shimx64.efi = EFI/debian/shimx64.efi",
            ],
        ),
    ] {
        for distributor in [kali_filtered, LSB] {
            let debians = id("debian", distributor, files);
            assert_eq!(debians, "debian", "fallback {fallback}, {distributor:?}");
        }
        let kalis = id("kali", kali_filtered, files);
        assert_eq!(kalis, "kali", "fallback {fallback}");
    }
}

/// `pearOS` `NiceC0re` (ID arch; Calamares's `GRUB_DISTRIBUTOR` 'pearOS
/// `NiceC0re`' and --bootloader-id=pearOS_NiceC0re) beside a real Arch's
/// EFI/arch: its own directory, as the ESP spells it, though the ID names
/// Arch's.
#[test]
fn a_calamares_label_names_its_directory() {
    // autorewritten
    let pear = ["EFI/arch/grubx64.efi", "EFI/pearOS_NiceC0re/grubx64.efi"];
    let pear_low = ["EFI/arch/grubx64.efi", "EFI/pearos_nicec0re/grubx64.efi"];
    let parens = ["EFI/arch/grubx64.efi", "EFI/Foo_Lx__x-y_/grubx64.efi"];
    for (distributor, files, want) in [
        ("pearOS NiceC0re", &pear, "pearOS_NiceC0re"),
        ("pearOS NiceC0re", &pear_low, "pearos_nicec0re"),
        // One word: Arch's own.
        ("Arch", &pear, "arch"),
        // Calamares's efi_label maps char by char: two spaces and a trailing
        // one would have made EFI/pearOS__NiceC0re_, so the ID's step
        // decides.
        ("pearOS  NiceC0re ", &pear, "arch"),
        // '/', '(' and ')' made '-', '_' and '_', as efi_label does.
        ("Foo Lx (x/y)", &parens, "Foo_Lx__x-y_"),
        // Only a literal value: one the shell computes is not guessed at.
        ("pearOS $(echo NiceC0re)", &pear, "arch"),
    ] {
        let id = id("arch", Some(distributor), files);
        assert_eq!(id, want, "{distributor:?} {files:?}");
    }
}

#[test]
fn an_ids_directory_goes_before_the_distributors_first_word() {
    // autorewritten
    // Though EFI/fedora comes first.
    let ubuntu = ["EFI/fedora/shimx64.efi", "EFI/ubuntu/shimx64.efi"];
    assert_eq!(id("ubuntu", LSB, &ubuntu), "ubuntu");
    // EndeavourOS's 'Arch', a leftover EFI/arch beside it, the fallback a
    // copy of that one's GRUB or not.
    let endeavour = ["EFI/arch/grubx64.efi", "EFI/endeavouros/grubx64.efi"];
    let with_archs_fallback = [
        "EFI/BOOT/BOOTX64.EFI = EFI/arch/grubx64.efi",
        "EFI/arch/grubx64.efi = EFI/BOOT/BOOTX64.EFI",
        "EFI/endeavouros/grubx64.efi",
    ];
    for files in [&endeavour[..], &with_archs_fallback] {
        assert_eq!(id("endeavouros", Some("Arch"), files), "endeavouros");
    }
    // GRUB_DISTRIBUTOR can be a parent's, as that one is, so Debian's ID is
    // above it too (the previous rule gave "Other" here).
    let two = ["EFI/debian/grubx64.efi", "EFI/other/grubx64.efi"];
    assert_eq!(id("debian", Some("Other"), &two), "debian");
}

/// Beside another system's different GRUB, with no ID naming either:
/// `GRUB_DISTRIBUTOR`'s first word (the ESP's spelling), else the first.
#[test]
fn the_distributors_first_word_names_a_directory() {
    // autorewritten
    let two = ["EFI/debian/grubx64.efi", "EFI/other/grubx64.efi"];
    assert_eq!(id("linuxmint", Some("Other"), &two), "other");
    assert_eq!(id("linuxmint", Some("Other Linux"), &two), "other");
    assert_eq!(id("linuxmint", None, &two), "debian");
    // Not hidden by a fallback that is a copy of another system's loader.
    let with_debians_fallback = [
        "EFI/BOOT/BOOTX64.EFI = EFI/debian/grubx64.efi",
        "EFI/debian/grubx64.efi = EFI/BOOT/BOOTX64.EFI",
        "EFI/other/grubx64.efi",
    ];
    assert_eq!(
        id("linuxmint", Some("Other"), &with_debians_fallback),
        "other"
    );
}

/// A distributor computed by the shell is not guessed at, even where its first
/// word is literal.
#[test]
fn with_nothing_to_choose_by_the_first_directory_is_taken() {
    // autorewritten
    let neither = [
        "EFI/one/grubx64.efi",
        "EFI/two/grubx64.efi = EFI/one/grubx64.efi",
    ];
    for (os, distributor, want) in [
        ("debian", "Debian", "one"),
        ("fedora", "Two", "two"),
        ("fedora", "Two $(cat /etc/edition)", "one"),
        ("fedora", "Two `cat /etc/edition`", "one"),
    ] {
        let id = id(os, Some(distributor), &neither);
        assert_eq!(id, want, "{os}, {distributor}");
    }
}

/// Linux Mint (ID linuxmint, `GRUB_DISTRIBUTOR` by `lsb_release`) in EFI/ubuntu
/// beside Debian's EFI/debian, different images: the directory the booting
/// fallback is a copy of (step 3); with no fallback copy, the first, "debian"
/// (the open item in docs/design/sparky.md).
#[test]
fn mints_directory_is_the_one_its_fallback_is_a_copy_of() {
    // autorewritten
    let with_fallback = [
        "EFI/BOOT/BOOTX64.EFI = EFI/ubuntu/shimx64.efi",
        "EFI/debian/grubx64.efi",
        "EFI/debian/shimx64.efi",
        "EFI/ubuntu/grubx64.efi",
        "EFI/ubuntu/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
    ];
    assert_eq!(id("linuxmint", LSB, &with_fallback), "ubuntu");
    let without = [
        "EFI/debian/grubx64.efi",
        "EFI/debian/shimx64.efi",
        "EFI/ubuntu/grubx64.efi",
        "EFI/ubuntu/shimx64.efi",
    ];
    assert_eq!(id("linuxmint", LSB, &without), "debian");
}

// The booting fallback, when it is another directory's than the one that GRUB
// is written to: left, and said.  A --reformat of the filesystem GRUB reads
// /boot from makes it a problem where it is a GRUB.

/// Arch installed with --bootloader-id=GRUB, its GRUB also copied to EFI/BOOT,
/// beside a leftover EFI/arch.
const ARCH: [&str; 3] = [
    "EFI/BOOT/BOOTX64.EFI = EFI/GRUB/grubx64.efi",
    "EFI/GRUB/grubx64.efi = EFI/BOOT/BOOTX64.EFI",
    "EFI/arch/grubx64.efi",
];

/// The problem with EFI/OTHER's GRUB as the fallback under a --reformat.
fn reformat_problem(other: &str) -> String {
    format!(
        "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, not renewed"
    )
}

/// Neither a problem nor a note of B is about the fallback.
#[track_caller]
fn assert_no_word_of_the_fallback(b: &Built, case: &str) {
    assert_lacks!(b.problems, "booting fallback", "{case}");
    assert_lacks!(b.notes, "booting fallback", "{case}");
}

/// The ID's, the stale "arch", and the fallback isn't renewed, which the plan
/// says.  The price of the user's rule (2026-12-13): never another system's
/// directory, so a directory the ID names is taken over the one the fallback
/// copies, which can be another system's on a shared ESP.
#[test]
fn a_stale_directory_of_the_ids_is_taken_over_the_fallbacks() {
    // autorewritten
    let b = built_from(&source("arch", Some("Arch"), &ARCH), &[]);
    assert_eq!(id_written(&b), "arch");
    let boot = text(b.stage(Stage::Boot));
    assert_lacks!(boot, "EFI/BOOT/BOOTX64.EFI");
    assert_lacks!(boot, "EFI/GRUB");
    assert_has!(b.notes, not_renewed("GRUB"));

    let no_fallback = ["EFI/GRUB/grubx64.efi", "EFI/arch/grubx64.efi"];
    let b = built_from(&source("arch", Some("Arch"), &no_fallback), &[]);
    assert_eq!(id_written(&b), "arch");
    assert_lacks!(b.notes, "booting fallback");
}

/// Of the file system GRUB reads /boot from, here /; with --removable, the
/// source's GRUB is written to the fallback path.
#[test]
fn a_reformat_of_grubs_filesystem_refuses_a_fallback_not_renewed() {
    // autorewritten
    let arch = source_with_boot_on_root("arch", Some("Arch"), &ARCH);
    let b = built_from(&arch, &["--reformat", "/=ext4"]);
    assert_has!(b.problems, reformat_problem("GRUB"));
    assert_has!(b.notes, not_renewed("GRUB"));

    let of_another = built_from(&arch, &["--reformat", "/srv=xfs"]);
    assert_lacks!(of_another.problems, "booting fallback");
    assert_has!(of_another.notes, not_renewed("GRUB"));

    let args = ["--reformat", "/=ext4", "--removable"];
    assert_no_word_of_the_fallback(&built_from(&arch, &args), "--removable");
    assert_lacks!(built_from(&arch, &[]).problems, "booting fallback");
}

/// The layout not saying which device / is on (no `resolves_to`, as a gpt-auto
/// root's): any --reformat is taken to reach it.
#[test]
fn a_reformat_reaches_a_root_on_no_known_device() {
    let mut arch = source_with_boot_on_root("arch", Some("Arch"), &ARCH);
    set(&mut arch, "storage.fstab.0.resolves_to", Value::Null);
    let b = built_from(&arch, &["--reformat", "/srv=xfs"]);
    assert_has!(b.problems, reformat_problem("GRUB"));
}

/// The fallback, whatever it copies, is nobody's question then, even under
/// --reformat.
#[test]
fn a_boot_entry_names_grubs_directory_whatever_the_fallback() {
    let mut arch = source_with_boot_on_root("arch", Some("Arch"), &ARCH);
    let entries = format!("[{}]", entry("0001", "arch", "grubx64.efi"));
    set(&mut arch, "boot.efi.entries", json(&entries));
    set(&mut arch, "boot.efi.boot_order", vec!["0001"]);
    let b = built_from(&arch, &["--reformat", "/=ext4"]);
    assert_no_word_of_the_fallback(&b, "with an entry");
    assert_eq!(id_written(&b), "arch");
}

const LEFT_AS_RESTORED: &str = "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is no copy of EFI/arch's loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there";

/// Arch installed with grub-install --removable alone: its GRUB only at
/// EFI/BOOT/BOOTX64.EFI, a stale EFI/arch the single candidate.  The fallback,
/// a copy of no found directory's loader, is left as restored (`renew`'s
/// compare finds it unlike EFI/arch's GRUB): under a --reformat reaching
/// GRUB's filesystem, said, never a problem; nothing without --reformat or
/// with --removable.
#[test]
fn a_fallback_that_is_a_copy_of_nothing_is_said_under_a_reformat() {
    // autorewritten
    let files = ["EFI/BOOT/BOOTX64.EFI", "EFI/arch/grubx64.efi"];
    assert_eq!(id("arch", Some("Arch"), &files), "arch");
    let arch = source_with_boot_on_root("arch", Some("Arch"), &files);
    let b = built_from(&arch, &["--reformat", "/=ext4"]);
    assert_has!(b.notes, LEFT_AS_RESTORED);
    assert_lacks!(b.problems, "booting fallback");

    assert_no_word_of_the_fallback(&built_from(&arch, &[]), "no --reformat");
    let of_another = built_from(&arch, &["--reformat", "/srv=xfs"]);
    assert_lacks!(of_another.notes, "is no copy of");
    let args = ["--reformat", "/=ext4", "--removable"];
    assert_no_word_of_the_fallback(&built_from(&arch, &args), "--removable");
}

/// GRUB goes to EFI/debian, the same said.
#[test]
fn a_fallback_with_no_directory_beside_it_is_said_under_a_reformat() {
    let files = ["EFI/BOOT/BOOTX64.EFI"];
    let arch = source_with_boot_on_root("arch", Some("Arch"), &files);
    let b = built_from(&arch, &["--reformat", "/=ext4"]);
    assert_has!(
        b.notes,
        LEFT_AS_RESTORED.replace("EFI/arch's", "EFI/debian's")
    );
}

/// A copy of bootmgfw.efi, either way round: its own, nothing said.
#[test]
fn windowss_fallback_is_nobodys_question() {
    // autorewritten
    let bootmgfw = "EFI/Microsoft/Boot/bootmgfw.efi = EFI/BOOT/BOOTX64.EFI";
    for fallback in [
        "EFI/BOOT/BOOTX64.EFI = EFI/Microsoft/Boot/bootmgfw.efi",
        "EFI/BOOT/BOOTX64.EFI",
    ] {
        let files = [fallback, bootmgfw, "EFI/arch/grubx64.efi"];
        let arch = source_with_boot_on_root("arch", Some("Arch"), &files);
        let b = built_from(&arch, &["--reformat", "/=ext4"]);
        assert_no_word_of_the_fallback(&b, fallback);
    }
}

/// Debian beside another system's different GRUB or shim, whether that sorts
/// first or not and whether the fallback is a copy of Debian's loader, of the
/// other's, or of neither: always Debian's.  Debian's GRUB is never written
/// into the other system's directory; a fallback that is the other's is left,
/// and said.  Arch's fallback is a copy of its GRUB (Arch ships no shim),
/// Zorin's of its shim.
#[test]
fn debians_directory_beside_another_systems_is_debians() {
    // autorewritten
    for (other, loader) in [("arch", "grubx64.efi"), ("zorin", "shimx64.efi")] {
        let others_grub = format!("EFI/{other}/grubx64.efi");
        let neithers = [&*others_grub, "EFI/debian/grubx64.efi"];
        assert_eq!(id("debian", LSB, &neithers), "debian", "{other}");

        let debians = [
            "EFI/BOOT/BOOTX64.EFI = EFI/debian/shimx64.efi",
            &others_grub,
            "EFI/debian/grubx64.efi",
            "EFI/debian/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
        ];
        assert_eq!(id("debian", LSB, &debians), "debian", "{other}");
        assert_lacks!(notes("debian", LSB, &debians), "booting fallback");

        let others = others_fallback(other, loader);
        let others: Vec<&str> = others.iter().map(String::as_str).collect();
        assert_eq!(id("debian", LSB, &others), "debian", "{other}");
        assert_has!(notes("debian", LSB, &others), not_renewed(other));
    }
}

/// An ESP of Debian's and OTHER's, the fallback a copy of OTHER's LOADER.
fn others_fallback(other: &str, loader: &str) -> Vec<String> {
    // autorewritten
    let mut files = vec![
        format!("EFI/BOOT/BOOTX64.EFI = EFI/{other}/{loader}"),
        "EFI/debian/grubx64.efi".into(),
        "EFI/debian/shimx64.efi".into(),
    ];
    if loader != "grubx64.efi" {
        files.push(format!("EFI/{other}/grubx64.efi"));
    }
    files.push(format!("EFI/{other}/{loader} = EFI/BOOT/BOOTX64.EFI"));
    files
}

/// With --reformat of the filesystem GRUB reads /boot from: a fallback that is
/// the other's shim is said only (no problem, whose only escape, --removable,
/// would overwrite it); one that is the other's GRUB is a problem too, since
/// it may as well be this system's own (Arch's is the false positive of the
/// open item in docs/design/sparky.md).
#[test]
fn a_reformat_refuses_another_systems_grub_as_the_fallback_but_not_its_shim() {
    // autorewritten
    for (other, loader) in [("arch", "grubx64.efi"), ("zorin", "shimx64.efi")] {
        let files = others_fallback(other, loader);
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let debian = source_with_boot_on_root("debian", LSB, &files);
        let b = built_from(&debian, &["--reformat", "/=btrfs"]);
        assert_has!(b.notes, not_renewed(other));
        assert_lacks!(b.notes, "is no copy of", "{other}");
        if loader == "grubx64.efi" {
            assert_has!(b.problems, reformat_problem(other));
        } else {
            assert_lacks!(b.problems, reformat_problem(other));
        }
    }
}

// Ubuntu's grub-install writes the fallback by default, but is told not to
// over another directory's loader (--no-extra-removable): the plan says what
// Debian's does, not renewed, and a --reformat that reaches GRUB's filesystem
// is refused alike.

/// The plan of an Ubuntu whose GRUB is VERSION, the fallback FALLBACK, beside
/// an Arch.
fn ubuntu_beside_arch(version: &str, fallback: &str, args: &[&str]) -> Built {
    // autorewritten
    let files = [
        fallback,
        "EFI/arch/grubx64.efi",
        "EFI/ubuntu/grubx64.efi",
        "EFI/ubuntu/shimx64.efi",
    ];
    let mut v = source_with_boot_on_root("ubuntu", LSB, &files);
    set(&mut v, "boot.packages", Value::Obj(vec![]));
    set(&mut v, "boot.packages.grub2-common", version);
    built_from(&v, args)
}

const PLAIN_GRUB_INSTALL: &str = "\nchroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n";

#[test]
fn ubuntus_grub_install_is_told_to_leave_anothers_fallback() {
    // autorewritten
    let archs = "EFI/BOOT/BOOTX64.EFI = EFI/arch/grubx64.efi";
    for (version, is_ubuntus) in [
        ("2.12-1ubuntu7.3", true),
        ("2.14-2ubuntu2.1", true),
        ("2.06-2ubuntu7.2", true),
        ("2.12-9+deb13u2", false),
    ] {
        let b = ubuntu_beside_arch(version, archs, &[]);
        assert_has!(b.notes, not_renewed("arch"), "{version}");
        assert_lacks!(b.notes, "overwritten", "{version}");
        assert_lacks!(b.problems, "fallback", "{version}");
        let boot = text(b.stage(Stage::Boot));
        if is_ubuntus {
            assert_has!(boot, "--no-extra-removable", "{version}");
            assert_lacks!(boot, PLAIN_GRUB_INSTALL, "{version}");
        } else {
            assert_lacks!(boot, "--no-extra-removable", "{version}");
            assert_has!(boot, PLAIN_GRUB_INSTALL, "{version}");
        }
        assert_has!(boot, "--bootloader-id=ubuntu --no-nvram\n", "{version}");

        let b = ubuntu_beside_arch(version, archs, &["--reformat", "/=ext4"]);
        assert_has!(b.notes, not_renewed("arch"), "{version}");
        assert_has!(b.problems, reformat_problem("arch"), "{version}");
    }
}

/// It is written as ever: from 2.12 on (by grub2-common's version), nothing
/// says it is left as restored; Ubuntu's before, and Debian's, leave it.
#[test]
fn a_fallback_that_is_a_copy_of_nothing_is_overwritten_by_ubuntus_grub() {
    // autorewritten
    for (version, is_left) in [
        ("2.12-1ubuntu7.3", false),
        ("2.14-2ubuntu2.1", false),
        ("2.06-2ubuntu7.2", true),
        ("2.12-9+deb13u2", true),
    ] {
        let args = ["--reformat", "/=ext4"];
        let b = ubuntu_beside_arch(version, "EFI/BOOT/BOOTX64.EFI", &args);
        assert_lacks!(b.problems, "fallback", "{version}");
        let said = b.notes.iter().any(|n| n.contains("left as restored"));
        assert_eq!(said, is_left, "{version}: {:?}", b.notes);
        assert_has!(text(b.stage(Stage::Boot)), PLAIN_GRUB_INSTALL, "{version}");
    }
}

// A source with two ESPs, /boot/efi and a copy at /boot/efi2 (debian13-stack),
// lists them in the dump in its mount order, which its boot decides:
// /boot/efi2 first there.

const DEBIANS_GRUB_INSTALL: &str = "grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n";

/// debian13-stack's ESPs the other way round.
fn with_efi2_first() -> Value {
    let mut v = corpus("debian13-stack");
    let esps = at_mut(&mut v, "boot.esps").as_array_mut().unwrap();
    esps.reverse();
    let mounted_at: Vec<_> = esps.iter().map(|e| s(e, "mounted_at").unwrap()).collect();
    assert_eq!(mounted_at, ["/boot/efi2", "/boot/efi"]);
    v
}

/// c1-holt-d13stack-esp (`OtterGrind1` 20261208): the boot stage's grub-install
/// goes on /boot/efi all the same, the ESP the source's own grub-install uses
/// (its default --efi-directory, and what Debian's grub-efi package hook
/// runs), so the restore leaves /boot/efi2 as the source had it, not half
/// renewed (EFI/debian/grubx64.efi the installed package's, EFI/BOOT's the
/// old).
#[test]
fn grub_install_goes_on_boot_efi_whatever_the_mount_order() {
    for v in [corpus("debian13-stack"), with_efi2_first()] {
        let boot = text(built_from(&v, &[]).stage(Stage::Boot));
        assert_has!(boot, DEBIANS_GRUB_INSTALL);
        assert_lacks!(boot, "--efi-directory=/boot/efi2");
    }
}

/// Review D1 of c1-holt-d13stack-esp: with no NVRAM entry naming a file,
/// --bootloader-id is read off GRUB's own ESP (`grub_esp`, /boot/efi), the
/// one --efi-directory names, not off whichever ESP the dump lists first:
/// else a /boot/efi2 listed first, its loader in EFI/other, would have the
/// plan write EFI/other onto /boot/efi, which the source never had there.
#[test]
fn bootloader_id_comes_from_grub_esp_whatever_the_mount_order() {
    let mut v = with_efi2_first();
    let on_efi2 = at_mut(&mut v, "boot.esps.0.contents.files");
    let renamed = on_efi2.compact().replace("\"EFI/debian/", "\"EFI/other/");
    assert_has!(renamed, "EFI/other/");
    *on_efi2 = json(&renamed);
    let boot = text(built_from(&v, &[]).stage(Stage::Boot));
    assert_has!(boot, DEBIANS_GRUB_INSTALL);
    assert_lacks!(boot, "--bootloader-id=other");
}
