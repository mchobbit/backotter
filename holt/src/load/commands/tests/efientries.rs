//! Tests of commands/efientries.rs.

use super::{built_from, built_on, built_pairs, corpus_dump, text, told};
use crate::json::Value;
use crate::load::commands::build;
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{Stage, shell_quote};

/// A healed restore (bko-stick-restore: a new disk in place of the one the
/// backup's machine had lost, the layout whole; Q41 ubuntu26-raid drop0):
/// the source's boot entry named the lost disk's ESP, by a PARTUUID no
/// disk of the layout has (its device null), and the ESP fstab mounts at
/// /boot/efi in its place, by a line the stick's healer marked
/// (`added_by_heal`), has no entry of its own.  The entry is made on that
/// ESP when grub-install writes its loader there (EFI/ubuntu's shim or
/// GRUB), first in the boot order as on a whole restore; of one PARTUUID
/// only, the first such entry's in the boot order.  Never without the
/// marker (a whole restore's device-null entries are as ever), never a
/// fallback, Windows's or another system's loader, nor on a degraded
/// build, nor beside an entry the source has for that ESP already.
#[test]
fn healed_restore_makes_the_lost_esps_entries_on_its_stand_in() {
    use crate::json::Value;
    let raid = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-raid/src.json"
    ))
    .unwrap();
    let boot = |v: &Value| -> String {
        let l = Layout::from_json(v.clone()).unwrap();
        let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: ["vda", "vdb", "vdc", "vdd"]
                .iter()
                .zip(["sda", "sdb", "sdc", "sdd"])
                .map(|(a, b)| ((*a).to_string(), b.to_string()))
                .collect(),
            ..Mapping::default()
        };
        let b = build(&l, &o, &m);
        format!("{}{}", text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let entry_index = |v: &Value, n: &str| -> usize {
        v.at(&["boot", "efi", "entries"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .position(|e| e.get("number").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    let boot_efi = |v: &mut Value, k: &str, x: Value| {
        for e in v
            .at_mut(&["storage", "fstab"])
            .unwrap()
            .as_array_mut()
            .unwrap()
        {
            if e.get("file").and_then(Value::as_str) == Some("/boot/efi") {
                e.put(k, x.clone());
            }
        }
    };
    // Entry NUMBER (a copy of 0009) for FILE on the ESP UUID, device null,
    // labelled DESC, put first in the boot order when FIRST, else last.
    let add = |v: &mut Value, number: &str, desc: &str, file: &str, uuid: &str, first: bool| {
        let i = entry_index(v, "0009");
        let entries = v
            .at_mut(&["boot", "efi", "entries"])
            .unwrap()
            .as_array_mut()
            .unwrap();
        let mut e = entries[i].clone();
        e.put("number", number);
        e.put("description", desc);
        e.put("file", file);
        let p = e.at_mut(&["partition"]).unwrap();
        p.put("device", Value::Null);
        p.put("uuid", uuid);
        entries.push(e);
        let order = v
            .at_mut(&["boot", "efi", "boot_order"])
            .unwrap()
            .as_array_mut()
            .unwrap();
        if first {
            order.insert(0, Value::Str(number.into()));
        } else {
            order.push(Value::Str(number.into()));
        }
    };
    // The healed layout: vda (the added disk) has a new ESP, with a new
    // PARTUUID, which fstab's /boot/efi resolves to by the healer's marked
    // line; the source's Ubuntu entry, 0009, names the lost one's, bc...02,
    // its device null; the dump lists nothing on the new one.
    let healed = |file: &str, marked: bool| -> Value {
        let mut v = crate::json::parse(&raid).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions", "0"])
            .unwrap()
            .put("uuid", "bc000000-0000-4000-8000-0000000000aa");
        let i = entry_index(&v, "0009").to_string();
        let e = v.at_mut(&["boot", "efi", "entries", &i]).unwrap();
        e.put("file", file);
        e.at_mut(&["partition"]).unwrap().put("device", Value::Null);
        v.at_mut(&["boot", "esps", "0"])
            .unwrap()
            .put("device", "vdz1");
        if marked {
            boot_efi(&mut v, "added_by_heal", Value::Bool(true));
        }
        v
    };
    let create = |label: &str, file: &str| {
        format!(
            "efibootmgr --quiet --create --disk /dev/sda --part 1 --label {} --loader {}\n",
            shell_quote(label),
            shell_quote(file)
        )
    };
    let creates = |b: &str| b.matches("efibootmgr --quiet --create").count();
    let shim = "\\EFI\\ubuntu\\shimx64.efi";
    let lost = "bc000000-0000-4000-8000-000000000002";

    // A whole restore: as it was.
    let whole = boot(&crate::json::parse(&raid).unwrap());
    assert!(
        whole.contains(&create("Ubuntu", shim)) && creates(&whole) == 1,
        "{whole}"
    );
    assert!(
        !whole.contains("which no disk of the backup has"),
        "{whole}"
    );

    // Healed: grub-install writes EFI/ubuntu's shim and GRUB to /boot/efi
    // (vda1), so the entry is made there, as the whole restore's, and it
    // is the last made (the first in the boot order).
    let b = boot(&healed(shim, true));
    assert!(
        b.contains(&format!(" efi-dedupe /dev/sda 1 {}\n", shell_quote(shim))),
        "{b}"
    );
    let last = b.rfind("efibootmgr --quiet --create").unwrap();
    assert!(b[last..].starts_with(&create("Ubuntu", shim)), "{b}");
    assert_eq!(creates(&b), 1, "{b}");
    assert!(
        b.contains(&format!("UEFI entry \"Ubuntu\" ({shim}) names the ESP {lost}, which no disk of the backup has: made on vda1, the ESP the stick's heal put on the disk it added (fstab's /boot/efi)")),
        "{b}"
    );
    // GRUB itself, grub-install's too.
    let grub = "\\EFI\\ubuntu\\grubx64.efi";
    assert!(boot(&healed(grub, true)).contains(&create("Ubuntu", grub)));

    // Without the healer's marker (a whole restore whose /boot/efi ESP has
    // no entry of its own, its source's device-null entries naming other
    // disks): nothing made, as ever.
    let b = boot(&healed(shim, false));
    assert_eq!(creates(&b), 0, "{b}");
    assert!(!b.contains("which no disk of the backup has"), "{b}");

    // Not a loader grub-install doesn't write there: the fallback
    // ("UEFI OS"), Windows's, another system's (its shim too), one below
    // EFI/ubuntu's own directory, even where the dump would list it.
    for f in [
        "\\EFI\\BOOT\\BOOTX64.EFI",
        "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        "\\EFI\\debian\\shimx64.efi",
        "\\EFI\\debian\\grubx64.efi",
        "\\EFI\\ubuntu\\x\\grubx64.efi",
        "\\EFI\\ubuntu\\x\\shimx64.efi",
    ] {
        let b = boot(&healed(f, true));
        assert_eq!(creates(&b), 0, "{f}: {b}");
    }
    // Such stale device-null entries beside the lost ESP's: only its.
    let mut v = healed(shim, true);
    add(
        &mut v,
        "000A",
        "UEFI OS",
        "\\EFI\\BOOT\\BOOTX64.EFI",
        "bc000000-0000-4000-8000-0000000000c1",
        true,
    );
    add(
        &mut v,
        "000B",
        "Windows Boot Manager",
        "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        lost,
        false,
    );
    add(
        &mut v,
        "000C",
        "debian",
        "\\EFI\\debian\\shimx64.efi",
        lost,
        false,
    );
    let b = boot(&v);
    assert_eq!(creates(&b), 1, "{b}");
    assert!(b.contains(&create("Ubuntu", shim)), "{b}");

    // One PARTUUID only: an older install's entry for the same loader on
    // another ESP no disk has (later in the boot order) isn't made, and is
    // said; the lost ESP's own entries are.
    let mut v = healed(shim, true);
    add(
        &mut v,
        "000D",
        "elementary OS 8",
        shim,
        "bc000000-0000-4000-8000-0000000000d1",
        false,
    );
    add(&mut v, "000E", "Ubuntu (grub)", grub, lost, false);
    let b = boot(&v);
    assert_eq!(creates(&b), 2, "{b}");
    assert!(
        b.contains(&create("Ubuntu", shim)) && b.contains(&create("Ubuntu (grub)", grub)),
        "{b}"
    );
    assert!(!b.contains("--label 'elementary OS 8'"), "{b}");
    assert!(
        b.contains("UEFI entry \"elementary OS 8\" (\\EFI\\ubuntu\\shimx64.efi) names the ESP bc000000-0000-4000-8000-0000000000d1, which no disk of the backup has: not recreated (only the entries of bc000000-0000-4000-8000-000000000002, the first such ESP in the boot order, are made on vda1)"),
        "{b}"
    );
    // ... and the first in the boot order decides: put first, its ESP's
    // entry is the one made.
    let mut v = healed(shim, true);
    add(
        &mut v,
        "000D",
        "elementary OS 8",
        shim,
        "bc000000-0000-4000-8000-0000000000d1",
        true,
    );
    let b = boot(&v);
    assert_eq!(creates(&b), 1, "{b}");
    assert!(b.contains(&create("elementary OS 8", shim)), "{b}");

    // Degraded: /boot/efi resolves to nothing (an ESP copy stands in, and
    // bko-stick-restore makes its entries): none made here.
    let mut v = healed(shim, true);
    boot_efi(&mut v, "resolves_to", Value::Null);
    assert_eq!(creates(&boot(&v)), 0);

    // Whole, marked or not, with one more entry for a disk not in the
    // backup by the same loader: the ESP has its own entry, so that one
    // isn't made.
    for marked in [false, true] {
        let mut v = crate::json::parse(&raid).unwrap();
        if marked {
            boot_efi(&mut v, "added_by_heal", Value::Bool(true));
        }
        add(
            &mut v,
            "000A",
            "Old Ubuntu",
            shim,
            "bc000000-0000-4000-8000-0000000000bb",
            true,
        );
        let b = boot(&v);
        assert_eq!(creates(&b), 1, "{b}");
        assert!(
            b.contains(&create("Ubuntu", shim)) && !b.contains("Old Ubuntu"),
            "{b}"
        );
    }
}

/// Audit rewrite-1: a UEFI machine with a dos (MBR) disk.  Its NVRAM
/// entry's device path is HD(1,MBR,SIGNATURE,...); the restore must make the
/// entry again, as on a GPT disk: with blank NVRAM and no
/// EFI/BOOT/BOOTX64.EFI (Debian's default) the firmware has nothing else to
/// start.  The dump's efi section here is `efi::boot_json`'s own, read from
/// the firmware's variables.
#[test]
fn audit_rewrite1_uefi_on_a_dos_disk_gets_its_boot_entry() {
    use crate::json::Value;
    const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";

    // Boot0000 "debian": HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(...), the
    // signature and partition of the sample's vda1.
    let ucs2 = |s: &str| -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let file = ucs2(r"\EFI\debian\shimx64.efi");
    let mut path = vec![4u8, 1, 42, 0];
    path.extend(1u32.to_le_bytes());
    path.extend(2048u64.to_le_bytes());
    path.extend(1_048_576u64.to_le_bytes());
    path.extend(0x1f2e_3d4cu32.to_le_bytes());
    path.extend([0; 12]);
    path.extend([1, 1]); // the MBR format, an MBR signature
    path.extend([4, 4]);
    path.extend((file.len() as u16 + 4).to_le_bytes());
    path.extend(&file);
    path.extend([0x7f, 0xff, 4, 0]);
    // efivarfs' 4 attribute bytes, then the active load option.
    let mut var = vec![7u8, 0, 0, 0, 1, 0, 0, 0];
    var.extend((path.len() as u16).to_le_bytes());
    var.extend(ucs2("debian"));
    var.extend(&path);

    let t = crate::testutil::Tree::new("audit-rewrite1");
    t.file(
        &format!("/sys/firmware/efi/efivars/Boot0000-{GLOBAL}"),
        &var,
    )
    .file(
        &format!("/sys/firmware/efi/efivars/BootOrder-{GLOBAL}"),
        [7u8, 0, 0, 0, 0, 0],
    );
    let sys = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
    // The kernel's PARTUUID of an MBR partition: SIGNATURE-NN.
    let lookup = |u: &str| {
        u.eq_ignore_ascii_case("1f2e3d4c-01")
            .then(|| "vda1".to_string())
    };
    let efi = crate::efi::boot_json(&sys, &lookup);
    assert_eq!(
        efi.at(&["entries", "0", "device_path", "0"])
            .and_then(Value::as_str),
        Some(r"HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(\EFI\debian\shimx64.efi)")
    );

    // The sample's dos disk, booted by UEFI: vda1 the ESP.
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    for (at, key, json) in [
        (&[][..], "firmware", r#"{"mode": "uefi"}"#),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "type",
            r#""0xef""#,
        ),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "content",
            r#"{"type": "vfat", "usage": "filesystem", "uuid": "ABCD-1234", "label": null}"#,
        ),
        (&["storage", "fstab", "1"], "spec", r#""UUID=ABCD-1234""#),
        (&["storage", "fstab", "1"], "file", r#""/boot/efi""#),
        (&["storage", "fstab", "1"], "type", r#""vfat""#),
        (&["storage", "fstab", "1"], "options", r#""umask=0077""#),
        (
            &["boot"],
            "loader",
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
        ),
        (&["boot"], "grub", r#"{"dir": "/boot/grub"}"#),
        (
            &["boot"],
            "esps",
            r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/debian/shimx64.efi"}, {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/grub.cfg"}]}}]"#,
        ),
    ] {
        v.at_mut(at)
            .unwrap()
            .put(key, crate::json::parse(json).unwrap());
    }
    v.at_mut(&["boot"]).unwrap().put("efi", efi);
    let plan = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let made = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label debian --loader '\\EFI\\debian\\shimx64.efi'\n";

    // Control: this plan makes the entry once the dump names its partition.
    let mut named = v.clone();
    named
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("device", "vda1");
    let (bt, _, p) = plan(&named);
    assert!(p.is_empty() && bt.contains(made), "{p:?}\n{bt}");

    // As dumped: the same entry must be made.
    let (bt, n, p) = plan(&v);
    let device = v.at(&["boot", "efi", "entries", "0", "partition", "device"]);
    assert!(
        bt.contains(made),
        "no boot entry is made for the dos disk's ESP (the dump's partition.device: {device:?})\nproblems: {p:?}\nnotes:\n{n}\nboot stage:\n{bt}"
    );
}

/// rewrite-1's fix for a dump made before it: an entry on a dos disk has
/// `partition.device` null there, and load finds the partition by the dos
/// disk's signature and the entry's number.  One on a partition efibootmgr
/// can't name (a logical one), or on a signature that names no one disk
/// (zero, or shared), is said in a note, not dropped unseen, where it may
/// be on a disk being restored.
#[test]
fn an_older_dumps_dos_disk_entry_is_made_or_said() {
    use crate::json::Value;
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    for (at, key, json) in [
        (&[][..], "firmware", r#"{"mode": "uefi"}"#),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "type",
            r#""0xef""#,
        ),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "content",
            r#"{"type": "vfat", "usage": "filesystem", "uuid": "ABCD-1234", "label": null}"#,
        ),
        (&["storage", "fstab", "1"], "spec", r#""UUID=ABCD-1234""#),
        (&["storage", "fstab", "1"], "file", r#""/boot/efi""#),
        (&["storage", "fstab", "1"], "type", r#""vfat""#),
        (&["storage", "fstab", "1"], "options", r#""umask=0077""#),
        (
            &["boot"],
            "loader",
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
        ),
        (&["boot"], "grub", r#"{"dir": "/boot/grub"}"#),
        (
            &["boot"],
            "esps",
            r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/debian/shimx64.efi"}, {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/grub.cfg"}]}}]"#,
        ),
        (
            &["boot"],
            "efi",
            r#"{"boot_current": "0000", "boot_order": ["0000"], "entries": [{"number": "0000", "description": "debian", "active": true, "in_boot_order": 0, "device_path": "HD(1,MBR,1f2e3d4c,0x800,0x1dd000)/File(\\EFI\\debian\\shimx64.efi)", "partition": {"number": 1, "table": "dos", "uuid": "1f2e3d4c", "start_lba": 2048, "sectors": 1953792, "device": null}, "file": "\\EFI\\debian\\shimx64.efi", "optional_data_bytes": 0}]}"#,
        ),
    ] {
        v.at_mut(at)
            .unwrap()
            .put(key, crate::json::parse(json).unwrap());
    }
    let plan = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    // The plan with vdc restored too, onto vdd.
    let both = |v: &Value| {
        let b = built_on(v, &[("vda", "vdb"), ("vdc", "vdd")], &[]);
        (text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let said = |n: &str, what: &str| {
        n.contains(&format!(
            "UEFI entry \"debian\" (\\EFI\\debian\\shimx64.efi, {what}. Unless"
        ))
    };
    let made = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label debian --loader '\\EFI\\debian\\shimx64.efi'\n";
    let (bt, n, p) = plan(&v);
    assert!(p.is_empty() && bt.contains(made), "{p:?}\n{n}\n{bt}");
    assert!(!n.contains("isn't recreated"), "{n}");

    // Another signature: no disk of the layout's, so nothing is made and
    // nothing said, as for any entry off the layout's disks.
    let mut other = v.clone();
    other
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "0badf00d");
    let (bt, n, p) = plan(&other);
    assert!(
        p.is_empty() && !bt.contains("efibootmgr --quiet --create"),
        "{p:?}\n{bt}"
    );
    assert!(!n.contains("isn't recreated"), "{n}");

    // A logical partition of the layout's dos disk (where none of the
    // dump's partitions is): said.
    let mut logical = v.clone();
    for (k, x) in [
        ("number", 5u64),
        ("start_lba", 1_957_888),
        ("sectors", 1_048_576),
    ] {
        logical
            .at_mut(&["boot", "efi", "entries", "0", "partition"])
            .unwrap()
            .put(k, x);
    }
    let (bt, n, p) = plan(&logical);
    assert!(
        p.is_empty() && !bt.contains("efibootmgr --quiet --create"),
        "{p:?}\n{bt}"
    );
    assert!(
        said(
            &n,
            "partition 5 of vda's dos table) isn't recreated: efibootmgr can't name that partition"
        ),
        "{n}"
    );

    // A primary partition the dump hasn't (an entry left from an older
    // table): said, and why.
    let mut stale = v.clone();
    stale
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("number", 4u64);
    let (bt, n, _) = plan(&stale);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 4 of vda's dos table) isn't recreated: the dump has no such partition"
        ),
        "{n}"
    );

    // A zero signature, on the layout's dos disk too: no entry (it names
    // no one disk), but said.
    let mut zero = v.clone();
    zero.at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "00000000");
    zero.at_mut(&["storage", "disks", "0", "partition_table"])
        .unwrap()
        .put("disk_signature", "00000000");
    let (bt, n, p) = plan(&zero);
    assert!(
        p.is_empty() && !bt.contains("efibootmgr --quiet --create"),
        "{p:?}\n{bt}"
    );
    assert!(
        n.contains("UEFI entry \"debian\" (\\EFI\\debian\\shimx64.efi, partition 1 of a dos table with a zero signature, as vda has) isn't recreated"),
        "{n}"
    );
    // A zero signature no disk of the layout's has: off the layout's
    // disks, nothing said.
    let mut zero_off = v.clone();
    zero_off
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "00000000");
    let (_, n, _) = plan(&zero_off);
    assert!(!n.contains("isn't recreated"), "{n}");

    // vdc beside vda, with SIG and PARTS (nothing on them).
    let with_vdc = |v: &Value, sig: &str, parts: &str| {
        let mut v = v.clone();
        v.at_mut(&["storage", "disks"])
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(
                crate::json::parse(&format!(
                    r#"{{"name": "vdc", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "{sig}"}}, "partitions": [{parts}], "content": null}}"#
                ))
                .unwrap(),
            );
        v
    };
    // vda's table copied (`sfdisk -d | sfdisk`), signature and all.
    let copy = r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1953792, "type": "0xef", "bootable": true, "content": null}, {"name": "vdc2", "number": 2, "start_lba": 1955840, "sectors": 3905536, "type": "0x82", "bootable": false, "content": null}, {"name": "vdc3", "number": 3, "start_lba": 5861376, "sectors": 27693056, "type": "0x83", "bootable": false, "content": null}"#;

    // A signature vdc has too, with no partition there: the entry can only
    // be vda1's, but load ties none to a signature two disks have.  Said,
    // and vda named.
    let shared = with_vdc(&v, "1f2e3d4c", "");
    let (bt, n, _) = plan(&shared);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 1 of vda's dos table) isn't recreated: its signature is on vdc too, so the dump ties no partition to it"
        ),
        "{n}"
    );

    // A copied table: which of them the entry names isn't known.  Said
    // while vda is restored, with vdc or without it.
    let copied = with_vdc(&v, "1f2e3d4c", copy);
    let which = "partition 1 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: which of them it names isn't known";
    let (bt, n) = both(&copied);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(said(&n, which), "{n}");
    let (_, n, _) = plan(&copied);
    assert!(said(&n, which), "{n}");

    // Both have a partition 1, only vdc's where the entry says: it is
    // vdc's, said when vdc is restored, and not when the restore leaves it
    // alone (as an entry made on no disk).
    let mut on_vdc = with_vdc(
        &v,
        "1f2e3d4c",
        r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1048576, "type": "0xef", "bootable": false, "content": null}"#,
    );
    on_vdc
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("sectors", 1_048_576u64);
    let (_, n, _) = plan(&on_vdc);
    assert!(!n.contains("isn't recreated"), "{n}");
    let (bt, n) = both(&on_vdc);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 1 of vdc's dos table) isn't recreated: its signature is on vda too, so the dump ties no partition to it"
        ),
        "{n}"
    );

    // A zero signature on both of a copied table's disks.
    let (_, n) = both(&with_vdc(&zero, "00000000", copy));
    assert!(
        said(
            &n,
            "partition 1 of a dos table with a zero signature, as vda and vdc have) isn't recreated: a zero signature doesn't say which disk the firmware is to look on"
        ),
        "{n}"
    );
    // On vdc alone, which the restore leaves alone: nothing said.
    let zero_vdc = with_vdc(&zero_off, "00000000", copy);
    let (_, n, _) = plan(&zero_vdc);
    assert!(!n.contains("isn't recreated"), "{n}");
    let (_, n) = both(&zero_vdc);
    assert!(
        said(
            &n,
            "partition 1 of a dos table with a zero signature, as vdc has) isn't recreated: a zero signature doesn't say which disk the firmware is to look on"
        ),
        "{n}"
    );

    // A logical partition on a shared signature: efibootmgr couldn't make
    // it with a signature of its own either, so that is what is said.
    let (_, n) = both(&with_vdc(&logical, "1f2e3d4c", copy));
    assert!(
        said(
            &n,
            "partition 5 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: efibootmgr can't name that partition"
        ),
        "{n}"
    );
}

/// r2fields-4: an entry the source had disabled (`efibootmgr -A`) isn't
/// recreated active without a word, and one kept out of BootOrder isn't
/// dropped without one.
#[test]
#[ignore = "r2fields-4: UEFI entries lose inactive and out-of-order state unsaid"]
fn audit_r2fields4_uefi_entries_keep_inactive_and_out_of_order() {
    let mut v = corpus_dump("ubuntu24-uefi");
    let entry = |number: &str, desc: &str, active: bool, file: &str| {
        let e = format!(
            r#"{{"number": "{number}", "description": "{desc}", "active": {active}, "hidden": false, "category": "boot", "file": "{file}", "optional_data_bytes": 0, "partition": {{"number": 1, "table": "gpt", "device": "vda1"}}}}"#
        );
        crate::json::parse(&e).unwrap()
    };
    let efi = v.at_mut(&["boot", "efi"]).unwrap();
    let entries = efi
        .get_mut("entries")
        .and_then(Value::as_array_mut)
        .unwrap();
    entries.push(entry(
        "0007",
        "Old kernel",
        false,
        r"\\EFI\\ubuntu\\old.efi",
    ));
    entries.push(entry(
        "0008",
        "Rescue loader",
        true,
        r"\\EFI\\rescue\\rescue.efi",
    ));
    // The disabled one first, the rescue loader not in the order.
    let order = efi
        .get_mut("boot_order")
        .and_then(Value::as_array_mut)
        .unwrap();
    order.insert(0, Value::from("0007"));
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let boot = text(b.stage(Stage::Boot));
    let mut wrong = Vec::new();
    let created = boot
        .lines()
        .find(|l| l.contains("efibootmgr") && l.contains("Old kernel"));
    // Made inactive, on its create or by a later efibootmgr.
    let deactivated = boot
        .lines()
        .filter(|l| !l.starts_with('#') && l.contains("efibootmgr"))
        .flat_map(str::split_whitespace)
        .any(|w| matches!(w.trim_matches(['"', '\'', ';']), "-A" | "--inactive"));
    if !(created.is_some() && deactivated) && !told(&b, |m| m.contains("Old kernel")) {
        wrong.push(format!(
            "the disabled entry comes back active or not at all, unsaid: {created:?}"
        ));
    }
    if !boot.contains("Rescue loader") && !told(&b, |m| m.contains("Rescue loader")) {
        wrong.push("the entry outside BootOrder is neither made nor spoken of".to_string());
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes {:?}\n{boot}", b.notes);
}

/// Two NVRAM entries of one loader (two kernel command lines): NVRAM's old
/// copies are deleted once, before the first is made, so that the second
/// entry's delete can't take the first one made with it.
#[test]
fn boot_stage_dedupes_a_loader_once_for_its_entries() {
    let mut v = corpus_dump("ubuntu24-uefi");
    let entry = |n: &str, desc: &str| {
        crate::json::parse(&format!(
            r#"{{"number": "{n}", "description": "{desc}", "active": true, "hidden": false, "category": "boot", "file": "\\EFI\\ubuntu\\twice.efi", "optional_data_bytes": 0, "partition": {{"number": 1, "table": "gpt", "device": "vda1"}}}}"#
        ))
        .unwrap()
    };
    let efi = v.at_mut(&["boot", "efi"]).unwrap();
    let entries = efi
        .get_mut("entries")
        .and_then(Value::as_array_mut)
        .unwrap();
    entries.push(entry("0007", "twice one"));
    entries.push(entry("0008", "twice two"));
    efi.put(
        "boot_order",
        crate::json::parse(r#"["0007", "0008"]"#).unwrap(),
    );
    let b = built_from(&v.compact(), &[]);
    let bt = text(b.stage(Stage::Boot));
    let dedupes: Vec<usize> = bt
        .match_indices(" efi-dedupe /dev/vdb 1 '\\EFI\\ubuntu\\twice.efi'\n")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(dedupes.len(), 1, "{bt}");
    let creates: Vec<usize> = bt
        .match_indices(" --loader '\\EFI\\ubuntu\\twice.efi'\n")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(creates.len(), 2, "{bt}");
    assert!(dedupes[0] < creates[0], "{bt}");
}
