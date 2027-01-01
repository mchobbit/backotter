//! Tests of commands/efistart.rs: which directory of the ESP GRUB goes to when
//! the source was started by another system's boot entry, and what starts this
//! system then (user, 2026-12-14 and 2026-12-15; docs/design/sparky.md).

use super::{
    at_mut, boot_text, built_from, built_on, esp_files, esp_of, id_written, json, notes_of, set,
    started_from, text, with_esp_files,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;

// The loaders that boot entries are for, and the same files on the ESP.
const UBUNTU: &str = r"\EFI\ubuntu\shimx64.efi";
const DEBIAN: &str = r"\EFI\debian\shimx64.efi";
const FALLBACK: &str = r"\EFI\BOOT\BOOTX64.EFI";
const UBUNTU_SHIM: &str = "EFI/ubuntu/shimx64.efi";
const DEBIAN_SHIM: &str = "EFI/debian/shimx64.efi";

/// What the plan says when a boot entry's directory is passed over.
const PASSED_OVER: &str =
    "this system's own directory: the boot entry that started the source names";

/// What it says of a first entry whose menu isn't restored.
const FIRST: &str = "the first in the source's boot order that starts anything";

/// Ubuntu's GRUB before 2.12, which doesn't write the fallback, in place of
/// the dump's, which does.
fn with_older_grub(v: &Value) -> Value {
    json(&v.compact().replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2"))
}

/// The loaders of B's efibootmgr --create, in the order made (so the last is
/// first in the boot order).
fn created(b: &Built) -> Vec<String> {
    let boot = boot_text(b);
    let creates = boot
        .lines()
        .filter(|l| l.contains("efibootmgr --quiet --create"));
    let loaders = creates.filter_map(|l| l.split("--loader '").nth(1)?.split('\'').next());
    loaders.map(str::to_string).collect()
}

/// B's boot stage leaves the other system's files as they are.
#[track_caller]
fn assert_debians_files_are_left(b: &Built) {
    let boot = boot_text(b);
    let mut commands = boot.lines().filter(|l| !l.starts_with('#'));
    assert!(!commands.any(|l| l.contains("EFI/debian")), "{boot}");
}

// Whose the fallback is goes by this system's own directory.

fn grub_install(id: &str) -> String {
    format!(
        "\nchroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram\n"
    )
}

/// The plan of J with ARGS writes GRUB to EFI/ID, and keeps the fallback, a
/// copy of Debian's FILE.
#[track_caller]
fn assert_debians_fallback_is_kept(b: &Built, id: &str, file: &str) {
    // autorewritten
    assert_eq!(id_written(b), id);
    let boot = boot_text(b);
    assert_lacks!(boot, grub_install(id));
    assert_has!(boot, "*--no-extra-removable*) set -- ");
    assert_has!(
        boot,
        format!("is a copy of {file}, not of EFI/ubuntu's loader")
    );
    // Nor copied over as a copy of EFI/debian's GRUB.
    assert_lacks!(boot, "/EFI/BOOT");
    assert_lacks!(boot, "fallback-is-grub");
}

const THOUGH_UBUNTU: &str = "though EFI/ubuntu is this system's by its name: if EFI/debian is another system's, its loader there is overwritten";

const DEBIANS_LOADERS: [&str; 2] = [DEBIAN_SHIM, "EFI/debian/grubx64.efi"];

/// Ubuntu (and elementary, in EFI/ubuntu) started from Debian's GRUB menu
/// (`BootCurrent` is Debian's entry): GRUB goes to EFI/ubuntu, not over
/// Debian's loader, and Debian's fallback is kept, its own renewed (user,
/// 2026-12-14).
#[test]
fn ubuntu_started_from_debians_menu_keeps_debians_fallback() {
    // autorewritten
    for file in DEBIANS_LOADERS {
        for guest in ["ubuntu24-uefi", "elementary8"] {
            let files = esp_of(&["debian", "ubuntu"], file);
            let v = started_from(guest, &files, "debian");
            for args in [&[][..], &["--reformat", "/=xfs"], &["--no-nvram"]] {
                let b = built_from(&v, args);
                assert_debians_fallback_is_kept(&b, "ubuntu", file);
                assert_has!(b.notes, PASSED_OVER, "{guest} {args:?}");
                assert_lacks!(b.notes, THOUGH_UBUNTU, "{guest} {args:?}");
                assert_lacks!(b.notes, "not renewed", "{guest} {args:?}");
                assert_lacks!(b.problems, "fallback", "{guest} {args:?}");
                let make_one = "make an entry for EFI/ubuntu's loader";
                if args == ["--no-nvram"] {
                    assert_has!(b.notes, make_one, "{guest}");
                } else {
                    assert_lacks!(b.notes, make_one, "{guest} {args:?}");
                }
            }
        }
    }
}

/// elementary's GRUB still goes to EFI/debian (docs/design/sparky.md, S4):
/// said, and the fallback kept, as any that isn't renewed.
#[test]
fn with_no_entry_grub_goes_to_the_fallbacks_directory() {
    // autorewritten
    for file in DEBIANS_LOADERS {
        let files = esp_of(&["debian", "ubuntu"], file);
        let v = with_esp_files("elementary8", &files, false);
        let b = built_from(&v, &[]);
        assert_debians_fallback_is_kept(&b, "debian", file);
        assert_empty!(b.problems);
        assert_lacks!(b.notes, PASSED_OVER);
        for note in [
            THOUGH_UBUNTU,
            "GRUB is written to EFI/debian, picked with no boot entry to say",
            "is a copy of EFI/debian's loader, not renewed",
        ] {
            assert_has!(b.notes, note);
        }

        // Debian's GRUB doesn't read the filesystem made again: said, not
        // refused.
        let b = built_from(&v, &["--reformat", "/=xfs"]);
        assert_debians_fallback_is_kept(&b, "debian", file);
        assert_has!(b.notes, THOUGH_UBUNTU);
        assert_has!(b.notes, "is a copy of EFI/debian's loader, not renewed");
        assert_lacks!(b.problems, "fallback");
    }
}

/// Or a copy of nothing, so nobody's for certain: the command as ever.
#[test]
fn ubuntus_own_fallback_is_grub_installs_to_write() {
    // autorewritten
    for fallback_of in [UBUNTU_SHIM, ""] {
        for guest in ["ubuntu24-uefi", "elementary8"] {
            let files = esp_of(&["debian", "ubuntu"], fallback_of);
            let b = built_from(&started_from(guest, &files, "debian"), &[]);
            let boot = boot_text(&b);
            assert_has!(boot, grub_install("ubuntu"), "{guest} {fallback_of}");
            assert_lacks!(boot, "extra-removable", "{guest} {fallback_of}");
            assert_lacks!(b.notes, "this system's by its name", "{guest}");
        }
    }
}

/// A directory of the system's own choosing, with no other by its name: its
/// fallback is its own.
#[test]
fn a_chosen_directorys_fallback_is_this_systems() {
    let files = esp_of(&["debian", "arch"], DEBIAN_SHIM);
    let b = built_from(&with_esp_files("elementary8", &files, false), &[]);
    assert_has!(boot_text(&b), grub_install("debian"));
}

// A boot entry's directory that is positively another system's gives way to
// this system's own, when the ESP has it with a shim or GRUB; every other
// keeps its place.

const UBUNTUS: &str = "2.12-1ubuntu7.3";
const DEBIANS: &str = "2.12-9+deb13u2";
const KALIS: &str = "2.14-4+kali1";
/// Arch's package is "grub", with no version in the dump.
const ARCHS: &str = "";
const LSB: &str = "`lsb_release -i -s 2> /dev/null || echo Debian`";

/// OS's dump ("ID VERSION" is the system at that `VERSION_ID`, an ID alone its
/// first supported one), GRUB's package at VERSION, started by the entry for
/// EFI/DIR, with DIRS on the ESP.
fn started_in(os: &str, version: &str, distributor: &str, dir: &str, dirs: &[&str]) -> String {
    // autorewritten
    let mut v = started_from("ubuntu24-uefi", &esp_of(dirs, ""), dir);
    // The source's own entry, 0006, names nothing here.
    set(&mut v, "boot.efi.entries.6.file", FALLBACK);
    let (id, version_id) = os.split_once(' ').unwrap_or((os, ""));
    let mut supported = crate::osrel::SUPPORTED.iter();
    let row = supported.find(|r| r.0 == id && ["", r.1].contains(&version_id));
    let version_id = row.expect(os).1.trim_matches('*');
    set(&mut v, "os.id", id);
    set(&mut v, "os.version_id", version_id);
    let variable = "boot.grub.default_grub.GRUB_DISTRIBUTOR";
    set(&mut v, variable, distributor);
    let j = v.compact();
    if version == ARCHS {
        j.replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
            .replace(r#""grub-common":"#, r#""x-grub-common":"#)
            .replace(r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#)
    } else {
        j.replace(UBUNTUS, version)
    }
}

/// The system's ID, its GRUB's version, `GRUB_DISTRIBUTOR`, the directory of the
/// entry that started it, those on the ESP, and the one that GRUB goes to.
type Dirs = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

#[track_caller]
fn assert_grub_goes_to(cases: &[Dirs]) {
    // autorewritten
    for (os, version, distributor, dir, dirs, want) in cases {
        let case = format!("{os}, {distributor}, started from {dir}, of {dirs:?}");
        let b = built_from(&started_in(os, version, distributor, dir, dirs), &[]);
        assert_eq!(id_written(&b), *want, "{case}");
        let no_entry =
            format!("the source's boot order has no entry for EFI/{want}, and none is made: ");
        if want.eq_ignore_ascii_case(dir) {
            assert_lacks!(b.notes, PASSED_OVER, "{case}");
            assert_lacks!(b.notes, no_entry, "{case}");
            assert_lacks!(b.notes, "this system starts as the source did", "{case}");
            continue;
        }
        assert_has!(b.notes, PASSED_OVER, "{case}");
        // No entry of its own in any of these: what starts it is said (not
        // an entry whose loader isn't on the ESP).
        assert_has!(b.notes, no_entry, "{case}");
        let by_entry = format!(
            r"this system starts as the source did, by its entry for \EFI\{dir}\shimx64.efi, made again"
        );
        if dirs.iter().any(|d| d.eq_ignore_ascii_case(dir)) {
            assert_has!(b.notes, by_entry, "{case}");
        } else {
            assert_lacks!(b.notes, by_entry, "{case}");
        }
    }
}

/// Whoever's GRUB it is, and whatever the case; the own one as the ESP spells
/// it.
#[test]
fn grub_passes_over_an_entry_that_is_anothers() {
    // autorewritten
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("ubuntu", UBUNTUS, LSB, "debian", &["debian", "ubuntu"], "ubuntu"),
        ("ubuntu", UBUNTUS, LSB, "Debian", &["debian", "Ubuntu"], "Ubuntu"),
        ("ubuntu", UBUNTUS, LSB, "opensuse", &["opensuse", "ubuntu"], "ubuntu"),
        ("ubuntu", UBUNTUS, LSB, "kali", &["kali", "ubuntu"], "ubuntu"),
        ("ubuntu", UBUNTUS, LSB, "Microsoft", &["ubuntu"], "ubuntu"),
        ("debian", DEBIANS, LSB, "ubuntu", &["debian", "ubuntu"], "debian"),
        ("debian", DEBIANS, LSB, "fedora", &["debian", "fedora"], "debian"),
        ("linuxmint", UBUNTUS, LSB, "debian", &["debian", "ubuntu"], "ubuntu"),
        ("zorin", UBUNTUS, LSB, "debian", &["debian", "zorin"], "zorin"),
        ("neon", UBUNTUS, "KDE neon User Edition", "fedora", &["fedora", "neon"], "neon"),
        ("kali", KALIS, LSB, "ubuntu", &["kali", "ubuntu"], "kali"),
        ("sparky", DEBIANS, "Sparky", "ubuntu", &["debian", "sparky", "ubuntu"], "sparky"),
        ("arch", ARCHS, "Arch", "ubuntu", &["arch", "ubuntu"], "arch"),
        ("arch", ARCHS, "pearOS NiceC0re", "debian", &["arch", "debian", "pearOS_NiceC0re"], "pearOS_NiceC0re"),
        ("endeavouros", ARCHS, "Arch", "ubuntu", &["endeavouros", "ubuntu"], "endeavouros"),
        ("garuda", ARCHS, "Garuda", "manjaro", &["Garuda", "manjaro"], "Garuda"),
        ("void", ARCHS, "Void", "arch", &["Void", "arch"], "Void"),
    ]);
}

/// The live one, beside a stale one by the system's name.
#[test]
fn grub_stays_in_a_directory_by_a_neutral_or_chosen_name() {
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("arch", ARCHS, "Arch", "GRUB", &["GRUB", "arch"], "GRUB"),
        // Aurora's own installs are in EFI/fedora, so this is a chosen name.
        ("arch", ARCHS, "Arch", "aurora", &["aurora", "arch"], "aurora"),
        ("ubuntu", UBUNTUS, LSB, "mine", &["mine", "ubuntu"], "mine"),
        ("arch", ARCHS, "Arch", "refind", &["arch"], "refind"),
    ]);
}

#[test]
fn grub_stays_in_a_directory_by_a_name_of_this_systems() {
    // autorewritten
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        // MX's and antiX's os-release ID is debian: theirs.
        ("debian", DEBIANS, LSB, "MX", &["MX", "debian"], "MX"),
        ("debian", DEBIANS, LSB, "antiX", &["antiX", "debian"], "antiX"),
        // The parent's too.
        ("endeavouros", ARCHS, "Arch", "arch", &["arch", "endeavouros"], "arch"),
        ("linuxmint", UBUNTUS, LSB, "ubuntu", &["linuxmint", "ubuntu"], "ubuntu"),
        ("elementary", UBUNTUS, LSB, "ubuntu", &["elementary", "ubuntu"], "ubuntu"),
        ("ubuntu", UBUNTUS, "Linux Lite", "ubuntu", &["Linux_Lite", "ubuntu"], "ubuntu"),
    ]);
}

/// It may be the derivative's own directory, the one by its name a stale one.
/// It stays, though beside a real Ubuntu (Debian, Arch) it is that one's, as
/// before.
#[test]
fn grub_stays_in_a_directory_of_the_parent_distributions() {
    // autorewritten
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("zorin", UBUNTUS, LSB, "ubuntu", &["ubuntu", "zorin"], "ubuntu"),
        ("neon", UBUNTUS, "KDE neon User Edition", "ubuntu", &["neon", "ubuntu"], "ubuntu"),
        ("tuxedo", UBUNTUS, "TUXEDO OS", "ubuntu", &["tuxedo", "ubuntu"], "ubuntu"),
        ("anduinos", ARCHS, LSB, "ubuntu", &["AnduinOS", "ubuntu"], "ubuntu"),
        ("kali", KALIS, LSB, "debian", &["debian", "kali"], "debian"),
        ("devuan", DEBIANS, LSB, "debian", &["debian", "devuan"], "debian"),
        ("sparky", DEBIANS, "Sparky", "debian", &["debian", "sparky"], "debian"),
        ("manjaro", ARCHS, "Manjaro", "arch", &["Manjaro", "arch"], "arch"),
        ("garuda", ARCHS, "Garuda", "arch", &["Garuda", "arch"], "arch"),
        ("biglinux", ARCHS, "BigLinux", "manjaro", &["BigLinux", "manjaro"], "manjaro"),
    ]);
}

/// Mint's ID, Debian's GRUB in EFI/debian, ahead of a stale directory by the
/// ID; one that an entry names is followed.
#[test]
fn mints_debian_edition_has_its_grub_in_debians_directory() {
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("linuxmint 7", DEBIANS, LSB, "debian", &["debian", "linuxmint"], "debian"),
        ("linuxmint 7", DEBIANS, LSB, "ubuntu", &["debian", "linuxmint", "ubuntu"], "debian"),
        ("linuxmint 7", DEBIANS, LSB, "linuxmint", &["debian", "linuxmint"], "linuxmint"),
    ]);
}

#[test]
fn grub_stays_in_anothers_directory_when_it_has_none_of_its_own() {
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("ubuntu", UBUNTUS, LSB, "debian", &["debian"], "debian"),
        ("linuxmint", UBUNTUS, LSB, "debian", &["debian", "mint"], "debian"),
    ]);
}

/// By their own ID, in either spelling: a real Debian's directory is another
/// system's, though Debian is the parent, and so is another edition's; their
/// own, by an entry, is followed.
#[test]
fn lilidogs_editions_pass_over_debians_directory_and_each_others() {
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("Lilidog", DEBIANS, LSB, "debian", &["debian", "lilidog"], "lilidog"),
        ("Lilidog", DEBIANS, LSB, "ubuntu", &["debian", "lilidog", "ubuntu"], "lilidog"),
        ("Lilidog", DEBIANS, LSB, "lilidog", &["debian", "lilidog"], "lilidog"),
        ("Beardog", ARCHS, LSB, "debian", &["beardog", "debian"], "beardog"),
        ("waydog", DEBIANS, LSB, "debian", &["debian", "waydog"], "waydog"),
        ("Lilidog", DEBIANS, LSB, "beardog", &["beardog", "lilidog"], "lilidog"),
        ("Lilidog", DEBIANS, LSB, "waydog", &["lilidog", "waydog"], "lilidog"),
        ("Beardog", DEBIANS, LSB, "lilidog", &["beardog", "lilidog"], "beardog"),
        ("Beardog", DEBIANS, LSB, "waydog", &["beardog", "waydog"], "beardog"),
        ("waydog", DEBIANS, LSB, "lilidog", &["lilidog", "waydog"], "waydog"),
        ("waydog", DEBIANS, LSB, "beardog", &["beardog", "waydog"], "waydog"),
        // No directory of its own with a shim or GRUB.
        ("Lilidog", DEBIANS, LSB, "debian", &["debian"], "debian"),
        ("Lilidog", DEBIANS, LSB, "beardog", &["beardog"], "beardog"),
    ]);
}

/// Its os-release ID is debian; beside a stale or foreign EFI/debian.
#[test]
fn an_older_lilidogs_grub_stays_in_its_own_directory() {
    #[rustfmt::skip]
    assert_grub_goes_to(&[
        ("debian", DEBIANS, LSB, "lilidog", &["debian", "lilidog"], "lilidog"),
        ("debian", DEBIANS, LSB, "beardog", &["beardog", "debian"], "beardog"),
        ("debian", DEBIANS, LSB, "waydog", &["debian", "waydog"], "waydog"),
    ]);
}

/// Where GRUB goes, and all that the plan of V with ARGS does and says.
fn plan_of(v: &str, args: &[&str]) -> (String, String) {
    let b = built_from(v, args);
    let stages = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Boot,
    ];
    let does: String = stages.iter().map(|s| text(b.stage(*s))).collect();
    let said = format!("{does}\n{}\n{:?}", b.notes.join("\n"), b.problems);
    (id_written(&b), said)
}

/// Lilidog's rows made its directories no installer's: a system that says it
/// is Debian (a real one, or an older Lilidog) or Ubuntu, with EFI/lilidog,
/// EFI/beardog or EFI/waydog beside its own, is planned as with any
/// directory by a name that load doesn't know, word for word, whichever
/// entry started it and with none.
#[test]
fn lilidogs_directory_is_like_any_unknown_one() {
    for (id, version_id, grub) in [("debian", "13", DEBIANS), ("ubuntu", "24.04", UBUNTUS)] {
        // The dump with DIR beside ID's own, started by the entry for FROM.
        let dump = |dir: &str, from: Option<&str>| {
            let files = esp_of(&[id, dir], &format!("EFI/{dir}/shimx64.efi"));
            let mut v = started_from("ubuntu24-uefi", &files, from.unwrap_or(dir));
            if from.is_none() {
                set(&mut v, "boot.efi.entries", Value::Arr(vec![]));
            }
            set(&mut v, "os.id", id);
            set(&mut v, "os.version_id", version_id);
            v.compact().replace(UBUNTUS, grub)
        };
        for name in ["lilidog", "beardog", "waydog"] {
            for (from, neutral_from) in [
                (Some(id), Some(id)),
                (Some(name), Some("unheardof")),
                (None, None),
            ] {
                for args in [
                    &[][..],
                    &["--removable"],
                    &["--no-nvram"],
                    &["--reformat", "/=xfs"],
                ] {
                    let case = format!("{id} {name} {from:?} {args:?}");
                    let (wrote, said) = plan_of(&dump(name, from), args);
                    let (_, neutral) = plan_of(&dump("unheardof", neutral_from), args);
                    assert_eq!(said, neutral.replace("unheardof", name), "{case}");
                    assert_eq!(wrote, from.unwrap_or(id), "{case}");
                }
            }
        }
    }
}

/// In the source's order, and so is this system's own; of two directories by
/// its names, the one with an entry gets GRUB.
#[test]
fn a_passed_over_entry_is_made_again() {
    // autorewritten
    for guest in ["ubuntu24-uefi", "elementary8"] {
        let files = esp_of(&["debian", "elementary", "ubuntu"], "");
        let v = started_from(guest, &files, "debian");
        let b = built_from(&v, &[]);
        assert_empty!(b.problems, "{guest}");
        assert_eq!(id_written(&b), "ubuntu", "{guest}");
        // Made in reverse: Debian's, last in BootOrder, first.
        let created = created(&b);
        let at = |loader: &str| created.iter().position(|l| l == loader).expect(loader);
        assert!(at(DEBIAN) < at(UBUNTU), "{guest}: {created:?}");
        assert_lacks!(boot_text(&b), "EFI/debian", "{guest}");
        assert_lacks!(b.notes, "--reformat", "{guest}");

        // Of GRUB's filesystem: the note says what the other's loader can't
        // be counted on for.
        let reformatted = built_from(&v, &["--reformat", "/=xfs"]);
        assert_eq!(id_written(&reformatted), "ubuntu", "{guest}");
        assert_lacks!(reformatted.problems, "EFI/", "{guest}");
        assert_has!(
            reformatted.notes,
            "; --reformat: EFI/debian's loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/ubuntu's loader",
            "{guest}"
        );
        for b in [b, reformatted] {
            assert_has!(
                b.notes,
                format!(
                    "GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored"
                ),
                "{guest}"
            );
            assert_lacks!(b.notes, "boot order", "{guest}");
        }
    }
}

// What starts this system when no entry made again names its directory: an
// entry not in `BootOrder` isn't made again; the fallback counts where load
// writes it (Ubuntu's default, --removable), not where another system's is
// kept; the entry that started the source where it is made.

/// Ubuntu's dump started by Debian's entry, 0007: the source's boot order is
/// ORDER, its own entry, 0006, for OWN, and the fallback a copy of
/// `FALLBACK_OF`.
fn from_debian(own: &str, order: &[&str], fallback_of: &str) -> Value {
    let files = esp_of(&["debian", "ubuntu"], fallback_of);
    let mut v = started_from("ubuntu24-uefi", &files, "debian");
    set(&mut v, "boot.efi.entries.6.file", own);
    set(&mut v, "boot.efi.boot_order", order.to_vec());
    v
}

const AS_THE_SOURCE_DID: &str =
    r"as the source did, by its entry for \EFI\debian\shimx64.efi, made again";
const BY_THE_FALLBACK: &str =
    "by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader";

#[test]
fn a_passed_over_entry_and_what_starts_this_system() {
    // autorewritten
    let either = format!("{AS_THE_SOURCE_DID}, or {BY_THE_FALLBACK}");
    let both = &["0007", "0006"][..];
    let removable = &["--no-nvram", "--removable"][..];
    #[rustfmt::skip]
    let cases = [
        (FALLBACK, both, UBUNTU_SHIM, &[][..], Some(&*either)),
        (FALLBACK, both, DEBIAN_SHIM, &[], Some(AS_THE_SOURCE_DID)),
        (FALLBACK, both, UBUNTU_SHIM, &["--no-nvram"], Some(BY_THE_FALLBACK)),
        (FALLBACK, both, DEBIAN_SHIM, &["--no-nvram"], None),
        (FALLBACK, both, DEBIAN_SHIM, removable, Some(BY_THE_FALLBACK)),
        // Its own entry is there, but not in the order.
        (UBUNTU, &["0007"], DEBIAN_SHIM, &[], Some(AS_THE_SOURCE_DID)),
        // BootCurrent's isn't in the order either.
        (UBUNTU, &[], DEBIAN_SHIM, &[], None),
    ];
    for (own, order, fallback_of, args, starts) in cases {
        let case = format!("{own} {order:?} {fallback_of} {args:?}");
        let b = built_from(&from_debian(own, order, fallback_of), args);
        assert_empty!(b.problems, "{case}");
        assert_eq!(id_written(&b), "ubuntu", "{case}");
        let starts = starts.map_or(String::new(), |how| format!("this system starts {how}; "));
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!(
                "GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored; the source's boot order has no entry for EFI/ubuntu, and none is made: {starts}to start it from EFI/ubuntu, make one (efibootmgr --create --loader)"
            )],
            "{case}"
        );
        assert_lacks!(boot_text(&b), format!("--loader '{UBUNTU}'"), "{case}");
        assert_empty!(notes_of(&b, "WARNING"), "{case}");
    }
}

/// The directory passed over needn't be what started the source: Ubuntu
/// started by an entry for the fallback, Windows's entry in the order too;
/// or an entry of a system that is gone, its directory not on the ESP.  The
/// plan doesn't say that its menu started this system, nor that a loader
/// that isn't there is left.
#[test]
fn a_passed_over_entry_that_did_not_start_the_source() {
    // autorewritten
    let bootmgfw = "EFI/Microsoft/Boot/bootmgfw.efi";
    for (dir, files, left) in [
        (
            "Microsoft",
            &[UBUNTU_SHIM, bootmgfw][..],
            ", whose loader is left as restored",
        ),
        ("debian", &[UBUNTU_SHIM], ""),
    ] {
        let mut v = from_debian(FALLBACK, &["0006", "0007"], "");
        set(&mut v, "boot.efi.boot_current", "0006");
        let loader = format!(r"\EFI\{dir}\Boot\bootmgfw.efi");
        set(&mut v, "boot.efi.entries.7.file", loader);
        let files = json(&esp_files(files));
        set(&mut v, "boot.esps.0.contents.files", files);
        let b = built_from(&v, &["--reformat", "/=xfs"]);
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!(
                "GRUB is written to EFI/ubuntu, this system's own directory: the source's first boot entry that names a directory names EFI/{dir}, another system's{left}; the source's boot order has no entry for EFI/ubuntu, and none is made: this system starts by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader; to start it from EFI/ubuntu, make one (efibootmgr --create --loader)"
            )]
        );
    }
}

// Another system's loader left first in the boot order, and what it starts not
// in the backup: its filesystem was mounted nowhere, so load makes it empty,
// and GRUB stops at its prompt where it once had Ubuntu's loader in its place
// (booted on Chopin).  This system's entry is made first, a new one where the
// source has none (user, 2026-12-15); with --no-nvram the plan says so.  Where
// its menu is says EFI/debian's grub.cfg, where the dump has it; with none, a
// filesystem made empty only "may" be its: the source's order, and a WARNING
// says what to do, as before 2026-12-15.

/// Half of the root of Ubuntu's dump, in sectors, for `add_unmounted`.
const HALF: u64 = 15_993_856;

/// Ubuntu's root, and another's, on a partition that `with_debians_root` adds.
const UBUNTUS_ROOT: &str = "bc000000-0000-4000-8000-000000000004";
const DEBIANS_ROOT: &str = "bc000000-0000-4000-8000-0000000000d4";

/// Adds partition NUMBER of vda to Ubuntu's dump V, SECTORS from the end of
/// the root's: a TY filesystem with UUID, mounted nowhere, so made empty.
fn add_unmounted(v: &mut Value, number: u64, sectors: u64, ty: &str, uuid: &str) {
    // autorewritten
    let partitions = at_mut(v, "storage.disks.0.partitions").as_array_mut();
    let partitions = partitions.unwrap();
    let root = &partitions[1];
    let start = root.get_u64("start_lba").unwrap();
    let rest = root.get_u64("sectors").unwrap() - sectors;
    let like = if ty == "vfat" { 0 } else { 1 };
    let mut added = partitions[like].clone();
    resize(&mut partitions[1], start, rest);
    resize(&mut added, start + rest, sectors);
    for (key, x) in [
        ("name", format!("vda{number}")),
        ("path", format!("/dev/vda{number}")),
        (
            "uuid",
            format!("bc000000-0000-4000-8000-0000000000d{number}"),
        ),
        ("content.type", ty.into()),
        ("content.uuid", uuid.into()),
    ] {
        set(&mut added, key, x);
    }
    set(&mut added, "number", number);
    set(&mut added, "links", Value::Arr(vec![]));
    set(&mut added, "mounted_at", Value::Arr(vec![]));
    partitions.push(added);
}

/// Sets the start and size of a dump's PARTITION, in sectors, and of its ext4.
fn resize(partition: &mut Value, start: u64, sectors: u64) {
    // autorewritten
    for (key, x) in [
        ("start_lba", start),
        ("end_lba", start + sectors - 1),
        ("sectors", sectors),
        ("start_bytes", start * 512),
        ("size_bytes", sectors * 512),
    ] {
        set(partition, key, x);
    }
    if at_mut(partition, "content.type").as_str() == Some("ext4") {
        set(partition, "content.blocks", sectors / 8);
        set(partition, "content.size_bytes", sectors * 512);
    }
}

/// `debian_grub_stub` of an EFI/debian/grub.cfg that searches for UUID.
fn stub_of(uuid: &str) -> Value {
    json(&format!(
        r#"{{"search_uuids": ["{uuid}"], "prefix": null, "configfile": null}}"#
    ))
}

/// The dump V with EFI/debian's grub.cfg searching for UUID.
fn with_stub(mut v: Value, uuid: &str) -> Value {
    set(
        &mut v,
        "boot.esps.0.contents.debian_grub_stub",
        stub_of(uuid),
    );
    v
}

/// The dump V with Debian's root on vda3, beside Ubuntu's, a TY filesystem
/// made empty.
fn with_debians_root(mut v: Value, ty: &str) -> Value {
    add_unmounted(&mut v, 3, HALF, ty, DEBIANS_ROOT);
    v
}

/// Why Debian's menu is lost, when its root is made empty.
const MADE_EMPTY: &str = "its menu was on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";

/// Debian's loader is the first and WHY its menu is lost, as the plan says it.
fn debian_is_first(why: &str) -> String {
    format!(
        "EFI/debian's loader is {FIRST}, by the entry for {DEBIAN}, and {why}: it can stop there with nothing to start, and not go on to this system's"
    )
}

/// The note that OWN, this system's entry, is made before Debian's.
fn put_first(why: &str, own: &str) -> String {
    format!(
        "{}, so {own} is made first, the source's others after it in their order, EFI/debian's files left as they are",
        debian_is_first(why)
    )
}

/// The same with --no-nvram: only HOW to put it first.
fn not_put_first(why: &str, own: &str, how: &str) -> String {
    format!(
        "--no-nvram: no boot entry is made. With the source's: {}; load would make {own} first, the source's others after it in their order: {how}",
        debian_is_first(why)
    )
}

/// Ubuntu's own entry, 0006 in its dump.
const ITS_ENTRY: &str = r#"this system's entry for \EFI\ubuntu\shimx64.efi ("Ubuntu")"#;
const PUT_IT_FIRST: &str = "put it first (efibootmgr --bootorder)";

/// A new entry for Ubuntu's shim on vda1 (vdb1 restored).
const NEW_ENTRY: &str =
    r#"a new entry for EFI/ubuntu's loader, \EFI\ubuntu\shimx64.efi, labelled "ubuntu""#;
const MAKE_ONE: &str = r"make one, which goes first (efibootmgr --create --disk /dev/vdb --part 1 --label ubuntu --loader '\EFI\ubuntu\shimx64.efi')";

/// The notes of B that `put_first` and `not_put_first` make.
fn first_notes(b: &Built) -> Vec<String> {
    let mut notes = notes_of(b, "EFI/");
    notes.retain(|n| n.contains(FIRST));
    let no_nvram = "--no-nvram: no boot entry is made. With the source's: ";
    notes.extend(notes_of(b, no_nvram));
    notes
}

/// B, started by Debian's entry, writes GRUB to EFI/ubuntu, leaves Debian's
/// files, and names Debian's menu as no way to start this system.
#[track_caller]
fn assert_debian_is_passed_over(b: &Built, case: &str) {
    assert_empty!(b.problems, "{case}");
    assert_eq!(id_written(b), "ubuntu", "{case}");
    let grub = notes_of(b, "GRUB is written to");
    assert_has!(grub, PASSED_OVER, "{case}");
    assert_lacks!(grub, "as the source did", "{case}");
    assert_debians_files_are_left(b);
}

const DEBIAN_FIRST: &[&str] = &["0007", "0006"];
const UBUNTU_FIRST: &[&str] = &["0006", "0007"];

/// The source's entries are made again in their order all the same, after this
/// system's.
#[test]
fn an_entry_whose_menu_isnt_restored_comes_after_this_systems() {
    // autorewritten
    let elsewhere =
        format!("its menu is on the filesystem {DEBIANS_ROOT}, which load doesn't make");
    let no_nvram = &["--no-nvram"][..];
    let empty = |own| with_debians_root(from_debian(own, DEBIAN_FIRST, DEBIAN_SHIM), "ext4");
    let nowhere = from_debian(UBUNTU, DEBIAN_FIRST, DEBIAN_SHIM);
    for (case, v, args, note, made) in [
        (
            "made empty",
            empty(UBUNTU),
            &[][..],
            put_first(MADE_EMPTY, ITS_ENTRY),
            &[DEBIAN, UBUNTU][..],
        ),
        (
            "not in the dump",
            nowhere,
            &[],
            put_first(&elsewhere, ITS_ENTRY),
            &[DEBIAN, UBUNTU],
        ),
        (
            "no entry of its own",
            empty(FALLBACK),
            &[],
            put_first(MADE_EMPTY, NEW_ENTRY),
            &[FALLBACK, DEBIAN, UBUNTU],
        ),
        (
            "--no-nvram",
            empty(UBUNTU),
            no_nvram,
            not_put_first(MADE_EMPTY, ITS_ENTRY, PUT_IT_FIRST),
            &[],
        ),
        (
            "no entry of its own, --no-nvram",
            empty(FALLBACK),
            no_nvram,
            not_put_first(MADE_EMPTY, NEW_ENTRY, MAKE_ONE),
            &[],
        ),
    ] {
        let b = built_from(&with_stub(v, DEBIANS_ROOT), args);
        assert_debian_is_passed_over(&b, case);
        assert_eq!(first_notes(&b), [note], "{case}");
        assert_empty!(notes_of(&b, "WARNING"), "{case}");
        assert_eq!(created(&b), made, "{case}");
        // The entry made first is the way to start it, so no other is asked
        // for.
        let asks = case == "no entry of its own, --no-nvram";
        let grub = notes_of(&b, "GRUB is written to").join("\n");
        assert_eq!(grub.contains("and none is made"), asks, "{case}: {grub}");
    }
}

/// What the plan says where Debian's loader is the first and its menu "may"
/// be lost.
const MAY_STOP: &str = r"WARNING: EFI/debian's loader is the first in the source's boot order that starts anything, by the entry for \EFI\debian\shimx64.efi, and its menu or system may have been on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup: it can stop there with nothing to start, and not go on to this system's: choose EFI/ubuntu's entry in the firmware's boot menu and put it first (efibootmgr --bootorder), or make one (efibootmgr --create --loader)";

/// With no grub.cfg of Debian's.
#[test]
fn a_menu_that_may_be_lost_is_a_warning() {
    // autorewritten
    let v = from_debian(UBUNTU, DEBIAN_FIRST, DEBIAN_SHIM);
    let b = built_from(&with_debians_root(v, "ext4"), &[]);
    assert_debian_is_passed_over(&b, "may be lost");
    assert_eq!(notes_of(&b, "WARNING"), [MAY_STOP]);
    assert_empty!(first_notes(&b));
    assert_lacks!(notes_of(&b, "GRUB is written to"), "and none is made");
    assert_eq!(created(&b), [UBUNTU, DEBIAN]);
}

#[test]
fn the_sources_order_stays_when_no_menu_is_lost() {
    // autorewritten
    let debian_first = || from_debian(UBUNTU, DEBIAN_FIRST, DEBIAN_SHIM);
    let own_first = |own| {
        let v = from_debian(own, UBUNTU_FIRST, DEBIAN_SHIM);
        with_stub(with_debians_root(v, "ext4"), DEBIANS_ROOT)
    };
    let on_ubuntus_root = with_debians_root(debian_first(), "ext4");
    for (case, v, args, made) in [
        (
            "its own entry first",
            own_first(UBUNTU),
            &[][..],
            [DEBIAN, UBUNTU],
        ),
        // Its entry is for the fallback.
        (
            "its own fallback first",
            own_first(FALLBACK),
            &["--removable"],
            [DEBIAN, FALLBACK],
        ),
        // The farm guest's, whatever else is empty.
        (
            "Debian's menu on this system's root",
            with_stub(on_ubuntus_root, UBUNTUS_ROOT),
            &[],
            [UBUNTU, DEBIAN],
        ),
        ("nothing empty", debian_first(), &[], [UBUNTU, DEBIAN]),
        (
            "swap, which is never a menu's",
            with_debians_root(debian_first(), "swap"),
            &[],
            [UBUNTU, DEBIAN],
        ),
    ] {
        let b = built_from(&v, args);
        assert_debian_is_passed_over(&b, case);
        assert_empty!(first_notes(&b), "{case}");
        assert_empty!(notes_of(&b, "WARNING"), "{case}");
        assert_eq!(created(&b), made, "{case}");
        let grub = notes_of(&b, "GRUB is written to").join("\n");
        let asks = case == "its own fallback first";
        assert_eq!(grub.contains("and none is made"), asks, "{case}: {grub}");
    }
}

// A grub-install that doesn't write the fallback (Ubuntu's before 2.12)
// leaves it as restored: whose it is says the file list of the ESP its entry
// is on (`loader_of`), here GRUB's, vda1, or a second one, vda4.  The first
// entry that starts something decides.

/// What the plan says of the first entry.
#[derive(Clone, Copy, PartialEq)]
enum Says {
    /// It is this system's.
    Nothing,
    /// This directory's loader is another system's whose menu is gone, by its
    /// directory or as the fallback: this system's entry is put before it.
    Gone(&'static str),
    /// This directory's loader's menu "may" be gone (no grub.cfg of Debian's
    /// says where it is): a WARNING, the source's order kept.
    May(&'static str),
    /// What it starts isn't known: only that is said, and the order is the
    /// source's.
    Unknown,
}

/// Boot entries, by names for the table below: the fallback's and Debian's on
/// vda1 and on vda4, Ubuntu's, and one for a directory that isn't there.
const ENTRIES: [(&str, &str, &str); 9] = [
    ("fallback1", "vda1", FALLBACK),
    ("debian1", "vda1", DEBIAN),
    ("windows1", "vda1", r"\EFI\Microsoft\Boot\bootmgfw.efi"),
    ("ubuntu1", "vda1", UBUNTU),
    ("mine1", "vda1", r"\EFI\mine\shimx64.efi"),
    ("gone1", "vda1", r"\EFI\fedora\shimx64.efi"),
    ("top1", "vda1", r"\shellx64.efi"),
    ("fallback4", "vda4", FALLBACK),
    ("debian4", "vda4", DEBIAN),
];

fn loader_of(entry: &str) -> &'static str {
    ENTRIES.iter().find(|e| e.0 == entry).unwrap().2
}

/// Files of vda1's ESP, its fallback a copy of `FALLBACK_OF`.
fn full_esp(fallback_of: &str) -> String {
    let files = esp_of(&["arch", "debian", "mine", "ubuntu"], fallback_of);
    let windows = r#"[{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}, "#;
    files.replacen('[', windows, 1)
}

/// Sets ESP's FILES, and Debian's grub.cfg if it has EFI/debian, which
/// searches for a filesystem made empty; None: it wasn't mounted at the dump.
fn fill_esp(esp: &mut Value, files: Option<&str>) {
    // autorewritten
    let Some(files) = files else {
        set(esp, "contents", Value::Null);
        return;
    };
    let stub = if files.contains("EFI/debian") {
        stub_of(DEBIANS_ROOT)
    } else {
        Value::Null
    };
    set(esp, "contents.files", json(files));
    set(esp, "contents.debian_grub_stub", stub);
}

/// Ubuntu with an older GRUB, started by the entry CURRENT, with ORDER, and
/// two ESPs: vda1 of the files VDA1, and vda4 of VDA4.  Debian's root is on
/// vda3, made empty.
fn two_esps(current: &str, order: &[&str], vda1: &str, vda4: Option<&str>) -> Value {
    // autorewritten
    let mut v = started_from("ubuntu24-uefi", vda1, "debian");
    let like = at_mut(&mut v, "boot.efi.entries.7").clone();
    let entries = ENTRIES.iter().map(|(name, partition, loader)| {
        let mut entry = like.clone();
        entry.put("number", *name);
        entry.put("file", *loader);
        set(&mut entry, "partition.device", *partition);
        entry
    });
    let entries = Value::Arr(entries.collect());
    set(&mut v, "boot.efi.entries", entries);
    set(&mut v, "boot.efi.boot_order", order.to_vec());
    set(&mut v, "boot.efi.boot_current", current);

    let mut esp4 = at_mut(&mut v, "boot.esps.0").clone();
    fill_esp(at_mut(&mut v, "boot.esps.0"), Some(vda1));
    fill_esp(&mut esp4, vda4);
    set(&mut esp4, "device", "vda4");
    let mounted_at = vda4.map_or(Value::Null, |_| "/boot/efi2".into());
    set(&mut esp4, "mounted_at", mounted_at);
    at_mut(&mut v, "boot.esps")
        .as_array_mut()
        .unwrap()
        .push(esp4);
    add_unmounted(&mut v, 3, HALF, "ext4", DEBIANS_ROOT);
    add_unmounted(&mut v, 4, 1_562_624, "vfat", "BC00-00D4");
    with_older_grub(&v)
}

#[test]
fn a_passed_over_entry_and_a_fallback_left_as_restored() {
    // autorewritten
    use Says::{Gone, May, Nothing, Unknown};
    let ubuntus = full_esp(UBUNTU_SHIM);
    let debians = full_esp(DEBIAN_SHIM);
    let windowss = full_esp("EFI/Microsoft/Boot/bootmgfw.efi");
    let archs = full_esp("EFI/arch/grubx64.efi");
    let mines = full_esp("EFI/mine/shimx64.efi");
    let nobodys = full_esp("");
    // Debian's and Ubuntu's shims the same file.
    let boths = debians.replace(
        r#"{"path": "EFI/ubuntu/shimx64.efi"}"#,
        r#"{"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#,
    );
    assert_ne!(boths, debians);
    let ubuntu_alone = esp_of(&["ubuntu"], UBUNTU_SHIM);
    let debian_alone = esp_of(&["debian"], DEBIAN_SHIM);
    let (debian_alone, ubuntu_too) = (Some(&debian_alone), Some(&ubuntu_alone));
    let no_nvram = &["--no-nvram"][..];
    let reformat = &["--reformat", "/=xfs"][..];
    // BootCurrent; BootOrder; vda1's files; vda4's, when mounted at the dump;
    // load's options; whether it starts "as the source did"; and what is said
    // of the first entry.
    #[rustfmt::skip]
    let cases: [(&str, &[&str], &String, Option<&String>, &[&str], bool, Says); 29] = [
        // The fallback is this system's.
        ("fallback1", &["fallback1", "debian1"], &ubuntus, None, &[], true, Nothing),
        ("fallback1", &["fallback1", "windows1"], &ubuntus, None, &[], true, Nothing),
        ("fallback1", &["fallback1", "debian1"], &ubuntus, None, no_nvram, false, Nothing),
        ("fallback1", &["debian1", "fallback1"], &ubuntus, None, &[], true, Gone("debian")),
        ("debian1", &["debian1", "fallback1"], &ubuntus, None, no_nvram, false, Gone("debian")),
        ("debian1", &["fallback1", "debian1"], &ubuntus, None, &[], false, Nothing),
        // Debian's, whose menu is gone: the same as its own entry.
        ("fallback1", &["fallback1", "debian1"], &debians, None, &[], false, Gone("debian")),
        ("debian1", &["fallback1", "ubuntu1"], &debians, None, &[], false, Gone("debian")),
        ("debian1", &["fallback1", "ubuntu1", "debian1"], &debians, None, &[], false, Gone("debian")),
        ("debian1", &["fallback1"], &debians, None, &[], false, Gone("debian")),
        ("debian1", &["fallback1", "windows1"], &windowss, None, &[], false, May("Microsoft")),
        // A third system's: its loader is named, not Debian's.
        ("debian1", &["fallback1", "debian1"], &archs, None, &[], false, May("arch")),
        // Nobody's that the dump shows: a copy of nothing, of a directory
        // by no system's name, or of two systems' loader.
        ("debian1", &["fallback1", "debian1"], &nobodys, None, &[], false, Unknown),
        ("fallback1", &["fallback1", "debian1"], &nobodys, None, &[], false, Unknown),
        ("fallback1", &["fallback1", "debian1"], &nobodys, None, no_nvram, false, Unknown),
        ("fallback1", &["fallback1", "debian1"], &nobodys, None, reformat, false, Unknown),
        ("debian1", &["fallback1", "debian1"], &mines, None, &[], false, Unknown),
        ("debian1", &["fallback1", "debian1"], &boths, None, &[], false, Unknown),
        ("debian1", &["mine1", "debian1"], &ubuntus, None, &[], false, Unknown),
        ("debian1", &["top1", "debian1"], &ubuntus, None, &[], false, Unknown),
        // Its file isn't there: the firmware goes on to the next.
        ("debian1", &["gone1", "debian1", "ubuntu1"], &ubuntus, None, &[], false, Gone("debian")),
        ("debian1", &["gone1", "ubuntu1", "debian1"], &ubuntus, None, &[], false, Nothing),
        // Debian's ESP is vda4.
        ("debian4", &["fallback4", "debian4"], &ubuntu_alone, debian_alone, &[], false, Gone("debian")),
        ("fallback4", &["fallback4", "debian4"], &ubuntu_alone, debian_alone, &[], false, Gone("debian")),
        ("fallback4", &["fallback1", "debian4"], &ubuntu_alone, debian_alone, &[], false, Nothing),
        // vda4 not mounted at the dump.
        ("debian1", &["fallback4", "debian1"], &ubuntus, None, &[], false, Unknown),
        ("fallback4", &["fallback4", "debian1"], &ubuntus, None, &[], false, Unknown),
        // vda4 is this system's, vda1's fallback Debian's.
        ("fallback4", &["fallback4", "debian1"], &debians, ubuntu_too, &[], true, Nothing),
        ("fallback4", &["fallback1", "fallback4"], &debians, ubuntu_too, &[], true, Gone("debian")),
    ];
    for (current, order, vda1, vda4, args, did, says) in cases {
        let case = format!("{current} {order:?} {vda1} {vda4:?} {args:?}");
        let v = two_esps(current, order, vda1, vda4.map(String::as_str));
        let b = built_from(&v, args);
        assert_empty!(b.problems, "{case}");
        assert_eq!(id_written(&b), "ubuntu", "{case}");
        // Left as restored (--reformat compares the two first).
        assert_lacks!(boot_text(&b), "\ncp ", "{case}");
        let puts_own_first = matches!(says, Gone(_)) && args != no_nvram;
        assert_what_starts_it(&b, current, order, did, puts_own_first, &case);
        assert_said_of_the_first(&b, loader_of(order[0]), says, args == no_nvram, &case);
        if puts_own_first {
            assert_own_is_first(&b, order, &case);
        }
    }
}

/// B's note on where GRUB is written says how this system starts, unless it
/// has an entry in ORDER, or gets one.
#[track_caller]
fn assert_what_starts_it(
    b: &Built,
    current: &str,
    order: &[&str],
    did: bool,
    puts_own_first: bool,
    case: &str,
) {
    // autorewritten
    let grub = notes_of(b, "GRUB is written to");
    let left = "another system's, whose loader is left as restored";
    assert_has!(grub, left, "{case}");
    let starts = if did {
        format!(
            "this system starts as the source did, by its entry for {}, made again; ",
            loader_of(current)
        )
    } else {
        String::new()
    };
    let how = format!("and none is made: {starts}to start it from EFI/ubuntu, make one");
    if order.contains(&"ubuntu1") || puts_own_first {
        assert_lacks!(grub, how, "{case}");
    } else {
        assert_has!(grub, how, "{case}");
    }
}

/// B's notes on the first entry, for LOADER, are those of SAYS.
#[track_caller]
fn assert_said_of_the_first(b: &Built, loader: &str, says: Says, no_nvram: bool, case: &str) {
    // autorewritten
    let first = |dir: &str| format!("EFI/{dir}'s loader is {FIRST}, by the entry for ");
    let (mut warning, mut gone, mut unknown) = (None, None, None);
    match says {
        Says::Nothing => {}
        Says::May(dir) => {
            let first = first(dir);
            warning = Some(format!(
                "WARNING: {first}{loader}, and its menu or system may have been on "
            ));
        }
        Says::Gone(dir) if no_nvram => {
            let first = first(dir);
            gone = Some(format!(
                "--no-nvram: no boot entry is made. With the source's: {first}"
            ));
        }
        Says::Gone(dir) => gone = Some(first(dir)),
        Says::Unknown => {
            unknown = Some(format!(
                "the entry for {loader} is {FIRST}, and what it starts isn't known; EFI/debian's loader may have nothing to start: its menu was on vda3 (ext4), made empty"
            ));
        }
    }
    let mut unknowns = b.notes.clone();
    unknowns.retain(|n| n.contains("what it starts isn't known"));
    for (notes, start) in [
        (notes_of(b, "WARNING"), warning),
        (first_notes(b), gone),
        (unknowns, unknown),
    ] {
        match start {
            None => assert_empty!(notes, "{case}"),
            Some(start) => {
                assert_eq!(notes.len(), 1, "{case}: {notes:?}");
                assert_starts!(notes, start, "{case}");
            }
        }
    }
}

/// Made last, so first: this system's own entry of ORDER, or a new one.
#[track_caller]
fn assert_own_is_first(b: &Built, order: &[&str], case: &str) {
    let created = created(b);
    let last = created.last().expect(case);
    assert!([UBUNTU, FALLBACK].contains(&&**last), "{case}: {created:?}");
    let owns = ["ubuntu1", "fallback1", "fallback4"];
    if !order.iter().any(|entry| owns.contains(entry)) {
        let new = format!("--label ubuntu --loader '{UBUNTU}'");
        assert_has!(boot_text(b), new, "{case}");
    }
}

// Debian on a disk of its own, in the backup.

/// Ubuntu and the ESP on vda, started by Debian's entry; Debian's root on
/// vdb2, mounted at /mnt/debian, so in the backup.
fn debian_on_vdb(order: &[&str], fallback_of: &str) -> Value {
    // autorewritten
    let on_vdb = "bd000000-0000-4000-8000-000000000004";
    let v = from_debian(UBUNTU, order, fallback_of);
    let mut v = with_stub(v, on_vdb);
    let disk = at_mut(&mut v, "storage.disks.0").compact();
    let disk = disk
        .replace("vda", "vdb")
        .replace("bc000000-", "bd000000-")
        .replace("BC00-0001", "BD00-0001");
    let mut disk = json(&disk);
    set(&mut disk, "partitions.0.mounted_at", Value::Arr(vec![]));
    set(&mut disk, "partitions.1.mounted_at.0", "/mnt/debian");
    let mut add = |list: &str, x: Value| at_mut(&mut v, list).as_array_mut().unwrap().push(x);
    add("storage.disks", disk);
    for list in ["storage.fstab", "storage.mounts"] {
        let root = at_mut(&mut v, &format!("{list}.0")).compact();
        let root = root
            .replace("vda2", "vdb2")
            .replace(UBUNTUS_ROOT, on_vdb)
            .replace(r#""/","#, r#""/mnt/debian","#);
        let all = at_mut(&mut v, list).as_array_mut().unwrap();
        all.push(json(&root));
    }
    v
}

const BOTH_DISKS: &[(&str, &str)] = &[("vda", "vdc"), ("vdb", "vdd")];

/// `debian_on_vdb`'s V with Debian's root mounted nowhere: its menu is lost.
fn with_vdb_unmounted(v: &Value) -> Value {
    let mut v = v.clone();
    let mounted_at = "storage.disks.1.partitions.1.mounted_at";
    set(&mut v, mounted_at, Value::Arr(vec![]));
    for list in ["storage.fstab", "storage.mounts"] {
        let line = at_mut(&mut v, list).as_array_mut().unwrap().pop();
        assert_has!(line.unwrap().compact(), "/mnt/debian");
    }
    v
}

/// While a disk that holds something has no target (a refused run's plan),
/// nothing is said of a menu that isn't restored: the other system's may be
/// on that disk.  An empty disk needs no target, and changes nothing.
#[test]
fn a_passed_over_entry_with_a_disk_not_mapped() {
    // autorewritten
    let vda = &BOTH_DISKS[..1];
    let restored = debian_on_vdb(DEBIAN_FIRST, "");
    let lost = with_vdb_unmounted(&restored);
    // The first entry's loader not known: the fallback, a copy of nothing.
    let mut unknown = debian_on_vdb(UBUNTU_FIRST, "");
    set(&mut unknown, "boot.efi.entries.6.file", FALLBACK);
    let unknown = with_older_grub(&unknown);
    let unknown_lost = with_vdb_unmounted(&unknown);
    // Debian's root on no disk, and vdb empty.
    let mut empty = lost.clone();
    let vdb = at_mut(&mut empty, "storage.disks.1");
    set(vdb, "partition_table", Value::Null);
    set(vdb, "partitions", Value::Arr(vec![]));
    // Whether the first entry is spoken of, and this system's made first.
    for (case, v, pairs, said, puts_own_first) in [
        ("restored", &restored, BOTH_DISKS, false, false),
        ("restored, vda alone", &restored, vda, false, false),
        ("restored, none", &restored, &[], false, false),
        ("lost", &lost, BOTH_DISKS, true, true),
        ("lost, vda alone", &lost, vda, false, false),
        ("lost, none", &lost, &[], false, false),
        ("unknown", &unknown, BOTH_DISKS, false, false),
        ("unknown, vda alone", &unknown, vda, false, false),
        ("unknown, lost", &unknown_lost, BOTH_DISKS, true, false),
        ("unknown, lost, vda alone", &unknown_lost, vda, false, false),
        ("vdb empty", &empty, vda, true, true),
    ] {
        let b = built_on(v, pairs, &[]);
        assert_eq!(notes_of(&b, "GRUB is written to").len(), 1, "{case}");
        let notes = b.notes.join("\n");
        assert_eq!(notes.contains(FIRST), said, "{case}: {notes}");
        let debians = "EFI/debian's loader is the first";
        assert_eq!(notes.contains(debians), puts_own_first, "{case}: {notes}");
        let created = created(&b);
        let is_first = created.last().is_some_and(|l| l == UBUNTU);
        assert_eq!(is_first, puts_own_first, "{case}: {created:?}");
        // (But that vdb2, mounted nowhere, is made empty.)
        let mut warnings = b.notes.clone();
        warnings.retain(|n| {
            n.contains("WARNING") && !n.starts_with("vdb2: WARNING: its ext4 is made anew")
        });
        assert_empty!(warnings, "{case}");
        // Nor that Debian's menu starts this system.
        if pairs.len() < 2 {
            assert_lacks!(notes, "as the source did", "{case}");
        }
    }
}

/// Debian's root restored, and an unrelated data partition mounted nowhere,
/// made empty.  With no grub.cfg of Debian's that says where its menu is, that
/// filesystem only "may" be it: the source's order is kept, Debian's first
/// (review of 4c0d96e9).  Where Debian's entry started the source (passed
/// over), a WARNING says what to do, as before; where Ubuntu's did, nothing is
/// said.
#[test]
fn a_may_keeps_the_sources_order() {
    // autorewritten
    for (current, warnings) in [("0007", &[MAY_STOP][..]), ("0006", &[])] {
        let mut v = debian_on_vdb(DEBIAN_FIRST, "");
        let stub = "boot.esps.0.contents.debian_grub_stub";
        set(&mut v, stub, Value::Null);
        let data = "bc000000-0000-4000-8000-0000000000e3";
        add_unmounted(&mut v, 3, HALF, "ext4", data);
        set(&mut v, "boot.efi.boot_current", current);
        let b = built_on(&v, BOTH_DISKS, &[]);
        assert_empty!(b.problems, "{current}");
        assert_lacks!(b.notes, "is made first", "{current}");
        assert_eq!(notes_of(&b, "WARNING"), warnings, "{current}");
        assert_eq!(created(&b), [UBUNTU, DEBIAN], "{current}");
    }
}

/// Under any --reformat, not only of GRUB's filesystem, another system's
/// entry isn't said to start this system as it did the source: its menu
/// can be on the filesystem made again.  This system's own loader is.
#[test]
fn a_passed_over_entry_and_a_reformat_elsewhere() {
    // autorewritten
    let debians = debian_on_vdb(&["0007"], "");
    // Started by the fallback, a copy of Ubuntu's shim.
    let mut own = debian_on_vdb(UBUNTU_FIRST, UBUNTU_SHIM);
    set(&mut own, "boot.efi.entries.6.file", FALLBACK);
    set(&mut own, "boot.efi.boot_current", "0006");
    let reformat = &["--reformat", "/mnt/debian=xfs"][..];
    for (case, v, args, did) in [
        ("Debian's", &debians, &[][..], true),
        ("Debian's, --reformat", &debians, reformat, false),
        ("its own", &own, &[], true),
        ("its own, --reformat", &own, reformat, true),
    ] {
        let b = built_on(v, BOTH_DISKS, args);
        let grub = notes_of(&b, "GRUB is written to").join("\n");
        assert_has!(
            grub,
            "; the source's boot order has no entry for EFI/ubuntu, and none is made: ",
            "{case}"
        );
        let as_the_source = "this system starts as the source did, by its entry for ";
        assert_eq!(grub.contains(as_the_source), did, "{case}: {grub}");
        // (GRUB's own filesystem keeps its type.)
        assert_lacks!(grub, "--reformat", "{case}");
    }
}

// Not only where an entry is passed over (user, 2026-12-15): Ubuntu started by
// its own entry from the firmware's menu, Debian's first in `BootOrder` and
// Debian's root made empty.

/// Ubuntu, its own entry for OWN, started by the entry CURRENT, with Debian's
/// root made empty and its menu on the filesystem MENU.
fn started_by(current: &str, own: &str, order: &[&str], menu: &str) -> Value {
    let v = with_debians_root(from_debian(own, order, DEBIAN_SHIM), "ext4");
    let mut v = with_stub(v, menu);
    set(&mut v, "boot.efi.boot_current", current);
    v
}

/// B's one note on the first entry is NOTE, if any, and its boot stage makes
/// the entries MADE; an entry is passed over or not.
#[track_caller]
fn assert_first(b: &Built, note: Option<String>, made: &[&str], passed_over: usize, case: &str) {
    assert_empty!(b.problems, "{case}");
    assert_eq!(id_written(b), "ubuntu", "{case}");
    assert_eq!(first_notes(b), Vec::from_iter(note), "{case}");
    assert_empty!(notes_of(b, "WARNING"), "{case}");
    let over = notes_of(b, "GRUB is written to");
    assert_eq!(over.len(), passed_over, "{case}: {over:?}");
    assert_eq!(created(b), made, "{case}");
    assert_debians_files_are_left(b);
}

/// Also one outside `BootOrder`; with --no-nvram only said.
#[test]
fn own_entry_first_where_anothers_has_nothing_to_start() {
    // autorewritten
    let note = put_first(MADE_EMPTY, ITS_ENTRY);
    for order in [DEBIAN_FIRST, &["0007"]] {
        let v = started_by("0006", UBUNTU, order, DEBIANS_ROOT);
        let b = built_from(&v, &[]);
        let made = [DEBIAN, UBUNTU];
        assert_first(&b, Some(note.clone()), &made, 0, &format!("{order:?}"));
    }
    let v = started_by("0006", UBUNTU, DEBIAN_FIRST, DEBIANS_ROOT);
    let b = built_from(&v, &["--no-nvram"]);
    let note = not_put_first(MADE_EMPTY, ITS_ENTRY, PUT_IT_FIRST);
    assert_first(&b, Some(note), &[], 0, "--no-nvram");
}

/// With no entry of its own, a new one for its shim, or for its GRUB where
/// EFI/ubuntu has no shim.
#[test]
fn a_new_entry_is_for_grub_where_there_is_no_shim() {
    // autorewritten
    let mut v = started_by("0007", FALLBACK, DEBIAN_FIRST, DEBIANS_ROOT);
    let files = at_mut(&mut v, "boot.esps.0.contents.files").as_array_mut();
    files
        .unwrap()
        .retain(|f| f.get_str("path") != Some(UBUNTU_SHIM));
    let grub = r"\EFI\ubuntu\grubx64.efi";
    let new = format!(r#"a new entry for EFI/ubuntu's loader, {grub}, labelled "ubuntu""#);
    let note = put_first(MADE_EMPTY, &new);
    let made = [FALLBACK, DEBIAN, grub];
    assert_first(&built_from(&v, &[]), Some(note), &made, 1, "no shim");
}

#[test]
fn own_entry_stays_where_anothers_menu_is_restored_or_not_known() {
    // autorewritten
    // On this system's root.
    let restored = started_by("0006", UBUNTU, DEBIAN_FIRST, UBUNTUS_ROOT);
    let made = [UBUNTU, DEBIAN];
    assert_first(&built_from(&restored, &[]), None, &made, 0, "restored");

    // The first one's loader is the fallback, a copy of nothing, which
    // Ubuntu's 2.06 leaves.
    let order = ["0008", "0007", "0006"];
    let mut v = started_by("0006", UBUNTU, &order, DEBIANS_ROOT);
    let files = json(&esp_of(&["debian", "ubuntu"], ""));
    set(&mut v, "boot.esps.0.contents.files", files);
    let mut entry = at_mut(&mut v, "boot.efi.entries.7").clone();
    entry.put("number", "0008");
    entry.put("file", FALLBACK);
    let entries = at_mut(&mut v, "boot.efi.entries").as_array_mut();
    entries.unwrap().push(entry);
    let b = built_from(&with_older_grub(&v), &[]);
    let made = [UBUNTU, DEBIAN, FALLBACK];
    assert_first(&b, None, &made, 0, "not known");
}
