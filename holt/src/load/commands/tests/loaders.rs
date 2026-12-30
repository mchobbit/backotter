//! Tests of commands/loaders.rs, and of --reformat under rEFInd.

use super::{
    at_mut, boot_text, built_from, built_on, corpus, corpus_json, every_step, json, renamed_all,
    set, swapped, text, told, unset,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::codes::ProblemCode;
use crate::load::reformat::{Reformat, apply, work_out};
use crate::testutil::Tree;

/// cmds2-2: Secure Boot on and no shim: the loader on the restored ESP is
/// signed with the owner's own keys (`sbctl sign -s`), and grub-install
/// writes an unsigned one over it, which the firmware won't start.  Load
/// must leave it, sign it again, or refuse (as it does for Gentoo).
#[test]
#[ignore = "cmds2-2: an owner-key-signed loader is replaced by an unsigned one"]
fn an_own_key_signed_loader_is_not_replaced_by_an_unsigned_one() {
    // autorewritten
    let dump = corpus_json("endeavouros-grub");
    assert_has!(dump, r#""via_shim": false"#);
    let mut v = json(&dump);
    assert_eq!(*at_mut(&mut v, "boot.efi.secure_boot"), Value::Null);
    set(&mut v, "boot.efi.secure_boot", true);
    set(&mut v, "os.id", "arch");
    let b = built_from(&v, &[]);
    let boot = boot_text(&b);
    let mut lines = boot.lines();
    let overwritten =
        lines.any(|l| l.contains("grub-install ") && l.contains("--target=x86_64-efi"));
    let signed = boot.contains("sbctl sign") || boot.contains("sbsign ");
    assert!(
        !overwritten || signed || !b.problems.is_empty(),
        "Secure Boot with own keys: an unsigned GRUB is written over the signed one, with no problem\nboot stage:\n{boot}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// r2fields-1: the default saved in systemd-boot's menu (`bootctl
/// set-default`: `LoaderEntryDefault`, in NVRAM alone) is written again by the
/// generic systemd-boot arm, or load says it isn't.
#[test]
#[ignore = "r2fields-1: systemd-boot's saved default is lost unsaid"]
fn audit_r2fields1_systemd_boots_saved_default_is_not_lost_silently() {
    // autorewritten
    let mut v = corpus("endeavouros");
    let saved = "boot.efi.loader_interface.loader_entry_default";
    set(&mut v, saved, "arch-lts.conf");
    let b = built_on(&v, &[("vda", "sdq")], &[]);
    assert_empty!(b.problems);
    // The generic systemd-boot arm.
    let boot = boot_text(&b);
    assert_has!(boot, "bootctl install --no-variables\n");
    let names = |m: &str| m.contains("arch-lts.conf") || m.contains("LoaderEntryDefault");
    assert!(
        names(&every_step(&b)) || told(&b, names),
        "the saved default arch-lts.conf is neither set nor spoken of: notes {:?}\n{boot}",
        b.notes
    );
}

// Audit rewrite-3: rEFInd reads the kernels from /boot with the drivers on the
// ESP, so --reformat may not make /boot a type that it can't read, as it may
// not under GRUB.  PikaOS: /boot is ext4, / XFS, and the ESP has the one
// driver ext4_x64.efi (rEFInd has none for XFS at all).

const PIKAS_DRIVER: &str = "EFI/refind/drivers_x64/ext4_x64.efi";
const ESP_FILES: &str = "boot.esps.0.contents.files";

fn pikaos() -> Value {
    corpus("pikaos4")
}

/// `PikaOS` with a driver on the ESP that isn't ext4's: rEFInd reads /boot some
/// other way, or an old dump of the D2b shape (a big theme ahead of
/// `EFI/BOOT/drivers_x64`) left it out.
fn pikaos_without_ext4s() -> Value {
    let dump = corpus_json("pikaos4");
    json(&renamed_all(&dump, &[("ext4_x64.efi", "hfs_x64.efi")]))
}

/// V with PATH on its ESP too.
fn with_file(mut v: Value, path: &str) -> Value {
    let file = json(&format!(r#"{{"path": "{path}"}}"#));
    let files = at_mut(&mut v, ESP_FILES).as_array_mut();
    files.unwrap().push(file);
    v
}

/// `--reformat MOUNT=TO` of V.
fn reformat(v: &Value, mount: &str, to: &str) -> Reformat {
    work_out(v, &[(mount.into(), to.into())])
}

/// The refusal for rEFInd's sake: its code and its text.
fn refusal(r: &Reformat) -> Option<(ProblemCode, &str)> {
    let refind_reads =
        |(key, value): &(String, Value)| key == "reason" && value.as_str() == Some("refind_reads");
    let mut problems = r.problems.iter();
    let p = problems.find(|p| p.fields.iter().any(refind_reads))?;
    Some((p.code, &p.text))
}

/// The refusal's text; nothing is changed.
#[track_caller]
fn refused<'a>(r: &'a Reformat, case: &str) -> &'a str {
    let refusal = refusal(r);
    let (code, text) = refusal.unwrap_or_else(|| panic!("{case}: {:?} {:?}", r.problems, r.notes));
    assert_eq!(code, ProblemCode::ReformatRefused, "{case}");
    assert_empty!(r.changes, "{case}");
    text
}

/// R isn't refused, and a note on rEFInd says SAYS.
#[track_caller]
fn assert_noted(r: &Reformat, says: &str, case: &str) {
    assert!(refusal(r).is_none(), "{case}: {:?}", r.problems);
    let mut notes = r.notes.iter();
    let noted = notes.any(|n| n.text.contains("rEFInd") && n.text.contains(says));
    assert!(noted, "{case}: {:?}", r.notes);
}

const NO_DRIVER: &str = "the ESP has no ext4 driver and no xfs driver";

#[test]
fn audit_rewrite3_refinds_boot_is_not_reformatted() {
    // autorewritten
    let v = pikaos();
    let dump = v.compact();
    assert_has!(dump, PIKAS_DRIVER);
    assert_lacks!(dump, "btrfs_x64.efi");
    assert_lacks!(dump, "xfs_x64.efi");
    assert_empty!(built_from(&v, &[]).problems);
    for to in ["xfs", "btrfs"] {
        let r = reformat(&v, "/boot", to);
        assert_has!(refused(&r, to), "with the ESP's ext4 driver");
        // As load does it (load/mod.rs): the layout edited, then planned.
        let b = built_from(
            &apply(v.clone(), &r),
            &["--reformat", &format!("/boot={to}")],
        );
        assert!(
            !b.problems.is_empty(),
            "{to}: {}",
            text(b.stage(Stage::Format))
        );
    }
}

/// rEFInd reads the kernels from /boot.
#[test]
fn a_reformatted_root_is_not_refinds_business() {
    let r = reformat(&pikaos(), "/", "ext4");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    let refinds = r.notes.iter().filter(|n| n.text.contains("rEFInd"));
    assert_eq!(refinds.count(), 0, "{:?}", r.notes);
}

#[test]
fn a_type_that_refind_has_a_driver_for_is_let_through() {
    let v = with_file(pikaos(), "EFI/refind/drivers_x64/btrfs_x64.efi");
    let r = reformat(&v, "/boot", "btrfs");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert_eq!(r.changes.len(), 1);
    refused(&reformat(&v, "/boot", "xfs"), "xfs");
}

/// Where it isn't known that rEFInd reads /boot by a driver, a note says what
/// to check, rather than a refusal.
#[test]
fn refinds_way_to_read_boot_may_not_be_known() {
    // autorewritten
    let mut unlisted = pikaos();
    for esp in at_mut(&mut unlisted, "boot.esps").as_array_mut().unwrap() {
        unset(esp, "contents");
    }
    // A hook's copies: rEFInd may boot those.
    let own_kernels = with_file(pikaos(), "EFI/pika/vmlinuz-6.19");
    for (v, says) in [
        (unlisted, "doesn't list the ESP's files"),
        (own_kernels, "the ESP holds kernels of its own"),
        (pikaos_without_ext4s(), NO_DRIVER),
    ] {
        assert_noted(&reformat(&v, "/boot", "xfs"), says, says);
    }
}

// An ESP list cut short (audit list A item 13), with no driver for the old or
// the new type in what there is of it.

/// V with contents.truncated TRUNCATED and, if DRIVERS isn't "",
/// `truncated_drivers` DRIVERS (JSON), and enough icons for N files.
fn cut(mut v: Value, truncated: &str, drivers: &str, n: usize) -> Value {
    // autorewritten
    if !truncated.is_empty() {
        set(&mut v, "boot.esps.0.contents.truncated", json(truncated));
    }
    if !drivers.is_empty() {
        let path = "boot.esps.0.contents.truncated_drivers";
        set(&mut v, path, json(drivers));
    }
    let files = at_mut(&mut v, ESP_FILES).as_array_mut().unwrap();
    for i in files.len()..n {
        let icon = format!(r#"{{"path": "EFI/BOOT/themes/big/icons/os_{i}.png", "size": 1}}"#);
        files.push(json(&icon));
    }
    v
}

/// `PikaOS`'s drivers directory among what the dump left out.
fn drivers_cut(v: Value) -> Value {
    cut(v, "true", r#"["EFI/refind/drivers_x64"]"#, 0)
}

#[test]
fn a_drivers_directory_cut_short_refuses_by_name() {
    for to in ["xfs", "btrfs"] {
        let r = reformat(&drivers_cut(pikaos_without_ext4s()), "/boot", to);
        let text = refused(&r, to);
        assert_has!(text, "leaves out files of EFI/refind/drivers_x64", "{to}");
        assert_has!(text, "restore without this --reformat", "{to}");
    }
}

/// An old dump (no `truncated` key) of 500 files or more, or one that says it
/// is cut but not where, refuses: dump again.  Of fewer files, a note.
#[test]
fn an_old_dumps_list_of_500_files_may_be_cut_short() {
    // autorewritten
    let v = pikaos_without_ext4s;
    assert_lacks!(v().compact(), r#""truncated""#);
    for v in [cut(v(), "", "", 500), cut(v(), "true", "", 0)] {
        let r = reformat(&v, "/boot", "xfs");
        let text = refused(&r, "old");
        assert_has!(text, "stops at 500 files");
        assert_has!(text, "dump the source again");
    }
    let r = reformat(&cut(v(), "", "", 499), "/boot", "xfs");
    assert_noted(&r, NO_DRIVER, "499 files");
}

#[test]
fn a_list_cut_elsewhere_or_whole_decides_as_it_stands() {
    for (truncated, drivers) in [("true", "[]"), ("false", "")] {
        let v = cut(pikaos_without_ext4s(), truncated, drivers, 500);
        let r = reformat(&v, "/boot", "xfs");
        assert_noted(&r, NO_DRIVER, truncated);
    }
}

/// A driver for the new type, a kernel on the ESP, or the old type's driver
/// decide as with a whole list.
#[test]
fn what_a_cut_list_has_decides() {
    // autorewritten
    let blind = pikaos_without_ext4s;
    let v = with_file(blind(), "EFI/BOOT/drivers_x64/btrfs_x64.efi");
    let r = reformat(&drivers_cut(v), "/boot", "btrfs");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert_eq!(r.changes.len(), 1);

    let v = with_file(blind(), "EFI/pika/vmlinuz-6.19");
    let r = reformat(&drivers_cut(v), "/boot", "xfs");
    assert_noted(&r, "the ESP holds kernels of its own", "kernel");

    let r = reformat(&drivers_cut(pikaos()), "/boot", "xfs");
    assert_has!(refused(&r, "ext4's"), "with the ESP's ext4 driver");
}

/// The dump of a D2b ESP (list A item 13: a 900-icon theme in EFI/BOOT
/// named to sort ahead of its `drivers_x64`, ext4 drivers in both rEFInd
/// copies): the drivers are listed all the same, so --reformat /boot=xfs is
/// refused; without them on the ESP at all the note stays.
#[test]
fn a_large_themes_esp_dump_lists_its_drivers() {
    // autorewritten
    for drivers in [true, false] {
        let t = Tree::new("refind-d2b");
        for dir in ["/esp/EFI/BOOT", "/esp/EFI/refind"] {
            t.file(&format!("{dir}/refind.conf"), "timeout 5\n");
            if drivers {
                t.file(&format!("{dir}/drivers_x64/ext4_x64.efi"), vec![4u8; 40]);
            }
        }
        t.file("/esp/EFI/BOOT/BOOTX64.EFI", vec![1u8; 30])
            .file("/esp/EFI/refind/refind_x64.efi", vec![1u8; 30]);
        for i in 0..900 {
            t.file(&format!("/esp/EFI/BOOT/0big/icons/os_{i:04}.png"), "i");
        }
        let runner = Box::new(crate::sys::FakeRunner::default());
        let sys = crate::sys::Sys::new(t.root(), runner, false);
        let inventory = crate::boot::esp_inventory(&sys, "/esp");
        let truncated = inventory.get("truncated").and_then(Value::as_bool);
        assert_eq!(truncated, Some(true));

        let mut v = pikaos();
        set(&mut v, "boot.esps.0.contents", inventory);
        let r = reformat(&v, "/boot", "xfs");
        if drivers {
            refused(&r, "drivers");
        } else {
            assert_noted(&r, NO_DRIVER, "no drivers");
        }
    }
}

// Guix's own grub.cfg and generations name the root (docs/design/guix.md): one
// that the layout doesn't make would leave GRUB or the initrd without it.

/// The problems of the plan of GUEST, a Guix, with the text at PATH in its
/// boot.store made NAMED.
fn guix_problems(guest: &str, path: &str, named: &str) -> Vec<String> {
    let mut v = corpus(guest);
    assert_empty!(built_from(&v, &[]).problems, "{guest}");
    let path = format!("boot.store.{path}");
    at_mut(&mut v, &path);
    set(&mut v, &path, named);
    built_from(&v, &[]).problems
}

#[test]
fn a_guix_that_names_a_root_the_layout_doesnt_make_is_refused() {
    // autorewritten
    let cfg = "/boot/grub/grub.cfg";
    let grub_cant = "which no file system in the layout has; the restored GRUB couldn't find it";
    let no_root = "which no file system in the layout has as its UUID or label;";
    let initrd_cant = "initrd couldn't find its root";
    let device_cant = format!("which no file system in the layout has; its {initrd_cant}");
    for (guest, path, named, refused) in [
        (
            "guix15",
            "grub_cfg.searches.0.value",
            "dead",
            format!("{cfg} searches --fs-uuid dead, {grub_cant}"),
        ),
        (
            "guix15-bios",
            "grub_cfg.searches.0.value",
            "dead",
            format!("{cfg} searches --label dead, {grub_cant}"),
        ),
        (
            "guix15",
            "grub_cfg.roots.0",
            "dead",
            format!("{cfg} boots with root dead, {no_root} the restored {initrd_cant}"),
        ),
        (
            "guix15",
            "generations.0.kernel_arguments.0",
            "root=dead",
            format!("generation 1 boots with root dead, {no_root} its {initrd_cant}"),
        ),
        (
            "guix15",
            "generations.0.root_device.value",
            "dead",
            format!("generation 1's root device is UUID dead, {device_cant}"),
        ),
        (
            "guix15-bios",
            "generations.0.root_device.value",
            "dead",
            format!("generation 1's root device is the label dead, {device_cant}"),
        ),
    ] {
        let problems = guix_problems(guest, path, named);
        assert_eq!(
            problems,
            [format!("Guix System: {refused}")],
            "{guest} {path}"
        );
    }
}

/// GRUB's `search --file`, a /dev path, and a UUID in capitals.
#[test]
fn a_guix_that_names_its_root_another_way_is_fine() {
    // autorewritten
    let uuid = "BC000000-0000-4000-8000-000000000006";
    for (guest, path, named) in [
        ("guix15-luks", "grub_cfg.searches.0.value", "/anything"),
        ("guix15", "grub_cfg.searches.0.value", uuid),
        ("guix15", "grub_cfg.roots.0", uuid),
        ("guix15", "grub_cfg.roots.0", "/dev/vda2"),
        ("guix15", "generations.0.root_device.value", uuid),
        (
            "guix15",
            "generations.0.kernel_arguments.0",
            "root=/dev/vda2",
        ),
    ] {
        assert_empty!(guix_problems(guest, path, named), "{guest} {path} {named}");
    }
}

// Solus: clr-boot-manager's ESP, mounted at /boot.

#[test]
fn a_solus_without_its_esp_is_refused() {
    // autorewritten
    let solus = corpus_json("solus49");
    let elsewhere = swapped(
        &solus,
        r#""mounted_at": "/boot""#,
        r#""mounted_at": "/efi""#,
    );
    // Neither on the ESP nor in its boot entry.
    let without_shim = renamed_all(&solus, &[("bootloaderx64.efi", "other.efi")]);
    for (dump, refused) in [
        (
            elsewhere,
            "Solus: no ESP was mounted at /boot when the dump was made, so the restore has nowhere to put the kernels and the loader",
        ),
        (
            without_shim,
            "Solus: no ESP in the dump holds clr-boot-manager's shim, EFI/com.solus-project/bootloaderx64.efi, so there's nothing to boot",
        ),
    ] {
        assert_one_is!(built_from(&dump, &[]).problems, refused);
    }
}
