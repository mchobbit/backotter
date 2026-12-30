//! Tests of commands/loaders.rs.

use super::{built_from, built_pairs, corpus_dump, corpus_json, every_step, text, told};
use crate::json::Value;
use crate::load::Stage;
use crate::load::codes::ProblemCode;

/// cmds2-2: Secure Boot on and no shim: the loader on the restored ESP is
/// signed with the owner's own keys (`sbctl sign -s`), and grub-install
/// writes an unsigned one over it, which the firmware won't start.  Load
/// must leave it, sign it again, or refuse (as it does for Gentoo).
#[test]
#[ignore = "cmds2-2: an owner-key-signed loader is replaced by an unsigned one"]
fn an_own_key_signed_loader_is_not_replaced_by_an_unsigned_one() {
    let j = corpus_json("endeavouros-grub");
    assert!(j.contains(r#""secure_boot": null,"#) && j.contains(r#""via_shim": false"#));
    let j = j
        .replace(r#""secure_boot": null,"#, r#""secure_boot": true,"#)
        .replacen(r#""id": "endeavouros""#, r#""id": "arch""#, 1);
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    let overwritten = bt
        .lines()
        .any(|l| l.contains("grub-install ") && l.contains("--target=x86_64-efi"));
    assert!(
        !overwritten
            || bt.contains("sbctl sign")
            || bt.contains("sbsign ")
            || !b.problems.is_empty(),
        "Secure Boot with own keys: an unsigned GRUB is written over the signed one, with no problem\nboot stage:\n{bt}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// Audit rewrite-3: rEFInd reads `PikaOS`'s kernels from its ext4 /boot with
/// the one driver on the ESP, `ext4_x64.efi` (rEFInd has none for XFS at
/// all), so --reformat may not make that filesystem another type, as it may
/// not under GRUB.
#[test]
fn audit_rewrite3_refinds_boot_is_not_reformatted() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    assert!(j.contains("EFI/refind/drivers_x64/ext4_x64.efi"));
    assert!(!j.contains("btrfs_x64.efi") && !j.contains("xfs_x64.efi"));
    let v = crate::json::parse(&j).unwrap();
    // Control: the plan without --reformat has no problem.
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);

    let mut accepted = Vec::new();
    for to in ["xfs", "btrfs"] {
        // As load does it (load/mod.rs): the layout edited, then planned.
        let r = crate::load::reformat::work_out(&v, &[("/boot".into(), to.into())]);
        let edited = crate::load::reformat::apply(v.clone(), &r).compact();
        let b = built_from(&edited, &["--reformat", &format!("/boot={to}")]);
        if b.problems.is_empty() {
            let mkfs: Vec<String> = text(b.stage(Stage::Format))
                .lines()
                .filter(|l| l.starts_with("mkfs") && l.ends_with("/dev/vdb2"))
                .map(str::to_string)
                .collect();
            accepted.push(format!("/boot={to}: no problem; {mkfs:?}"));
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted, though rEFInd on the restored ESP can't read them:\n{}",
        accepted.join("\n")
    );
}

/// rEFInd and --reformat (audit rewrite-3): a type it has a driver for on
/// the ESP is let through; a filesystem it doesn't read the kernels from
/// isn't its business; with no ESP inventory, or no driver for the old type
/// either, a note says what to check, rather than a refusal.
#[test]
fn refind_reformats_with_a_driver_or_a_note() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    let work = |v: &Value, mount: &str, to: &str| {
        crate::load::reformat::work_out(v, &[(mount.into(), to.into())])
    };
    let refind_refused = |r: &crate::load::reformat::Reformat| {
        r.problems.iter().any(|p| {
            p.fields
                .iter()
                .any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads"))
        })
    };
    let said = |r: &crate::load::reformat::Reformat| {
        r.notes
            .iter()
            .map(|n| n.text.clone())
            .filter(|t| t.contains("rEFInd"))
            .collect::<Vec<_>>()
    };
    // As dumped: xfs and btrfs refused, by the ext4 driver alone.
    for to in ["xfs", "btrfs"] {
        let r = work(&v, "/boot", to);
        assert!(refind_refused(&r), "/boot={to}: {:?}", r.problems);
        assert!(r.changes.is_empty());
    }
    // / is XFS, and rEFInd reads the kernels from /boot: / isn't its.
    let r = work(&v, "/", "ext4");
    assert!(
        !refind_refused(&r) && said(&r).is_empty(),
        "{:?} {:?}",
        r.problems,
        r.notes
    );
    // A btrfs driver on the ESP (EFI/refind/drivers_x64/btrfs_x64.efi):
    // /boot=btrfs goes; xfs still doesn't.
    let with_btrfs = crate::json::parse(&j.replace(
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi"}, {"path": "EFI/refind/drivers_x64/btrfs_x64.efi""#,
    ))
    .unwrap();
    let r = work(&with_btrfs, "/boot", "btrfs");
    assert!(
        !refind_refused(&r) && r.changes.len() == 1,
        "{:?}",
        r.problems
    );
    assert!(refind_refused(&work(&with_btrfs, "/boot", "xfs")));
    // No inventory of the ESP: a note, not a refusal.
    let mut bare = v.clone();
    for e in bare
        .at_mut(&["boot", "esps"])
        .and_then(Value::as_array_mut)
        .unwrap()
    {
        if let Value::Obj(o) = e {
            o.retain(|(k, _)| k != "contents");
        }
    }
    let r = work(&bare, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r)
            .iter()
            .any(|t| t.contains("doesn't list the ESP's files")),
        "{:?}",
        r.notes
    );
    // Kernels on the ESP too (a hook's copies): rEFInd may boot those; a note.
    let esp_kernel = crate::json::parse(&j.replace(
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi"}, {"path": "EFI/pika/vmlinuz-6.19""#,
    ))
    .unwrap();
    let r = work(&esp_kernel, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r)
            .iter()
            .any(|t| t.contains("the ESP holds kernels of its own")),
        "{:?}",
        r.notes
    );
    // No driver for ext4 either: rEFInd reads it some other way; a note.
    let no_driver = crate::json::parse(&j.replace("ext4_x64.efi", "hfs_x64.efi")).unwrap();
    let r = work(&no_driver, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r)
            .iter()
            .any(|t| t.contains("the ESP has no ext4 driver and no xfs driver")),
        "{:?}",
        r.notes
    );
}

/// rEFInd, --reformat and an ESP list cut short (audit list A item 13):
/// with no FROM or TO driver listed and no kernel on the ESP, a drivers
/// directory the dump didn't list whole (`truncated_drivers`), or an old
/// dump's list of 500 files or more with no `truncated` key, refuses
/// (`refind_reads`); a list cut elsewhere, a TO driver listed, or kernels
/// on the ESP decide as before.
#[test]
fn refind_reformat_refuses_when_a_drivers_directory_was_cut() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    // No driver for ext4 listed: as an old dump of the D2b shape (a big
    // theme ahead of EFI/BOOT/drivers_x64) left it.
    let blind = j.replace("ext4_x64.efi", "hfs_x64.efi");
    let work =
        |v: &Value, to: &str| crate::load::reformat::work_out(v, &[("/boot".into(), to.into())]);
    let refusal = |r: &crate::load::reformat::Reformat| {
        r.problems
            .iter()
            .find(|p| {
                p.fields
                    .iter()
                    .any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads"))
            })
            .map(|p| (p.code, p.text.clone()))
    };
    // CONTENTS's keys set to EXTRA's, and its files to N filler ones more.
    let with = |base: &str, extra: &[(&str, &str)], n: usize| {
        let mut v = crate::json::parse(base).unwrap();
        let c = v.at_mut(&["boot", "esps", "0", "contents"]).unwrap();
        if let Value::Obj(o) = c {
            for (k, x) in extra {
                o.retain(|(key, _)| key != k);
                o.push(((*k).to_string(), crate::json::parse(x).unwrap()));
            }
        }
        let files = c.at_mut(&["files"]).and_then(Value::as_array_mut).unwrap();
        for i in 0..n {
            files.push(
                crate::json::parse(&format!(
                    r#"{{"path": "EFI/BOOT/themes/big/icons/os_{i}.png", "size": 1}}"#
                ))
                .unwrap(),
            );
        }
        v
    };
    let listed = crate::json::parse(&blind)
        .unwrap()
        .at(&["boot", "esps", "0", "contents", "files"])
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    assert!(listed < 500);
    let cut = r#"["EFI/refind/drivers_x64"]"#;

    // A new dump that cut EFI/refind/drivers_x64: refused, by name.
    for to in ["xfs", "btrfs"] {
        let v = with(
            &blind,
            &[("truncated", "true"), ("truncated_drivers", cut)],
            0,
        );
        let r = work(&v, to);
        let (code, text) =
            refusal(&r).unwrap_or_else(|| panic!("{to}: {:?} {:?}", r.problems, r.notes));
        assert_eq!(code, ProblemCode::ReformatRefused);
        assert!(
            text.contains("leaves out files of EFI/refind/drivers_x64")
                && text.contains("restore without this --reformat"),
            "{text}"
        );
        assert!(r.changes.is_empty());
    }
    // An old dump (no `truncated` key) of 500 files or more: refused,
    // dump again; of fewer: the note as before.
    let r = work(&with(&blind, &[], 500 - listed), "xfs");
    let (_, text) = refusal(&r).unwrap_or_else(|| panic!("{:?}", r.notes));
    assert!(
        text.contains("stops at 500 files") && text.contains("dump the source again"),
        "{text}"
    );
    let r = work(&with(&blind, &[], 499 - listed), "xfs");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert!(r.notes.iter().any(|n| {
        n.text
            .contains("the ESP has no ext4 driver and no xfs driver")
    }));
    // Flagged truncated without the directories: as an old dump.
    let r = work(&with(&blind, &[("truncated", "true")], 0), "xfs");
    assert!(refusal(&r).is_some_and(|(_, t)| t.contains("stops at 500 files")));
    // Cut, but no drivers directory among it, or not cut at all (500
    // files and `truncated` false): the note as before.
    for extra in [
        &[("truncated", "true"), ("truncated_drivers", "[]")][..],
        &[("truncated", "false")][..],
    ] {
        let r = work(&with(&blind, extra, 500 - listed), "xfs");
        assert!(refusal(&r).is_none(), "{extra:?}: {:?}", r.problems);
        assert!(r.notes.iter().any(|n| {
            n.text
                .contains("the ESP has no ext4 driver and no xfs driver")
        }));
    }
    // A TO driver listed: let through, cut or not.
    let btrfs = blind.replace(
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi"}, {"path": "EFI/BOOT/drivers_x64/btrfs_x64.efi""#,
    );
    let r = work(
        &with(
            &btrfs,
            &[("truncated", "true"), ("truncated_drivers", cut)],
            0,
        ),
        "btrfs",
    );
    assert!(
        refusal(&r).is_none() && r.changes.len() == 1,
        "{:?}",
        r.problems
    );
    // Kernels on the ESP: rEFInd may boot those; the note as before.
    let kernel = blind.replace(
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi"}, {"path": "EFI/pika/vmlinuz-6.19""#,
    );
    let r = work(
        &with(
            &kernel,
            &[("truncated", "true"), ("truncated_drivers", cut)],
            0,
        ),
        "xfs",
    );
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert!(
        r.notes
            .iter()
            .any(|n| n.text.contains("the ESP holds kernels of its own"))
    );
    // The FROM driver listed: the refusal it always was.
    let v = with(&j, &[("truncated", "true"), ("truncated_drivers", cut)], 0);
    let (_, text) = refusal(&work(&v, "xfs")).unwrap();
    assert!(text.contains("with the ESP's ext4 driver"), "{text}");
}

/// The dump of a D2b ESP (list A item 13: a 900-icon theme in EFI/BOOT
/// named to sort ahead of its drivers_x64, ext4 drivers in both rEFInd
/// copies) put in pikaos4's dump: the drivers are listed, so --reformat
/// /boot=xfs is refused for the ext4 driver; without them on the ESP
/// at all the note stays.
#[test]
fn refind_reformat_of_a_large_theme_esp_dump() {
    use crate::testutil::Tree;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    for drivers in [true, false] {
        let t = Tree::new("refind-d2b");
        for d in ["/esp/EFI/BOOT", "/esp/EFI/refind"] {
            t.file(&format!("{d}/refind.conf"), "timeout 5\n");
            if drivers {
                t.file(&format!("{d}/drivers_x64/ext4_x64.efi"), vec![4u8; 40]);
            }
        }
        t.file("/esp/EFI/BOOT/BOOTX64.EFI", vec![1u8; 30])
            .file("/esp/EFI/refind/refind_x64.efi", vec![1u8; 30]);
        for i in 0..900 {
            t.file(&format!("/esp/EFI/BOOT/0big/icons/os_{i:04}.png"), "i");
        }
        let s = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
        let inv = crate::boot::esp_inventory(&s, "/esp");
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(true));
        let mut v = crate::json::parse(&j).unwrap();
        *v.at_mut(&["boot", "esps", "0", "contents"]).unwrap() = inv;
        let r = crate::load::reformat::work_out(&v, &[("/boot".into(), "xfs".into())]);
        let refused = r.problems.iter().any(|p| {
            p.fields
                .iter()
                .any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads"))
        });
        assert_eq!(refused, drivers, "{:?} {:?}", r.problems, r.notes);
        if !drivers {
            assert!(r.notes.iter().any(|n| {
                n.text
                    .contains("the ESP has no ext4 driver and no xfs driver")
            }));
        }
    }
}

/// r2fields-1: the default saved in systemd-boot's menu (`bootctl
/// set-default`: LoaderEntryDefault, in NVRAM alone) is written again by the
/// generic systemd-boot arm, or load says it isn't.
#[test]
#[ignore = "r2fields-1: systemd-boot's saved default is lost unsaid"]
fn audit_r2fields1_systemd_boots_saved_default_is_not_lost_silently() {
    let mut v = corpus_dump("endeavouros");
    v.at_mut(&["boot", "efi", "loader_interface"])
        .unwrap()
        .put("loader_entry_default", "arch-lts.conf");
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The generic systemd-boot arm.
    let boot = text(b.stage(Stage::Boot));
    assert!(boot.contains("bootctl install --no-variables\n"), "{boot}");
    let names = |m: &str| m.contains("arch-lts.conf") || m.contains("LoaderEntryDefault");
    assert!(
        names(&every_step(&b)) || told(&b, names),
        "the saved default arch-lts.conf is neither set nor spoken of: notes {:?}\n{boot}",
        b.notes
    );
}
