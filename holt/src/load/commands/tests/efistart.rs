//! Tests of commands/efistart.rs.

use super::{
    at_mut, built_from, built_on, esp_of, id_written, notes_of, started_from, text, with_esp_files,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::efistart::own_first_fix;

/// What the plan says when a boot entry's directory is passed over.
const PASSED_OVER: &str =
    "this system's own directory: the boot entry that started the source names";

/// Whose the fallback is goes by this system's own directory.  Ubuntu (and
/// elementary, in EFI/ubuntu) started from Debian's GRUB menu
/// (`BootCurrent` is Debian's entry): GRUB goes to EFI/ubuntu, not over
/// Debian's loader, and Debian's fallback is kept, its own renewed (user,
/// 2026-12-14).  With no entry and Debian's fallback, elementary's GRUB
/// still goes to EFI/debian (docs/design/sparky.md, S4): said, and the
/// fallback kept.
#[test]
fn ubuntu_grub_fallback_when_the_entry_is_anothers() {
    let install = |id: &str| {
        format!(
            "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram"
        )
    };
    let files = |fb: &str| esp_of(&["debian", "ubuntu"], fb);
    let from_debians_menu =
        |name: &str, fb: &str| started_from(name, &files(fb), "debian").compact();
    let deb_shim = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let deb_grub = r#", "same_as": "EFI/debian/grubx64.efi""#;
    let kept = |j: &str, id: &str, file: &str, extra: &[&str]| {
        let b = built_from(j, extra);
        let (bt, n) = (text(b.stage(Stage::Boot)), b.notes.join("\n"));
        assert!(
            !bt.contains(&format!("\n{}\n", install(id)))
                && bt.contains("*--no-extra-removable*) set -- ")
                && bt.contains(&format!("is a copy of {file}, not of EFI/ubuntu's loader")),
            "{bt}"
        );
        assert_eq!(id_written(&b), id);
        // Nor copied over as a copy of EFI/debian's GRUB.
        assert!(
            !bt.contains("/EFI/BOOT") && !bt.contains("fallback-is-grub"),
            "{bt}"
        );
        // Only one of the two is ever said.
        assert_eq!(n.contains(PASSED_OVER), id == "ubuntu", "{n}");
        assert_eq!(
            n.contains("though EFI/ubuntu is this system's by its name: if EFI/debian is another system's, its loader there is overwritten"),
            id == "debian",
            "{n}"
        );
        (n, b.problems.join("\n"))
    };
    for (fb, file) in [
        (deb_shim, "EFI/debian/shimx64.efi"),
        (deb_grub, "EFI/debian/grubx64.efi"),
    ] {
        for name in ["ubuntu24-uefi", "elementary8"] {
            for extra in [&[][..], &["--reformat", "/=xfs"], &["--no-nvram"]] {
                let (n, p) = kept(&from_debians_menu(name, fb), "ubuntu", file, extra);
                assert!(
                    !n.contains("not renewed") && !p.contains("fallback"),
                    "{n}\n{p}"
                );
                assert_eq!(
                    n.contains("make an entry for EFI/ubuntu's loader"),
                    extra == ["--no-nvram"],
                    "{n}"
                );
            }
        }
        // No entry: as with any fallback that isn't renewed.
        let j = with_esp_files("elementary8", &files(fb), false);
        let (n, p) = kept(&j, "debian", file, &[]);
        assert!(
            n.contains("GRUB is written to EFI/debian, picked with no boot entry to say")
                && n.contains("is a copy of EFI/debian's loader, not renewed"),
            "{n}"
        );
        assert!(p.is_empty(), "{p}");
        // Debian's GRUB doesn't read the filesystem made again: said, not
        // refused.
        let (n, p) = kept(&j, "debian", file, &["--reformat", "/=xfs"]);
        assert!(
            n.contains("is a copy of EFI/debian's loader, not renewed"),
            "{n}"
        );
        assert!(!p.contains("fallback"), "{p}");
    }
    // Ubuntu's own, and nobody's for certain: the command as ever.
    for fb in [r#", "same_as": "EFI/ubuntu/shimx64.efi""#, ""] {
        for name in ["ubuntu24-uefi", "elementary8"] {
            let b = built_from(&from_debians_menu(name, fb), &[]);
            let bt = text(b.stage(Stage::Boot));
            assert!(
                bt.contains(&format!("\n{}\n", install("ubuntu")))
                    && !bt.contains("extra-removable"),
                "{bt}"
            );
            assert!(
                !b.notes
                    .iter()
                    .any(|n| n.contains("this system's by its name")),
                "{:?}",
                b.notes
            );
        }
    }
    // A directory of the system's own choosing, with no other by its name:
    // its fallback is its own.
    let custom = files(deb_shim).replace("EFI/ubuntu/", "EFI/arch/");
    let b = built_from(&with_esp_files("elementary8", &custom, false), &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains(&format!("\n{}\n", install("debian"))), "{bt}");
}

/// A boot entry's directory that is positively another system's gives way
/// to this system's own, when the ESP has it with a shim or GRUB (user,
/// 2026-12-14; docs/design/sparky.md); every other keeps its place: one by
/// a name of this system's, a neutral or chosen one, its parent
/// distribution's, and any when the own one isn't there.
#[test]
fn grub_passes_over_an_entry_that_is_anothers() {
    // ID's dump, GRUB's package at VERSION (none: Arch's "grub"), started
    // by the entry for EFI/DIR, with DIRS on the ESP.  "ID VERSION" is the
    // system at that VERSION_ID, an ID alone its first supported one.
    let dump = |id: &str, version: &str, distributor: &str, dir: &str, dirs: &[&str]| {
        let mut v = started_from("ubuntu24-uefi", &esp_of(dirs, ""), dir);
        // The source's own entry, 0006, names nothing here.
        *at_mut(&mut v, &["boot", "efi", "entries", "6", "file"]) =
            Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
        // At a VERSION_ID that load supports.
        let (id, ver) = id.split_once(' ').unwrap_or((id, ""));
        let row = crate::osrel::SUPPORTED
            .iter()
            .find(|r| r.0 == id && (ver.is_empty() || r.1 == ver));
        *at_mut(&mut v, &["os", "id"]) = Value::Str(id.into());
        *at_mut(&mut v, &["os", "version_id"]) =
            Value::Str(row.expect(id).1.trim_matches('*').into());
        *at_mut(
            &mut v,
            &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"],
        ) = Value::Str(distributor.into());
        let j = v.compact();
        if version.is_empty() {
            j.replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
                .replace(r#""grub-common":"#, r#""x-grub-common":"#)
                .replace(r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#)
        } else {
            j.replace("2.12-1ubuntu7.3", version)
        }
    };
    let ubuntus = "2.12-1ubuntu7.3";
    let debians = "2.12-9+deb13u2";
    let lsb = "`lsb_release -i -s 2> /dev/null || echo Debian`";
    #[rustfmt::skip]
    let cases = [
        // Another system's: passed over, whoever's GRUB it is, and
        // whatever the case; the own one as the ESP spells it.
        ("ubuntu", ubuntus, lsb, "debian", &["debian", "ubuntu"][..], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "Debian", &["debian", "Ubuntu"], "Ubuntu"),
        ("ubuntu", ubuntus, lsb, "opensuse", &["opensuse", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "kali", &["kali", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "Microsoft", &["ubuntu"], "ubuntu"),
        ("debian", debians, lsb, "ubuntu", &["debian", "ubuntu"], "debian"),
        ("debian", debians, lsb, "fedora", &["debian", "fedora"], "debian"),
        ("linuxmint", ubuntus, lsb, "debian", &["debian", "ubuntu"], "ubuntu"),
        ("zorin", ubuntus, lsb, "debian", &["debian", "zorin"], "zorin"),
        ("neon", ubuntus, "KDE neon User Edition", "fedora", &["fedora", "neon"], "neon"),
        ("kali", "2.14-4+kali1", lsb, "ubuntu", &["kali", "ubuntu"], "kali"),
        ("sparky", debians, "Sparky", "ubuntu", &["debian", "sparky", "ubuntu"], "sparky"),
        ("arch", "", "Arch", "ubuntu", &["arch", "ubuntu"], "arch"),
        ("arch", "", "pearOS NiceC0re", "debian", &["arch", "debian", "pearOS_NiceC0re"], "pearOS_NiceC0re"),
        ("endeavouros", "", "Arch", "ubuntu", &["endeavouros", "ubuntu"], "endeavouros"),
        ("garuda", "", "Garuda", "manjaro", &["Garuda", "manjaro"], "Garuda"),
        ("void", "", "Void", "arch", &["Void", "arch"], "Void"),
        // A neutral or chosen name: the live one, beside a stale one by
        // the system's name.
        ("arch", "", "Arch", "GRUB", &["GRUB", "arch"], "GRUB"),
        // Aurora's own installs are in EFI/fedora, so this is a chosen name.
        ("arch", "", "Arch", "aurora", &["aurora", "arch"], "aurora"),
        ("ubuntu", ubuntus, lsb, "mine", &["mine", "ubuntu"], "mine"),
        ("arch", "", "Arch", "refind", &["arch"], "refind"),
        // MX's and antiX's os-release ID is debian: theirs.
        ("debian", debians, lsb, "MX", &["MX", "debian"], "MX"),
        ("debian", debians, lsb, "antiX", &["antiX", "debian"], "antiX"),
        // One of this system's own names, though the parent's too.
        ("endeavouros", "", "Arch", "arch", &["arch", "endeavouros"], "arch"),
        ("linuxmint", ubuntus, lsb, "ubuntu", &["linuxmint", "ubuntu"], "ubuntu"),
        ("elementary", ubuntus, lsb, "ubuntu", &["elementary", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, "Linux Lite", "ubuntu", &["Linux_Lite", "ubuntu"], "ubuntu"),
        // A derivative's parent's: may be the derivative's own directory,
        // the one by its name a stale one.  It stays, though beside a
        // real Ubuntu (Debian, Arch) it is that one's, as before.
        ("zorin", ubuntus, lsb, "ubuntu", &["ubuntu", "zorin"], "ubuntu"),
        ("neon", ubuntus, "KDE neon User Edition", "ubuntu", &["neon", "ubuntu"], "ubuntu"),
        ("tuxedo", ubuntus, "TUXEDO OS", "ubuntu", &["tuxedo", "ubuntu"], "ubuntu"),
        ("anduinos", "", lsb, "ubuntu", &["AnduinOS", "ubuntu"], "ubuntu"),
        ("kali", "2.14-4+kali1", lsb, "debian", &["debian", "kali"], "debian"),
        ("devuan", debians, lsb, "debian", &["debian", "devuan"], "debian"),
        ("sparky", debians, "Sparky", "debian", &["debian", "sparky"], "debian"),
        // Mint's Debian edition: Mint's ID, Debian's GRUB in EFI/debian,
        // ahead of a stale directory by the ID; one that an entry names is
        // followed.
        ("linuxmint 7", debians, lsb, "debian", &["debian", "linuxmint"], "debian"),
        ("linuxmint 7", debians, lsb, "ubuntu", &["debian", "linuxmint", "ubuntu"], "debian"),
        ("linuxmint 7", debians, lsb, "linuxmint", &["debian", "linuxmint"], "linuxmint"),
        ("manjaro", "", "Manjaro", "arch", &["Manjaro", "arch"], "arch"),
        ("garuda", "", "Garuda", "arch", &["Garuda", "arch"], "arch"),
        ("biglinux", "", "BigLinux", "manjaro", &["BigLinux", "manjaro"], "manjaro"),
        // No directory of its own with a shim or GRUB: as before.
        ("ubuntu", ubuntus, lsb, "debian", &["debian"], "debian"),
        ("linuxmint", ubuntus, lsb, "debian", &["debian", "mint"], "debian"),
    ];
    for (id, version, distributor, dir, dirs, want) in cases {
        let b = built_from(&dump(id, version, distributor, dir, dirs), &[]);
        let n = b.notes.join("\n");
        let what = format!("{id} {distributor} {dir} {dirs:?}");
        assert_eq!(id_written(&b), want, "{what}");
        let over = !want.eq_ignore_ascii_case(dir);
        assert_eq!(n.contains(PASSED_OVER), over, "{what}: {n}");
        // No entry of its own in any of these: what starts it is said (not
        // an entry whose loader isn't on the ESP).
        assert_eq!(
            n.contains(&format!(
                "the source's boot order has no entry for EFI/{want}, and none is made: "
            )),
            over,
            "{what}: {n}"
        );
        assert_eq!(
            n.contains(&format!("this system starts as the source did, by its entry for \\EFI\\{dir}\\shimx64.efi, made again")),
            over && dirs.iter().any(|d| d.eq_ignore_ascii_case(dir)),
            "{what}: {n}"
        );
    }
}

/// A passed-over entry is still made again, in the source's order, and so
/// is this system's own; of two directories by its names, the one with an
/// entry gets GRUB.  With --reformat of GRUB's filesystem the note says
/// what the other's loader can't be counted on for; with --no-nvram, not
/// that the other's menu starts this system.
#[test]
fn a_passed_over_entry_is_made_again() {
    let dirs = &["debian", "elementary", "ubuntu"];
    for name in ["ubuntu24-uefi", "elementary8"] {
        let j = started_from(name, &esp_of(dirs, ""), "debian").compact();
        let plan = |extra: &[&str]| {
            let b = built_from(&j, extra);
            assert_eq!(id_written(&b), "ubuntu");
            let n = b.notes.join("\n");
            assert!(
                n.contains(&format!("GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored")),
                "{n}"
            );
            assert!(!n.contains("boot order"), "{n}");
            (text(b.stage(Stage::Boot)), n, b.problems.join("\n"))
        };
        let (bt, n, p) = plan(&[]);
        assert!(p.is_empty() && !n.contains("--reformat"), "{p}\n{n}");
        // Made in reverse: Debian's, last in BootOrder, first.
        let deb = bt.find("--loader '\\EFI\\debian\\shimx64.efi'").expect(&bt);
        let own = bt.find("--loader '\\EFI\\ubuntu\\shimx64.efi'").expect(&bt);
        assert!(deb < own, "{bt}");
        // Nothing but that entry names Debian's directory.
        assert!(!bt.contains("EFI/debian"), "{bt}");
        let (_, n, p) = plan(&["--reformat", "/=xfs"]);
        assert!(
            n.contains("; --reformat: EFI/debian's loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/ubuntu's loader"),
            "{n}"
        );
        assert!(!p.contains("EFI/"), "{p}");
    }
}

/// Ubuntu's dump started by Debian's entry, the source's boot order being
/// ORDER, its own entry (0006) for OWN, and the fallback with FB.
fn from_debian(own: &str, order: &[&str], fb: &str) -> Value {
    let mut v = started_from(
        "ubuntu24-uefi",
        &esp_of(&["debian", "ubuntu"], fb),
        "debian",
    );
    *at_mut(&mut v, &["boot", "efi", "entries", "6", "file"]) = Value::Str(own.into());
    *at_mut(&mut v, &["boot", "efi", "boot_order"]) =
        Value::Arr(order.iter().map(|n| Value::Str((*n).into())).collect());
    v
}

/// The note's words for WAYS, what is known to start this system.
fn starts(ways: &str) -> String {
    if ways.is_empty() {
        String::new()
    } else {
        format!("this system starts {ways}; ")
    }
}

/// What starts this system when no entry made again names its directory: an
/// entry not in `BootOrder` isn't made again; the fallback counts where
/// load writes it (Ubuntu's default, --removable), not where another
/// system's is kept; the entry that started the source where it is made.
#[test]
fn a_passed_over_entry_and_what_starts_this_system() {
    let (own, boot) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\BOOT\\BOOTX64.EFI");
    let ubuntus = r#", "same_as": "EFI/ubuntu/shimx64.efi""#;
    let debians = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let did = "as the source did, by its entry for \\EFI\\debian\\shimx64.efi, made again";
    let fallback = "by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader";
    let no: &[&str] = &["--no-nvram"];
    let removable: &[&str] = &["--no-nvram", "--removable"];
    #[rustfmt::skip]
    let cases = [
        (boot, &["0007", "0006"][..], ubuntus, &[][..], format!("{did}, or {fallback}")),
        (boot, &["0007", "0006"], debians, &[], did.to_string()),
        (boot, &["0007", "0006"], ubuntus, no, fallback.to_string()),
        (boot, &["0007", "0006"], debians, no, String::new()),
        (boot, &["0007", "0006"], debians, removable, fallback.to_string()),
        // Its own entry is there, but not in the order.
        (own, &["0007"], debians, &[], did.to_string()),
        // BootCurrent's isn't in the order either.
        (own, &[], debians, &[], String::new()),
    ];
    for (file, order, fb, extra, ways) in cases {
        let ways = starts(&ways);
        let b = built_from(&from_debian(file, order, fb).compact(), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!(
                "GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored; the source's boot order has no entry for EFI/ubuntu, and none is made: {ways}to start it from EFI/ubuntu, make one (efibootmgr --create --loader)"
            )],
            "{file} {order:?} {extra:?}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert!(!bt.contains(&format!("--loader '{own}'")), "{bt}");
        assert!(notes_of(&b, "WARNING").is_empty(), "{:?}", b.notes);
    }
}

/// The directory passed over needn't be what started the source: Ubuntu
/// started by an entry for the fallback, Windows's entry in the order too;
/// or an entry of a system that is gone, its directory not on the ESP.  The
/// plan doesn't say that its menu started this system, nor that a loader
/// that isn't there is left.
#[test]
fn a_passed_over_entry_that_did_not_start_the_source() {
    let boot = "\\EFI\\BOOT\\BOOTX64.EFI";
    for (dir, there) in [("Microsoft", true), ("debian", false)] {
        let mut v = from_debian(boot, &["0006", "0007"], "");
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str("0006".into());
        *at_mut(&mut v, &["boot", "efi", "entries", "7", "file"]) =
            Value::Str(format!("\\EFI\\{dir}\\Boot\\bootmgfw.efi"));
        let mut files = vec![r#"{"path": "EFI/ubuntu/shimx64.efi"}"#];
        if there {
            files.push(r#"{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}"#);
        }
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
            crate::json::parse(&format!("[{}]", files.join(", "))).unwrap();
        let b = built_from(&v.compact(), &["--reformat", "/=xfs"]);
        let left = if there {
            ", whose loader is left as restored"
        } else {
            ""
        };
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!(
                "GRUB is written to EFI/ubuntu, this system's own directory: the source's first boot entry that names a directory names EFI/{dir}, another system's{left}; the source's boot order has no entry for EFI/ubuntu, and none is made: this system starts by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader; to start it from EFI/ubuntu, make one (efibootmgr --create --loader)"
            )]
        );
    }
}

/// Partition N, SECTORS from the end of the root's, added to Ubuntu's dump
/// V: a TY filesystem with UUID, mounted nowhere, so made empty.
fn add_unmounted(v: &mut Value, n: u64, sectors: u64, ty: &str, uuid: &str) {
    let parts = at_mut(v, &["storage", "disks", "0", "partitions"]);
    let Value::Arr(parts) = parts else { panic!() };
    let mut p = parts[if ty == "vfat" { 0 } else { 1 }].clone();
    let start = parts[1].get("start_lba").and_then(Value::as_u64).unwrap();
    let rest = parts[1].get("sectors").and_then(Value::as_u64).unwrap() - sectors;
    for (p, start, len) in [
        (&mut parts[1], start, rest),
        (&mut p, start + rest, sectors),
    ] {
        *at_mut(p, &["start_lba"]) = start.into();
        *at_mut(p, &["end_lba"]) = (start + len - 1).into();
        *at_mut(p, &["sectors"]) = len.into();
        *at_mut(p, &["start_bytes"]) = (start * 512).into();
        *at_mut(p, &["size_bytes"]) = (len * 512).into();
        if at_mut(p, &["content", "type"]).as_str() == Some("ext4") {
            *at_mut(p, &["content", "blocks"]) = (len / 8).into();
            *at_mut(p, &["content", "size_bytes"]) = (len * 512).into();
        }
    }
    for (k, x) in [
        ("name", format!("vda{n}")),
        ("path", format!("/dev/vda{n}")),
        ("uuid", format!("bc000000-0000-4000-8000-0000000000d{n}")),
    ] {
        *at_mut(&mut p, &[k]) = Value::Str(x);
    }
    *at_mut(&mut p, &["number"]) = n.into();
    *at_mut(&mut p, &["content", "type"]) = Value::Str(ty.into());
    *at_mut(&mut p, &["content", "uuid"]) = Value::Str(uuid.into());
    *at_mut(&mut p, &["links"]) = Value::Arr(vec![]);
    *at_mut(&mut p, &["mounted_at"]) = Value::Arr(vec![]);
    parts.push(p);
}

/// Half of the root of Ubuntu's dump, for `add_unmounted`.
const HALF: u64 = 15_993_856;

/// `debian_grub_stub` of an EFI/debian/grub.cfg that searches for UUID.
fn stub_of(uuid: &str) -> Value {
    crate::json::parse(&format!(
        r#"{{"search_uuids": ["{uuid}"], "prefix": null, "configfile": null}}"#
    ))
    .unwrap()
}

/// What the plan says where EFI/D's loader, by the entry for F, is the
/// first that starts anything and WHY its menu is lost (`put_own_first`):
/// MINE, this system's entry, is made first, or with --no-nvram, HOW, said.
fn put_first(d: &str, f: &str, why: &str, mine: &str, how: Option<&str>) -> String {
    let head = first_head(d, f, why);
    match how {
        None => format!(
            "{head}, so {mine} is made first, the source's others after it in their order, EFI/{d}'s files left as they are"
        ),
        Some(how) => format!(
            "--no-nvram: no boot entry is made. With the source's: {head}; load would make {mine} first, the source's others after it in their order: {how}"
        ),
    }
}

/// What `put_first` and the WARNING of a "may" say first.
fn first_head(d: &str, f: &str, why: &str) -> String {
    format!(
        "EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for {f}, and {why}: it can stop there with nothing to start, and not go on to this system's"
    )
}

/// Ubuntu's own entry, 0006 in its dump, as `put_first` names it.
const UBUNTUS: &str = "this system's entry for \\EFI\\ubuntu\\shimx64.efi (\"Ubuntu\")";

/// A new entry for Ubuntu's shim on vda1 (vdb1 restored), as `put_first`
/// names it.
const NEW_UBUNTU: &str =
    "a new entry for EFI/ubuntu's loader, \\EFI\\ubuntu\\shimx64.efi, labelled \"ubuntu\"";

/// The notes `put_first` makes, of B.
fn put_first_notes(b: &Built) -> Vec<String> {
    let mut n = notes_of(b, "EFI/");
    n.retain(|n| n.contains(FIRST));
    n.extend(notes_of(
        b,
        "--no-nvram: no boot entry is made. With the source's: ",
    ));
    n
}

/// The loaders of BT's efibootmgr --create, in the order made (so the last
/// is first).
fn created(bt: &str) -> Vec<String> {
    bt.lines()
        .filter(|l| l.contains("efibootmgr --quiet --create"))
        .filter_map(|l| {
            l.split("--loader '")
                .nth(1)?
                .split('\'')
                .next()
                .map(str::to_string)
        })
        .collect()
}

/// Another system's loader left first in the boot order, and what it
/// starts not in the backup: its filesystem was mounted nowhere, so load
/// makes it empty, and GRUB stops at its prompt where it once had Ubuntu's
/// loader in its place (booted on Chopin).  This system's entry is made
/// first, a new one where the source has none (user, 2026-12-15); with
/// --no-nvram the plan says so.  By EFI/debian's grub.cfg where the dump
/// has it; no way that leads through Debian's menu is named.  With no such
/// grub.cfg a filesystem made empty only "may" be its: the source's order,
/// and a WARNING says what to do, as before 2026-12-15.
#[test]
fn a_passed_over_entry_whose_system_is_not_in_the_backup() {
    let (own, boot) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\BOOT\\BOOTX64.EFI");
    let (root, other) = (
        "bc000000-0000-4000-8000-000000000004",
        "bc000000-0000-4000-8000-0000000000d4",
    );
    // STUB: what EFI/debian/grub.cfg searches for.  EMPTY: vda3, Debian's
    // root, beside Ubuntu's, with its UUID.
    let dump = |own: &str, order: &[&str], stub: Option<&str>, empty: Option<&str>| {
        let mut v = from_debian(own, order, r#", "same_as": "EFI/debian/shimx64.efi""#);
        if let Some(ty) = empty {
            add_unmounted(&mut v, 3, HALF, ty, other);
        }
        if let Some(u) = stub {
            *at_mut(
                &mut v,
                &["boot", "esps", "0", "contents", "debian_grub_stub"],
            ) = stub_of(u);
        }
        v.compact()
    };
    let first = &["0007", "0006"][..];
    let no: &[&str] = &["--no-nvram"];
    let made_empty =
        "vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
    let elsewhere = format!("its menu is on the filesystem {other}, which load doesn't make");
    #[rustfmt::skip]
    let cases = [
        (own, first, Some(other), Some("ext4"), &[][..], Some(format!("its menu was on {made_empty}"))),
        (own, first, None, Some("ext4"), &[], Some(format!("its menu or system may have been on {made_empty}"))),
        (own, first, Some(other), None, &[], Some(elsewhere)),
        // Nothing made again leads to this system, or nothing is made.
        (boot, first, Some(other), Some("ext4"), &[], Some(format!("its menu was on {made_empty}"))),
        (own, first, Some(other), Some("ext4"), no, Some(format!("its menu was on {made_empty}"))),
        // Its own entry first; its menu on this system's root (the farm
        // guest's), whatever else is empty; nothing empty.
        (own, &["0006", "0007"], Some(other), Some("ext4"), &[], None),
        (own, first, Some(root), Some("ext4"), &[], None),
        (own, first, None, None, &[], None),
        // Swap is never a menu's.
        (own, first, None, Some("swap"), &[], None),
        // The fallback is this system's, its entry before Debian's.
        (boot, &["0006", "0007"], Some(other), Some("ext4"), &["--removable"], None),
    ];
    let deb = "\\EFI\\debian\\shimx64.efi";
    for (file, order, stub, empty, extra, want) in cases {
        let b = built_from(&dump(file, order, stub, empty), extra);
        let what = format!("{file} {order:?} {stub:?} {empty:?} {extra:?}");
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        let (mine, how) = if file == own {
            (UBUNTUS, "put it first (efibootmgr --bootorder)")
        } else {
            (
                NEW_UBUNTU,
                "make one, which goes first (efibootmgr --create --disk /dev/vdb --part 1 --label ubuntu --loader '\\EFI\\ubuntu\\shimx64.efi')",
            )
        };
        let how = (extra == no).then_some(how);
        let may = stub.is_none();
        let warn: Vec<String> = want
            .iter()
            .filter(|_| may)
            .map(|why| {
                format!(
                    "WARNING: {}: {}",
                    first_head("debian", deb, why),
                    own_first_fix("ubuntu")
                )
            })
            .collect();
        let want: Vec<String> = want
            .iter()
            .filter(|_| !may)
            .map(|why| put_first("debian", deb, why, mine, how))
            .collect();
        assert_eq!(put_first_notes(&b), want, "{what}");
        assert_eq!(notes_of(&b, "WARNING"), warn, "{what}: {:?}", b.notes);
        // Debian's menu is no way to start it then; the entry made first
        // is, so no other way is asked for.
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(
            n.contains(PASSED_OVER) && !n.contains("as the source did"),
            "{n}"
        );
        assert_eq!(
            n.contains("and none is made"),
            (want.is_empty() || how.is_some()) && file == boot,
            "{what}: {n}"
        );
        // The source's entries are made again in their order all the same,
        // after this system's.
        let bt = text(b.stage(Stage::Boot));
        let made = match (extra == no, &want[..], file == own) {
            (true, ..) => vec![],
            (false, [], _) if order == first => vec![own, deb],
            (false, [], _) => vec![deb, file],
            (false, [_], true) => vec![deb, own],
            (false, [_], false) => vec![file, deb, own],
            _ => unreachable!(),
        };
        assert_eq!(created(&bt), made, "{what}: {bt}");
        // The other system's files are left as they are.
        assert!(
            !bt.lines()
                .any(|l| !l.starts_with('#') && l.contains("EFI/debian")),
            "{bt}"
        );
    }
}

/// A grub-install that doesn't write the fallback (Ubuntu's before 2.12)
/// leaves it as restored: whose it is says the file list of the ESP its
/// entry is on (`loader_of`), here GRUB's, vda1, or a second one, vda4.
/// The first entry that starts something decides: another system's loader
/// whose menu is gone, by its directory or as the fallback, is named, and
/// this system's entry made first (`put_own_first`); this system's isn't;
/// of one that nothing in the dump tells, only that is said, and the order
/// is the source's.  "As the source did" is said of no such one.
#[test]
fn a_passed_over_entry_and_a_fallback_left_as_restored() {
    const GONE: &str = "bc000000-0000-4000-8000-0000000000d4";
    /// What the plan says of the first entry.
    #[derive(Clone, Copy, PartialEq)]
    enum Says {
        Nothing,
        /// That this directory's loader is first, and this system's entry
        /// is put before it.
        Warns(&'static str),
        /// That this directory's loader is first and its menu "may" be
        /// gone (no grub.cfg of Debian's says where it is): a WARNING, the
        /// source's order kept.
        May(&'static str),
        /// That what it starts isn't known.
        Unknown,
    }
    use Says::{May, Nothing, Unknown, Warns};
    // Boot entries: the fallback's and Debian's on vda1 and on vda4,
    // Ubuntu's, and one for a directory that isn't there.
    let entries = [
        ("fb1", "vda1", "\\EFI\\BOOT\\BOOTX64.EFI"),
        ("deb1", "vda1", "\\EFI\\debian\\shimx64.efi"),
        ("win1", "vda1", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"),
        ("ubu1", "vda1", "\\EFI\\ubuntu\\shimx64.efi"),
        ("mine1", "vda1", "\\EFI\\mine\\shimx64.efi"),
        ("old1", "vda1", "\\EFI\\fedora\\shimx64.efi"),
        ("top1", "vda1", "\\shellx64.efi"),
        ("fb4", "vda4", "\\EFI\\BOOT\\BOOTX64.EFI"),
        ("deb4", "vda4", "\\EFI\\debian\\shimx64.efi"),
    ];
    let file = |n: &str| entries.iter().find(|e| e.0 == n).unwrap().2;
    let ubu = r#", "same_as": "EFI/ubuntu/shimx64.efi""#;
    let deb = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let win = r#", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi""#;
    let arch = r#", "same_as": "EFI/arch/grubx64.efi""#;
    let mine = r#", "same_as": "EFI/mine/shimx64.efi""#;
    let all = &["arch", "debian", "mine", "ubuntu"][..];
    let esp1 = |fb: &str| {
        esp_of(all, fb).replace('[', r#"[{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}, "#)
    };
    // Debian's and Ubuntu's shims the same file.
    let both = esp1(deb).replace(
        r#""EFI/ubuntu/shimx64.efi""#,
        r#""EFI/ubuntu/shimx64.efi", "same_as": "EFI/debian/shimx64.efi""#,
    );
    let ubuntus_esp = esp_of(&["ubuntu"], ubu);
    let debians_esp = esp_of(&["debian"], deb);
    let no: &[&str] = &["--no-nvram"];
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    // BootCurrent; BootOrder; vda1's files; vda4's, when mounted at the
    // dump; load's options; whether it starts "as the source did"; and
    // what is said of the first entry.
    #[rustfmt::skip]
    let cases: Vec<(&str, &[&str], String, Option<&String>, &[&str], bool, Says)> = vec![
        // The fallback is this system's.
        ("fb1", &["fb1", "deb1"], esp1(ubu), None, &[], true, Nothing),
        ("fb1", &["fb1", "win1"], esp1(ubu), None, &[], true, Nothing),
        ("fb1", &["fb1", "deb1"], esp1(ubu), None, no, false, Nothing),
        ("fb1", &["deb1", "fb1"], esp1(ubu), None, &[], true, Warns("debian")),
        ("deb1", &["deb1", "fb1"], esp1(ubu), None, no, false, Warns("debian")),
        ("deb1", &["fb1", "deb1"], esp1(ubu), None, &[], false, Nothing),
        // Debian's, whose menu is gone: the same as its own entry.
        ("fb1", &["fb1", "deb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "ubu1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "ubu1", "deb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "win1"], esp1(win), None, &[], false, May("Microsoft")),
        // A third system's: its loader is named, not Debian's.
        ("deb1", &["fb1", "deb1"], esp1(arch), None, &[], false, May("arch")),
        // Nobody's that the dump shows: a copy of nothing, of a directory
        // by no system's name, or of two systems' loader.
        ("deb1", &["fb1", "deb1"], esp1(""), None, &[], false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, &[], false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, no, false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, reformat, false, Unknown),
        ("deb1", &["fb1", "deb1"], esp1(mine), None, &[], false, Unknown),
        ("deb1", &["fb1", "deb1"], both, None, &[], false, Unknown),
        ("deb1", &["mine1", "deb1"], esp1(ubu), None, &[], false, Unknown),
        ("deb1", &["top1", "deb1"], esp1(ubu), None, &[], false, Unknown),
        // Its file isn't there: the firmware goes on to the next.
        ("deb1", &["old1", "deb1", "ubu1"], esp1(ubu), None, &[], false, Warns("debian")),
        ("deb1", &["old1", "ubu1", "deb1"], esp1(ubu), None, &[], false, Nothing),
        // Debian's ESP is vda4.
        ("deb4", &["fb4", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Warns("debian")),
        ("fb4", &["fb4", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Warns("debian")),
        ("fb4", &["fb1", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Nothing),
        // vda4 not mounted at the dump.
        ("deb1", &["fb4", "deb1"], esp1(ubu), None, &[], false, Unknown),
        ("fb4", &["fb4", "deb1"], esp1(ubu), None, &[], false, Unknown),
        // vda4 is this system's, vda1's fallback Debian's.
        ("fb4", &["fb4", "deb1"], esp1(deb), Some(&ubuntus_esp), &[], true, Nothing),
        ("fb4", &["fb1", "fb4"], esp1(deb), Some(&ubuntus_esp), &[], true, Warns("debian")),
    ];
    for (current, order, vda1, vda4, extra, did, says) in cases {
        let what = format!("{current} {order:?} {vda1} {vda4:?} {extra:?}");
        let mut v = started_from("ubuntu24-uefi", &vda1, "debian");
        let e = at_mut(&mut v, &["boot", "efi", "entries", "7"]).clone();
        let made = entries.iter().map(|(n, part, file)| {
            let mut e = e.clone();
            *at_mut(&mut e, &["number"]) = Value::Str((*n).into());
            *at_mut(&mut e, &["file"]) = Value::Str((*file).into());
            *at_mut(&mut e, &["partition", "device"]) = Value::Str((*part).into());
            e
        });
        *at_mut(&mut v, &["boot", "efi", "entries"]) = Value::Arr(made.collect());
        *at_mut(&mut v, &["boot", "efi", "boot_order"]) =
            Value::Arr(order.iter().map(|n| Value::Str((*n).into())).collect());
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        let mut esp4 = at_mut(&mut v, &["boot", "esps", "0"]).clone();
        for (esp, files) in [
            (at_mut(&mut v, &["boot", "esps", "0"]), Some(&vda1)),
            (&mut esp4, vda4),
        ] {
            match files {
                Some(f) => {
                    *at_mut(esp, &["contents", "files"]) = crate::json::parse(f).unwrap();
                    *at_mut(esp, &["contents", "debian_grub_stub"]) = if f.contains("EFI/debian") {
                        stub_of(GONE)
                    } else {
                        Value::Null
                    };
                }
                None => *at_mut(esp, &["contents"]) = Value::Null,
            }
        }
        *at_mut(&mut esp4, &["device"]) = Value::Str("vda4".into());
        *at_mut(&mut esp4, &["mounted_at"]) =
            vda4.map_or(Value::Null, |_| Value::Str("/boot/efi2".into()));
        match at_mut(&mut v, &["boot", "esps"]) {
            Value::Arr(a) => a.push(esp4),
            _ => panic!(),
        }
        add_unmounted(&mut v, 3, HALF, "ext4", GONE);
        add_unmounted(&mut v, 4, 1_562_624, "vfat", "BC00-00D4");
        let j = v.compact().replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2");
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(
            n.contains("another system's, whose loader is left as restored"),
            "{what}: {n}"
        );
        let ways = if did {
            format!(
                "as the source did, by its entry for {}, made again",
                file(current)
            )
        } else {
            String::new()
        };
        // (Unless this system's entry is made first.)
        let put = matches!(says, Warns(_)) && extra != no;
        assert_eq!(
            n.contains(&format!(
                "and none is made: {}to start it from EFI/ubuntu, make one",
                starts(&ways)
            )),
            !order.contains(&"ubu1") && !put,
            "{what}: {n}"
        );
        let warn = notes_of(&b, "WARNING");
        match says {
            May(d) => assert!(warn.len() == 1 && warn[0].starts_with(&format!("WARNING: EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for {}, and its menu or system may have been on ", file(order[0]))), "{what}: {warn:?}"),
            _ => assert!(warn.is_empty(), "{what}: {:?}", b.notes),
        }
        let first = put_first_notes(&b);
        let unknown: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.contains("what it starts isn't known"))
            .collect();
        match says {
            Nothing | May(_) => assert!(
                first.is_empty() && unknown.is_empty(),
                "{what}: {first:?} {unknown:?}"
            ),
            Warns(d) => {
                assert!(
                    unknown.is_empty() && first.len() == 1,
                    "{what}: {first:?} {unknown:?}"
                );
                let head = format!(
                    "EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for "
                );
                let no_nvram = "--no-nvram: no boot entry is made. With the source's: ";
                let start = if put {
                    head
                } else {
                    format!("{no_nvram}{head}")
                };
                assert!(first[0].starts_with(&start), "{what}: {first:?}");
            }
            Unknown => {
                assert!(
                    first.is_empty() && unknown.len() == 1,
                    "{what}: {first:?} {unknown:?}"
                );
                assert!(unknown[0].starts_with(&format!("the entry for {} is the first in the source's boot order that starts anything, and what it starts isn't known; EFI/debian's loader may have nothing to start: its menu was on vda3 (ext4), made empty", file(order[0]))), "{what}: {unknown:?}");
            }
        }
        // Left as restored (--reformat compares the two first).
        let bt = text(b.stage(Stage::Boot));
        assert!(!bt.contains("\ncp "), "{bt}");
        // Made last, so first: this system's own entry, where it is put.
        let last = created(&bt).pop();
        let own = last
            .as_deref()
            .is_some_and(|l| l.contains("ubuntu") || l.contains("BOOT"));
        assert!(!put || own, "{what}: {bt}");
        if put && !order.iter().any(|e| ["ubu1", "fb1", "fb4"].contains(e)) {
            assert!(
                bt.contains("--label ubuntu --loader '\\EFI\\ubuntu\\shimx64.efi'"),
                "{what}: {bt}"
            );
        }
    }
}

/// Ubuntu and the ESP on vda, started by Debian's entry; Debian's root on
/// vdb2, mounted at /mnt/debian, so in the backup.
fn debian_on_vdb(order: &[&str], fb: &str) -> Value {
    const ROOT: &str = "bc000000-0000-4000-8000-000000000004";
    const DEBIANS: &str = "bd000000-0000-4000-8000-000000000004";
    let mut v = from_debian("\\EFI\\ubuntu\\shimx64.efi", order, fb);
    *at_mut(
        &mut v,
        &["boot", "esps", "0", "contents", "debian_grub_stub"],
    ) = stub_of(DEBIANS);
    let disk = at_mut(&mut v, &["storage", "disks", "0"]).compact();
    let disk = disk.replace("vda", "vdb").replace("bc000000-", "bd000000-");
    let mut disk = crate::json::parse(&disk.replace("BC00-0001", "BD00-0001")).unwrap();
    *at_mut(&mut disk, &["partitions", "0", "mounted_at"]) = Value::Arr(vec![]);
    *at_mut(&mut disk, &["partitions", "1", "mounted_at", "0"]) = Value::Str("/mnt/debian".into());
    let root = |v: &mut Value, k: &str| {
        let x = at_mut(v, &["storage", k, "0"]).compact();
        let x = x.replace("vda2", "vdb2").replace(ROOT, DEBIANS);
        crate::json::parse(&x.replace(r#""/","#, r#""/mnt/debian","#)).unwrap()
    };
    let (fstab, mount) = (root(&mut v, "fstab"), root(&mut v, "mounts"));
    for (k, x) in [("disks", disk), ("fstab", fstab), ("mounts", mount)] {
        match at_mut(&mut v, &["storage", k]) {
            Value::Arr(a) => a.push(x),
            _ => panic!("{k}"),
        }
    }
    v
}

/// What the plan says of a first entry whose menu isn't restored.
const FIRST: &str = "the first in the source's boot order that starts anything";

/// While a disk that holds something has no target (a refused run's plan),
/// nothing is said of a menu that isn't restored: the other system's may be
/// on that disk.  An empty disk needs no target, and changes nothing.
#[test]
fn a_passed_over_entry_with_a_disk_not_mapped() {
    let deb = &["0007", "0006"][..];
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let vda = &both[..1];
    let debians = debian_on_vdb(deb, "");
    // The first entry's loader not known: the fallback, a copy of nothing.
    let mut unknown = debian_on_vdb(&["0006", "0007"], "");
    *at_mut(&mut unknown, &["boot", "efi", "entries", "6", "file"]) =
        Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
    let unknown = crate::json::parse(
        &unknown
            .compact()
            .replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2"),
    )
    .unwrap();
    // Debian's root mounted nowhere: its menu is lost.
    let lost = |v: &Value| {
        let mut v = v.clone();
        *at_mut(
            &mut v,
            &["storage", "disks", "1", "partitions", "1", "mounted_at"],
        ) = Value::Arr(vec![]);
        for k in ["fstab", "mounts"] {
            match at_mut(&mut v, &["storage", k]) {
                Value::Arr(a) => a.pop(),
                _ => panic!("{k}"),
            };
        }
        v
    };
    // Debian's root on no disk, and vdb empty.
    let mut empty = lost(&debians);
    let disk = at_mut(&mut empty, &["storage", "disks", "1"]);
    *at_mut(disk, &["partition_table"]) = Value::Null;
    *at_mut(disk, &["partitions"]) = Value::Arr(vec![]);
    for (what, v, pairs, says) in [
        ("restored", &debians, both, false),
        ("restored, vda alone", &debians, vda, false),
        ("restored, none", &debians, &[][..], false),
        ("lost", &lost(&debians), both, true),
        ("lost, vda alone", &lost(&debians), vda, false),
        ("lost, none", &lost(&debians), &[], false),
        ("unknown", &unknown, both, false),
        ("unknown, vda alone", &unknown, vda, false),
        ("unknown, lost", &lost(&unknown), both, true),
        ("unknown, lost, vda alone", &lost(&unknown), vda, false),
        ("vdb empty", &empty, vda, true),
    ] {
        let b = built_on(v, pairs, &[]);
        let n = b.notes.join("\n");
        assert_eq!(notes_of(&b, "GRUB is written to").len(), 1, "{what}: {n}");
        assert_eq!(n.contains(FIRST), says, "{what}: {n}");
        // This system's entry made first, or no change.
        let put = says && !what.contains("unknown");
        assert_eq!(
            n.contains("EFI/debian's loader is the first"),
            put,
            "{what}: {n}"
        );
        // (But that vdb2, mounted nowhere, is made empty.)
        let of_entry = |n: &&String| {
            n.contains("WARNING") && !n.starts_with("vdb2: WARNING: its ext4 is made anew")
        };
        assert_eq!(b.notes.iter().find(of_entry), None, "{what}");
        let bt = text(b.stage(Stage::Boot));
        let ubuntus = "\\EFI\\ubuntu\\shimx64.efi".to_string();
        assert_eq!(created(&bt).last() == Some(&ubuntus), put, "{what}: {bt}");
        // Nor that Debian's menu starts this system.
        assert!(
            pairs.len() == 2 || !n.contains("as the source did"),
            "{what}: {n}"
        );
    }
}

/// Debian's root restored (on vdb, mounted at /mnt/debian), and an
/// unrelated data partition mounted nowhere, made empty.  With no grub.cfg
/// of Debian's that says where its menu is, that filesystem only "may" be
/// it: the source's order is kept, Debian's first (review of 4c0d96e9).
/// Where Debian's entry started the source (passed over), a WARNING says
/// what to do, as before; where Ubuntu's did, nothing is said.
#[test]
fn a_may_keeps_the_sources_order() {
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let (own, deb) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\debian\\shimx64.efi");
    for current in ["0007", "0006"] {
        let mut v = debian_on_vdb(&["0007", "0006"], "");
        *at_mut(
            &mut v,
            &["boot", "esps", "0", "contents", "debian_grub_stub"],
        ) = Value::Null;
        add_unmounted(
            &mut v,
            3,
            HALF,
            "ext4",
            "bc000000-0000-4000-8000-0000000000e3",
        );
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        let b = built_on(&v, both, &[]);
        let n = b.notes.join("\n");
        assert!(b.problems.is_empty(), "{current}: {:?}", b.problems);
        assert!(!n.contains("is made first"), "{current}: {n}");
        let warn = notes_of(&b, "WARNING");
        if current == "0007" {
            let why = "its menu or system may have been on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
            assert_eq!(
                warn,
                [format!(
                    "WARNING: {}: {}",
                    first_head("debian", deb, why),
                    own_first_fix("ubuntu")
                )],
                "{n}"
            );
        } else {
            assert!(warn.is_empty(), "{n}");
        }
        let bt = text(b.stage(Stage::Boot));
        assert_eq!(created(&bt), [own, deb], "{current}: {bt}");
    }
}

/// Under any --reformat, not only of GRUB's filesystem, another system's
/// entry isn't said to start this system as it did the source: its menu
/// can be on the filesystem made again.  This system's own loader is.
#[test]
fn a_passed_over_entry_and_a_reformat_elsewhere() {
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let reformat = &["--reformat", "/mnt/debian=xfs"][..];
    let debians = debian_on_vdb(&["0007"], "");
    // Started by the fallback, a copy of Ubuntu's shim.
    let mut own = debian_on_vdb(
        &["0006", "0007"],
        r#", "same_as": "EFI/ubuntu/shimx64.efi""#,
    );
    *at_mut(&mut own, &["boot", "efi", "entries", "6", "file"]) =
        Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
    *at_mut(&mut own, &["boot", "efi", "boot_current"]) = Value::Str("0006".into());
    for (what, v, extra, did) in [
        ("Debian's", &debians, &[][..], true),
        ("Debian's, --reformat", &debians, reformat, false),
        ("its own", &own, &[], true),
        ("its own, --reformat", &own, reformat, true),
    ] {
        let b = built_on(v, both, extra);
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(
            n.contains("; the source's boot order has no entry for EFI/ubuntu, and none is made: "),
            "{what}: {n}"
        );
        assert_eq!(
            n.contains("this system starts as the source did, by its entry for "),
            did,
            "{what}: {n}"
        );
        // (GRUB's own filesystem keeps its type.)
        assert!(!n.contains("--reformat"), "{what}: {n}");
    }
}

/// Not only where an entry is passed over (user, 2026-12-15): Ubuntu
/// started by its own entry from the firmware's menu, Debian's first in
/// `BootOrder` and Debian's root made empty, gets its entry made first,
/// also one outside `BootOrder`; with no entry of its own, a new one for
/// its shim, or for its GRUB where EFI/ubuntu has no shim.  Not where
/// Debian's menu is restored, nor where what the first entry starts isn't
/// known.  With --no-nvram only said.
#[test]
fn own_entry_first_where_anothers_has_nothing_to_start() {
    const OTHER: &str = "bc000000-0000-4000-8000-0000000000d4";
    const ROOT: &str = "bc000000-0000-4000-8000-000000000004";
    let (own, deb, boot) = (
        "\\EFI\\ubuntu\\shimx64.efi",
        "\\EFI\\debian\\shimx64.efi",
        "\\EFI\\BOOT\\BOOTX64.EFI",
    );
    let grub = "\\EFI\\ubuntu\\grubx64.efi";
    let debians = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let why = "its menu was on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
    let new_grub = format!("a new entry for EFI/ubuntu's loader, {grub}, labelled \"ubuntu\"");
    let bootorder = "put it first (efibootmgr --bootorder)";
    // BootCurrent; entry 0006's file; BootOrder; what EFI/debian/grub.cfg
    // searches for; whether EFI/ubuntu has a shim;
    // load's options; the note; the loaders made, in order.
    #[rustfmt::skip]
    let cases: Vec<(&str, &str, &[&str], &str, bool, &[&str], Option<String>, Vec<&str>)> = vec![
        ("0006", own, &["0007", "0006"], OTHER, true, &[], Some(put_first("debian", deb, why, UBUNTUS, None)), vec![deb, own]),
        ("0006", own, &["0007", "0006"], OTHER, true, &["--no-nvram"], Some(put_first("debian", deb, why, UBUNTUS, Some(bootorder))), vec![]),
        // Outside BootOrder: made again, first.
        ("0006", own, &["0007"], OTHER, true, &[], Some(put_first("debian", deb, why, UBUNTUS, None)), vec![deb, own]),
        // No entry of its own: a new one, for GRUB with no shim there.
        ("0007", boot, &["0007", "0006"], OTHER, false, &[], Some(put_first("debian", deb, why, &new_grub, None)), vec![boot, deb, grub]),
        // Debian's menu is on this system's root, restored.
        ("0006", own, &["0007", "0006"], ROOT, true, &[], None, vec![own, deb]),
        // The first one's loader isn't known (the fallback, a copy of
        // nothing, which Ubuntu's 2.06 leaves): the source's order.
        ("0006", own, &["0008", "0007", "0006"], OTHER, true, &[], None, vec![own, deb, boot]),
    ];
    for (current, file, order, stub, shim, extra, want, made) in cases {
        let what = format!("{current} {file} {order:?} {stub} {shim} {extra:?}");
        let mut v = from_debian(file, order, debians);
        let unknown = order.contains(&"0008");
        let fb = if unknown { "" } else { debians };
        let mut files = esp_of(&["debian", "ubuntu"], fb);
        if unknown {
            let mut e = at_mut(&mut v, &["boot", "efi", "entries", "7"]).clone();
            *at_mut(&mut e, &["number"]) = Value::Str("0008".into());
            *at_mut(&mut e, &["file"]) = Value::Str(boot.into());
            match at_mut(&mut v, &["boot", "efi", "entries"]) {
                Value::Arr(a) => a.push(e),
                _ => panic!(),
            }
        }
        if !shim {
            files = files.replace(r#", {"path": "EFI/ubuntu/shimx64.efi"}"#, "");
        }
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
            crate::json::parse(&files).unwrap();
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        add_unmounted(&mut v, 3, HALF, "ext4", OTHER);
        *at_mut(
            &mut v,
            &["boot", "esps", "0", "contents", "debian_grub_stub"],
        ) = stub_of(stub);
        let j = v.compact();
        let j = if unknown {
            j.replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2")
        } else {
            j
        };
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu", "{what}");
        assert_eq!(put_first_notes(&b), Vec::from_iter(want), "{what}");
        assert!(notes_of(&b, "WARNING").is_empty(), "{what}: {:?}", b.notes);
        // Passed over only when started by Debian's entry.
        let over = notes_of(&b, "GRUB is written to");
        assert_eq!(
            over.len(),
            usize::from(current == "0007"),
            "{what}: {over:?}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert_eq!(created(&bt), made, "{what}: {bt}");
        assert!(
            !bt.lines()
                .any(|l| !l.starts_with('#') && l.contains("EFI/debian")),
            "{bt}"
        );
    }
}
