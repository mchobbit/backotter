//! Tests of commands/efientries.rs.

use super::{at_mut, built_from, built_on, changed, corpus, esp_files, json, set, text, told};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

const SHIM: &str = r"\EFI\ubuntu\shimx64.efi";
const GRUB: &str = r"\EFI\ubuntu\grubx64.efi";

/// The command that makes the entry LABEL for LOADER on partition 1 of DISK.
fn create(disk: &str, label: &str, loader: &str) -> String {
    let (label, loader) = (shell_quote(label), shell_quote(loader));
    format!(
        "efibootmgr --quiet --create --disk {disk} --part 1 --label {label} --loader {loader}\n"
    )
}

fn boot_text(b: &Built) -> String {
    text(b.stage(Stage::Boot))
}

/// Asserts that B's boot stage makes the entries WANT (`create`), and no
/// other.
#[track_caller]
fn assert_creates(b: &Built, want: &[String], case: &str) {
    let boot = boot_text(b);
    for create in want {
        assert_has!(boot, create, "{case}");
    }
    let made = boot.matches("efibootmgr --quiet --create").count();
    assert_eq!(made, want.len(), "{case}: {boot}");
}

// A healed restore (bko-stick-restore: a new disk in place of the one the
// backup's machine had lost, the layout whole; Q41 ubuntu26-raid drop0): the
// source's boot entry named the lost disk's ESP, by a PARTUUID no disk of the
// layout has (its device null), and the ESP fstab mounts at /boot/efi in its
// place, by a line the stick's healer marked (`added_by_heal`), has no entry
// of its own.  The entry is made on that ESP when grub-install writes its
// loader there (EFI/ubuntu's shim or GRUB), first in the boot order as on a
// whole restore; of one PARTUUID only, the first such entry's in the boot
// order.  Never without the marker (a whole restore's device-null entries are
// as ever), never a fallback, Windows's or another system's loader, nor on a
// degraded build, nor beside an entry the source has for that ESP already.

/// The PARTUUID of the lost disk's ESP, which Ubuntu's entry, 0009, names.
const LOST_ESP: &str = "bc000000-0000-4000-8000-000000000002";

fn raid_plan(v: &Value) -> Built {
    let on = [
        ("vda", "sda"),
        ("vdb", "sdb"),
        ("vdc", "sdc"),
        ("vdd", "sdd"),
    ];
    built_on(v, &on, &[])
}

/// Ubuntu's own entry in ubuntu26-raid.
fn ubuntus_entry(v: &mut Value) -> &mut Value {
    let entries = at_mut(v, "boot.efi.entries").as_array_mut().unwrap();
    let mut entries = entries.iter_mut();
    entries
        .find(|e| e.get_str("number") == Some("0009"))
        .unwrap()
}

/// Sets KEY of V's fstab line for /boot/efi to X.
fn set_boot_efi(v: &mut Value, key: &str, x: Value) {
    let fstab = at_mut(v, "storage.fstab").as_array_mut().unwrap();
    let mut lines = fstab.iter_mut();
    let line = lines.find(|l| l.get_str("file") == Some("/boot/efi"));
    line.unwrap().put(key, x);
}

/// ubuntu26-raid healed: vda (the added disk) has a new ESP, with a new
/// PARTUUID, which fstab's /boot/efi resolves to; the source's Ubuntu entry,
/// for LOADER, names the lost one's, its device null; the dump lists nothing
/// on the new one.
fn healed(loader: &str) -> Value {
    let mut v = healed_unmarked(loader);
    set_boot_efi(&mut v, "added_by_heal", Value::Bool(true));
    v
}

/// `healed` without the healer's marker.
fn healed_unmarked(loader: &str) -> Value {
    let mut v = corpus("ubuntu26-raid");
    let new = "bc000000-0000-4000-8000-0000000000aa";
    set(&mut v, "storage.disks.0.partitions.0.uuid", new);
    set(&mut v, "boot.esps.0.device", "vdz1");
    let entry = ubuntus_entry(&mut v);
    entry.put("file", loader);
    set(entry, "partition.device", Value::Null);
    v
}

/// Where an added entry stands in the boot order.
#[derive(Clone, Copy)]
enum Order {
    First,
    Last,
}

/// Adds the entry NUMBER, a copy of Ubuntu's, for LOADER on an ESP of no disk
/// of the layout, ESP.
fn add_entry(v: &mut Value, number: &str, label: &str, loader: &str, esp: &str, order: Order) {
    // autorewritten
    let mut entry = ubuntus_entry(v).clone();
    entry.put("number", number);
    entry.put("description", label);
    entry.put("file", loader);
    set(&mut entry, "partition.device", Value::Null);
    set(&mut entry, "partition.uuid", esp);
    let entries = at_mut(v, "boot.efi.entries").as_array_mut().unwrap();
    entries.push(entry);
    let all = at_mut(v, "boot.efi.boot_order").as_array_mut().unwrap();
    let at = match order {
        Order::First => 0,
        Order::Last => all.len(),
    };
    all.insert(at, number.into());
}

#[test]
fn a_whole_restore_makes_the_sources_entry() {
    let b = raid_plan(&corpus("ubuntu26-raid"));
    assert_creates(&b, &[create("/dev/sda", "Ubuntu", SHIM)], "whole");
    assert_lacks!(b.notes, "which no disk of the backup has");
}

/// grub-install writes EFI/ubuntu's shim and GRUB to /boot/efi (vda1), so the
/// entry is made there, as the whole restore's, and it is the last made (the
/// first in the boot order).
#[test]
fn healed_restore_makes_the_lost_esps_entries_on_its_stand_in() {
    // autorewritten
    let b = raid_plan(&healed(SHIM));
    let shim = shell_quote(SHIM);
    assert_creates(&b, &[create("/dev/sda", "Ubuntu", SHIM)], "healed");
    assert_order!(
        boot_text(&b),
        [
            &format!(" efi-dedupe /dev/sda 1 {shim}\n"),
            "efibootmgr --quiet --create"
        ]
    );
    assert_has!(
        b.notes,
        format!(
            "UEFI entry \"Ubuntu\" ({SHIM}) names the ESP {LOST_ESP}, which no disk of the backup has: made on vda1, the ESP the stick's heal put on the disk it added (fstab's /boot/efi)"
        )
    );
    // GRUB itself is grub-install's too.
    let b = raid_plan(&healed(GRUB));
    assert_has!(boot_text(&b), create("/dev/sda", "Ubuntu", GRUB));
}

/// A whole restore whose /boot/efi ESP has no entry of its own, its source's
/// device-null entries naming other disks.
#[test]
fn a_lost_esps_entry_isnt_made_without_the_healers_marker() {
    let b = raid_plan(&healed_unmarked(SHIM));
    assert_creates(&b, &[], "unmarked");
    assert_lacks!(b.notes, "which no disk of the backup has");
}

/// The fallback ("UEFI OS"), Windows's, another system's (its shim too), one
/// below EFI/ubuntu's own directory, even where the dump would list it.
#[test]
fn a_lost_esps_entry_isnt_made_for_what_grub_install_doesnt_write() {
    // autorewritten
    for loader in [
        r"\EFI\BOOT\BOOTX64.EFI",
        r"\EFI\Microsoft\Boot\bootmgfw.efi",
        r"\EFI\debian\shimx64.efi",
        r"\EFI\debian\grubx64.efi",
        r"\EFI\ubuntu\x\grubx64.efi",
        r"\EFI\ubuntu\x\shimx64.efi",
    ] {
        assert_creates(&raid_plan(&healed(loader)), &[], loader);
    }
}

#[test]
fn stale_entries_beside_a_lost_esps_arent_made() {
    // autorewritten
    let mut v = healed(SHIM);
    let fallback = r"\EFI\BOOT\BOOTX64.EFI";
    let gone = "bc000000-0000-4000-8000-0000000000c1";
    add_entry(&mut v, "000A", "UEFI OS", fallback, gone, Order::First);
    let bootmgfw = r"\EFI\Microsoft\Boot\bootmgfw.efi";
    let windows = "Windows Boot Manager";
    add_entry(&mut v, "000B", windows, bootmgfw, LOST_ESP, Order::Last);
    let debians = r"\EFI\debian\shimx64.efi";
    add_entry(&mut v, "000C", "debian", debians, LOST_ESP, Order::Last);
    let ubuntus = create("/dev/sda", "Ubuntu", SHIM);
    assert_creates(&raid_plan(&v), &[ubuntus], "stale ones beside it");
}

/// An older install's ESP, which no disk of the layout has either.
const OLDER_ESP: &str = "bc000000-0000-4000-8000-0000000000d1";

/// Of one PARTUUID only: an older install's entry for the same loader on
/// another ESP no disk has, later in the boot order, isn't made, and is said;
/// the lost ESP's own entries are.
#[test]
fn every_entry_of_one_lost_esp_is_made() {
    // autorewritten
    let mut v = healed(SHIM);
    let older = "elementary OS 8";
    add_entry(&mut v, "000D", older, SHIM, OLDER_ESP, Order::Last);
    add_entry(&mut v, "000E", "Ubuntu (grub)", GRUB, LOST_ESP, Order::Last);
    let b = raid_plan(&v);
    let made = [
        create("/dev/sda", "Ubuntu", SHIM),
        create("/dev/sda", "Ubuntu (grub)", GRUB),
    ];
    assert_creates(&b, &made, "two ESPs lost");
    assert_has!(
        b.notes,
        "UEFI entry \"elementary OS 8\" (\\EFI\\ubuntu\\shimx64.efi) names the ESP bc000000-0000-4000-8000-0000000000d1, which no disk of the backup has: not recreated (only the entries of bc000000-0000-4000-8000-000000000002, the first such ESP in the boot order, are made on vda1)"
    );
}

#[test]
fn the_first_lost_esp_in_the_boot_order_is_the_one() {
    let mut v = healed(SHIM);
    let older = "elementary OS 8";
    add_entry(&mut v, "000D", older, SHIM, OLDER_ESP, Order::First);
    let made = [create("/dev/sda", older, SHIM)];
    assert_creates(&raid_plan(&v), &made, "the older one first");
}

/// /boot/efi resolves to nothing (an ESP copy stands in, and
/// bko-stick-restore makes its entries).
#[test]
fn a_degraded_restore_makes_no_entry() {
    let mut v = healed(SHIM);
    set_boot_efi(&mut v, "resolves_to", Value::Null);
    assert_creates(&raid_plan(&v), &[], "degraded");
}

/// The ESP has its own entry, so one more for a disk not in the backup by the
/// same loader isn't made, marked or not.
#[test]
fn an_esp_with_its_own_entry_gets_no_lost_one() {
    // autorewritten
    let gone = "bc000000-0000-4000-8000-0000000000bb";
    for marked in [false, true] {
        let mut v = corpus("ubuntu26-raid");
        if marked {
            set_boot_efi(&mut v, "added_by_heal", Value::Bool(true));
        }
        add_entry(&mut v, "000A", "Old Ubuntu", SHIM, gone, Order::First);
        let b = raid_plan(&v);
        let ubuntus = create("/dev/sda", "Ubuntu", SHIM);
        assert_creates(&b, &[ubuntus], &format!("marked: {marked}"));
        assert_lacks!(b.notes, "Old Ubuntu", "marked: {marked}");
    }
}

// A UEFI machine with a dos (MBR) disk.  Its NVRAM entry's device path is
// HD(1,MBR,SIGNATURE,...); the restore must make the entry again, as on a GPT
// disk: with blank NVRAM and no EFI/BOOT/BOOTX64.EFI (Debian's default) the
// firmware has nothing else to start.

/// `bios_mbr`'s dos disk, booted by UEFI: vda1 the ESP, with the firmware's
/// variables EFI (JSON).
fn dos_disk(efi: &str) -> Value {
    // autorewritten
    let files = [
        "EFI/debian/shimx64.efi",
        "EFI/debian/grubx64.efi",
        "EFI/debian/grub.cfg",
    ];
    let esps = format!(
        r#"[{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": {}}}}}]"#,
        esp_files(&files)
    );
    changed(
        &sample::bios_mbr(),
        &[
            ("firmware", r#"{"mode": "uefi"}"#),
            ("storage.disks.0.partitions.0.type", r#""0xef""#),
            (
                "storage.disks.0.partitions.0.content",
                r#"{"type": "vfat", "usage": "filesystem", "uuid": "ABCD-1234", "label": null}"#,
            ),
            ("storage.fstab.1.spec", r#""UUID=ABCD-1234""#),
            ("storage.fstab.1.file", r#""/boot/efi""#),
            ("storage.fstab.1.type", r#""vfat""#),
            ("storage.fstab.1.options", r#""umask=0077""#),
            (
                "boot.loader",
                r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
            ),
            ("boot.grub", r#"{"dir": "/boot/grub"}"#),
            ("boot.esps", &esps),
            ("boot.efi", efi),
        ],
    )
}

fn debians_entry() -> [String; 1] {
    [create("/dev/vdb", "debian", r"\EFI\debian\shimx64.efi")]
}

fn ucs2(s: &str) -> Vec<u8> {
    let units = s.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// The variable of an active Boot0000 "debian":
/// HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(\EFI\debian\shimx64.efi), the
/// signature and partition of the sample's vda1.
fn boot0000() -> Vec<u8> {
    // autorewritten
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
    // efivarfs' 4 attribute bytes, then the load option.
    let mut variable = vec![7u8, 0, 0, 0, 1, 0, 0, 0];
    variable.extend((path.len() as u16).to_le_bytes());
    variable.extend(ucs2("debian"));
    variable.extend(&path);
    variable
}

/// Audit rewrite-1.  The dump's efi section here is `efi::boot_json`'s own,
/// read from the firmware's variables.
#[test]
fn audit_rewrite1_uefi_on_a_dos_disk_gets_its_boot_entry() {
    // autorewritten
    let t = Tree::new("audit-rewrite1");
    let variable = |name: &str| {
        format!("/sys/firmware/efi/efivars/{name}-8be4df61-93ca-11d2-aa0d-00e098032b8c")
    };
    t.file(&variable("Boot0000"), boot0000());
    t.file(&variable("BootOrder"), [7u8, 0, 0, 0, 0, 0]);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
    // The kernel's PARTUUID of an MBR partition: SIGNATURE-NN.
    let lookup = |uuid: &str| {
        let is_vda1 = uuid.eq_ignore_ascii_case("1f2e3d4c-01");
        is_vda1.then(|| "vda1".to_string())
    };
    let mut efi = crate::efi::boot_json(&sys, &lookup);
    assert_eq!(
        at_mut(&mut efi, "entries.0.device_path.0").as_str(),
        Some(r"HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(\EFI\debian\shimx64.efi)")
    );

    let as_dumped = dos_disk(&efi.compact());
    set(&mut efi, "entries.0.partition.device", "vda1");
    let named = dos_disk(&efi.compact());
    for (case, v) in [("as dumped", as_dumped), ("its partition named", named)] {
        let b = built_from(&v, &[]);
        assert_empty!(b.problems, "{case}");
        assert_creates(&b, &debians_entry(), case);
    }
}

// rewrite-1's fix for a dump made before it: an entry on a dos disk has
// `partition.device` null there, and load finds the partition by the dos
// disk's signature and the entry's number.  One on a partition efibootmgr
// can't name (a logical one), or on a signature that names no one disk (zero,
// or shared), is said in a note, not dropped unseen, where it may be on a disk
// being restored.

/// An older dump's dos disk, the entry's partition changed by CHANGES (its
/// keys and JSON values).
fn older_dump(changes: &[(&str, &str)]) -> Value {
    let mut v = dos_disk(
        r#"{"boot_current": "0000", "boot_order": ["0000"], "entries": [{"number": "0000", "description": "debian", "active": true, "in_boot_order": 0, "device_path": "HD(1,MBR,1f2e3d4c,0x800,0x1dd000)/File(\\EFI\\debian\\shimx64.efi)", "partition": {"number": 1, "table": "dos", "uuid": "1f2e3d4c", "start_lba": 2048, "sectors": 1953792, "device": null}, "file": "\\EFI\\debian\\shimx64.efi", "optional_data_bytes": 0}]}"#,
    );
    let partition = at_mut(&mut v, "boot.efi.entries.0.partition");
    for (key, x) in changes {
        partition.put(key, json(x));
    }
    v
}

/// Its entry on a logical partition, where none of the dump's partitions is.
const LOGICAL: [(&str, &str); 3] = [
    ("number", "5"),
    ("start_lba", "1957888"),
    ("sectors", "1048576"),
];

const ZERO: [(&str, &str); 1] = [("uuid", r#""00000000""#)];

/// `older_dump` whose vda has a zero signature, as its entry has.
fn zero_signature() -> Value {
    let mut v = older_dump(&ZERO);
    let signature = "storage.disks.0.partition_table.disk_signature";
    set(&mut v, signature, "00000000");
    v
}

/// V with a disk vdc beside vda, its dos table's signature and its partitions
/// (JSON) given.
fn with_vdc(mut v: Value, signature: &str, partitions: &str) -> Value {
    let vdc = format!(
        r#"{{"name": "vdc", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "{signature}"}}, "partitions": [{partitions}], "content": null}}"#
    );
    let disks = at_mut(&mut v, "storage.disks").as_array_mut().unwrap();
    disks.push(json(&vdc));
    v
}

/// vda's partitions on vdc: its table copied (`sfdisk -d | sfdisk`).
const COPIED: &str = r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1953792, "type": "0xef", "bootable": true, "content": null}, {"name": "vdc2", "number": 2, "start_lba": 1955840, "sectors": 3905536, "type": "0x82", "bootable": false, "content": null}, {"name": "vdc3", "number": 3, "start_lba": 5861376, "sectors": 27693056, "type": "0x83", "bootable": false, "content": null}"#;

/// The plan with vdc restored too, onto vdd.
fn built_on_both(v: &Value) -> Built {
    built_on(v, &[("vda", "vdb"), ("vdc", "vdd")], &[])
}

/// Asserts that B makes no entry, and says WHY of debian's in a note.
#[track_caller]
fn assert_not_recreated(b: &Built, why: &str) {
    assert_creates(b, &[], why);
    assert_has!(
        b.notes,
        format!("UEFI entry \"debian\" (\\EFI\\debian\\shimx64.efi, {why}. Unless")
    );
}

/// Asserts that B makes no entry, and has nothing to say of it.
#[track_caller]
fn assert_not_ours(b: &Built, case: &str) {
    assert_creates(b, &[], case);
    assert_lacks!(b.notes, "isn't recreated", "{case}");
}

#[test]
fn an_older_dumps_dos_disk_entry_is_made() {
    let b = built_from(&older_dump(&[]), &[]);
    assert_empty!(b.problems);
    assert_creates(&b, &debians_entry(), "an older dump");
    assert_lacks!(b.notes, "isn't recreated");
}

/// Nothing made and nothing said, as for any entry off the layout's disks.
#[test]
fn a_dos_entry_of_no_disk_of_the_layout_isnt_said() {
    for (signature, case) in [
        (r#""0badf00d""#, "another"),
        (r#""00000000""#, "a zero one"),
    ] {
        let b = built_from(&older_dump(&[("uuid", signature)]), &[]);
        assert_empty!(b.problems, "{case}");
        assert_not_ours(&b, case);
    }
}

#[test]
fn a_dos_entry_that_names_no_partition_to_make_it_for_is_said() {
    // autorewritten
    let logical = built_from(&older_dump(&LOGICAL), &[]);
    assert_empty!(logical.problems);
    assert_not_recreated(
        &logical,
        "partition 5 of vda's dos table) isn't recreated: efibootmgr can't name that partition",
    );
    // An entry left from an older table.
    assert_not_recreated(
        &built_from(&older_dump(&[("number", "4")]), &[]),
        "partition 4 of vda's dos table) isn't recreated: the dump has no such partition",
    );
}

/// It names no one disk.
#[test]
fn a_dos_entry_with_a_zero_signature_is_said() {
    // autorewritten
    let b = built_from(&zero_signature(), &[]);
    assert_empty!(b.problems);
    assert_not_recreated(
        &b,
        "partition 1 of a dos table with a zero signature, as vda has) isn't recreated: a zero signature doesn't say which disk the firmware is to look on",
    );

    let on_both = with_vdc(zero_signature(), "00000000", COPIED);
    assert_not_recreated(
        &built_on_both(&on_both),
        "partition 1 of a dos table with a zero signature, as vda and vdc have) isn't recreated: a zero signature doesn't say which disk the firmware is to look on",
    );

    let on_vdc = with_vdc(older_dump(&ZERO), "00000000", COPIED);
    assert_not_ours(&built_from(&on_vdc, &[]), "vdc's, which is left alone");
    assert_not_recreated(
        &built_on_both(&on_vdc),
        "partition 1 of a dos table with a zero signature, as vdc has) isn't recreated: a zero signature doesn't say which disk the firmware is to look on",
    );
}

/// With no partition on vdc, the entry can only be vda1's, but load ties none
/// to a signature two disks have.  Said, and vda named.
#[test]
fn a_dos_entry_whose_signature_two_disks_have_is_said() {
    let shared = with_vdc(older_dump(&[]), "1f2e3d4c", "");
    assert_not_recreated(
        &built_from(&shared, &[]),
        "partition 1 of vda's dos table) isn't recreated: its signature is on vdc too, so the dump ties no partition to it",
    );
}

/// Which of them the entry names isn't known.  Said while vda is restored,
/// with vdc or without it.
#[test]
fn a_dos_entry_of_a_copied_table_is_said() {
    // autorewritten
    let copied = with_vdc(older_dump(&[]), "1f2e3d4c", COPIED);
    for b in [built_on_both(&copied), built_from(&copied, &[])] {
        assert_not_recreated(
            &b,
            "partition 1 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: which of them it names isn't known",
        );
    }
    // efibootmgr couldn't make a logical one with a signature of its own
    // either, so that is what is said.
    let logical = with_vdc(older_dump(&LOGICAL), "1f2e3d4c", COPIED);
    assert_not_recreated(
        &built_on_both(&logical),
        "partition 5 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: efibootmgr can't name that partition",
    );
}

/// Both have a partition 1, only vdc's where the entry says: it is vdc's, said
/// when vdc is restored, and not when the restore leaves it alone (as an entry
/// made on no disk).
#[test]
fn a_dos_entry_is_the_disks_whose_partition_is_where_it_says() {
    let elsewhere = older_dump(&[("sectors", "1048576")]);
    let vdc1 = r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1048576, "type": "0xef", "bootable": false, "content": null}"#;
    let v = with_vdc(elsewhere, "1f2e3d4c", vdc1);
    assert_not_ours(&built_from(&v, &[]), "vdc left alone");
    assert_not_recreated(
        &built_on_both(&v),
        "partition 1 of vdc's dos table) isn't recreated: its signature is on vda too, so the dump ties no partition to it",
    );
}

// More entries of one ESP.

/// ubuntu24-uefi with ENTRIES more on vda1: number, description, whether it is
/// active, and its loader as JSON has it.
fn ubuntu_with(entries: &[(&str, &str, bool, &str)]) -> Value {
    let mut v = corpus("ubuntu24-uefi");
    let all = at_mut(&mut v, "boot.efi.entries").as_array_mut().unwrap();
    for (number, description, active, loader) in entries {
        all.push(json(&format!(
            r#"{{"number": "{number}", "description": "{description}", "active": {active}, "hidden": false, "category": "boot", "file": "{loader}", "optional_data_bytes": 0, "partition": {{"number": 1, "table": "gpt", "device": "vda1"}}}}"#
        )));
    }
    v
}

/// r2fields-4: an entry the source had disabled (`efibootmgr -A`) isn't
/// recreated active without a word, and one kept out of `BootOrder` isn't
/// dropped without one.
#[test]
#[ignore = "r2fields-4: UEFI entries lose inactive and out-of-order state unsaid"]
fn audit_r2fields4_uefi_entries_keep_inactive_and_out_of_order() {
    // autorewritten
    let mut v = ubuntu_with(&[
        ("0007", "Old kernel", false, r"\\EFI\\ubuntu\\old.efi"),
        ("0008", "Rescue loader", true, r"\\EFI\\rescue\\rescue.efi"),
    ]);
    // The disabled one first, the rescue loader not in the order.
    let order = at_mut(&mut v, "boot.efi.boot_order").as_array_mut();
    order.unwrap().insert(0, "0007".into());
    let b = built_on(&v, &[("vda", "sdq")], &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    let commands = boot.lines().filter(|l| !l.starts_with('#'));
    let commands: Vec<&str> = commands.filter(|l| l.contains("efibootmgr")).collect();

    let is_made = commands.iter().any(|l| l.contains("Old kernel"));
    // On its create or by a later efibootmgr.
    let mut words = commands.iter().flat_map(|l| l.split_whitespace());
    let is_deactivated =
        words.any(|w| ["-A", "--inactive"].contains(&w.trim_matches(['"', '\'', ';'])));
    assert!(
        is_made && is_deactivated || told(&b, |m| m.contains("Old kernel")),
        "the disabled entry comes back active or not at all, unsaid: {boot}"
    );
    assert!(
        boot.contains("Rescue loader") || told(&b, |m| m.contains("Rescue loader")),
        "the entry outside BootOrder is neither made nor spoken of: {boot}"
    );
}

/// Two NVRAM entries of one loader (two kernel command lines): NVRAM's old
/// copies are deleted once, before the first is made, so that the second
/// entry's delete can't take the first one made with it.
#[test]
fn boot_stage_dedupes_a_loader_once_for_its_entries() {
    // autorewritten
    let loader = r"\\EFI\\ubuntu\\twice.efi";
    let mut v = ubuntu_with(&[
        ("0007", "twice one", true, loader),
        ("0008", "twice two", true, loader),
    ]);
    set(&mut v, "boot.efi.boot_order", vec!["0007", "0008"]);
    let boot = boot_text(&built_from(&v, &[]));
    let dedupe = r" efi-dedupe /dev/vdb 1 '\EFI\ubuntu\twice.efi'";
    let create = r" --loader '\EFI\ubuntu\twice.efi'";
    assert_order!(boot, [dedupe, create, create]);
    assert_eq!(boot.matches(dedupe).count(), 1, "{boot}");
    assert_eq!(boot.matches(create).count(), 2, "{boot}");
}

/// A load option up to its optional data: its attributes, the length of its
/// device path, its description ("A") and that path (its end alone).
const BEFORE_OPTIONAL_DATA: &str = "010000000400410000007fff0400";

/// The plan of ubuntu24-uefi with an entry "Extra" more, which had BYTES of
/// optional data at the end of its load option OPTION.
fn with_optional_data(bytes: u64, option: Option<&str>) -> Built {
    // autorewritten
    let mut v = ubuntu_with(&[("0007", "Extra", true, r"\\EFI\\ubuntu\\extra.efi")]);
    let last = v.arr_at(&["boot", "efi", "entries"]).len() - 1;
    let entry = at_mut(&mut v, &format!("boot.efi.entries.{last}"));
    set(entry, "optional_data_bytes", bytes);
    if let Some(option) = option {
        set(entry, "load_option_hex", option);
    }
    let order = at_mut(&mut v, "boot.efi.boot_order").as_array_mut();
    order.unwrap().push("0007".into());
    built_from(&v, &[])
}

/// The loader's arguments, after the entry's device path: text as efibootmgr
/// writes it, less the last NUL; anything else by its bytes, from a file.
#[test]
fn a_boot_entry_keeps_its_optional_data() {
    // autorewritten
    let steps_with = |bytes: u64, hex: &str| {
        let b = with_optional_data(bytes, Some(&format!("{BEFORE_OPTIONAL_DATA}{hex}")));
        assert_lacks!(b.notes, "optional data");
        boot_text(&b)
    };
    // "ro" in UCS-2 and its NUL.
    let create = r" --loader '\EFI\ubuntu\extra.efi'";
    assert_has!(
        steps_with(6, "72006f000000"),
        format!("{create} --unicode ro\n")
    );

    let file = format!("{RUN_DIR}/efi-optional-data-0007");
    let boot = steps_with(3, "00ff41");
    let write = format!("printf '\\''\\000\\377\\101'\\'' > {file}");
    let given = format!("{create} --append-binary-args {file}\n");
    assert_order!(boot, [write, given]);
    assert_has!(
        boot,
        "# UEFI entry \"Extra\": its optional data, 3 bytes, as the source had it"
    );
}

#[test]
fn optional_data_in_capital_digits_is_kept() {
    let option = format!("{BEFORE_OPTIONAL_DATA}00FF41").to_uppercase();
    let b = with_optional_data(3, Some(&option));
    assert_has!(boot_text(&b), r"\000\377\101");
    assert_lacks!(b.notes, "optional data");
}

/// A wrong digit in the attributes, the description or the device path moves
/// nothing: the optional data after them is whole.
#[test]
fn optional_data_after_a_wrong_digit_is_kept() {
    for before in [
        "0100000x0400410000007fff0400",
        "0100000004004x0000007fff0400",
        "010000000400410000007fff04+0",
    ] {
        let b = with_optional_data(6, Some(&format!("{before}72006f000000")));
        assert_has!(boot_text(&b), " --unicode ro\n", "{before}");
        assert_lacks!(b.notes, "optional data", "{before}");
    }
}

/// Optional data with a wrong digit or a sign in it, a load option that lost or
/// gained digits, or none at all (a dump of bko-laydump's first hours): the
/// entry is made without arguments, never with bytes that aren't where the load
/// option has its optional data, and the plan says so.
#[test]
fn optional_data_that_the_dump_doesnt_hold_whole_is_said() {
    // autorewritten
    let note = r#"UEFI entry "Extra" (\EFI\ubuntu\extra.efi): the source's had 6 bytes of optional data (its loader's arguments), which the dump doesn't hold whole (it is damaged, or was made before bko-holt recorded them): made without them. If the loader needs them, as a kernel that the firmware starts itself needs its command line, make the entry again by hand after the restore (efibootmgr --create, with --unicode)"#;
    let with = |data: &str| Some(format!("{BEFORE_OPTIONAL_DATA}{data}"));
    for option in [
        with("72006x000000"),
        with("72006f0000+0"),
        // One digit less, two, four; two more.
        with("72006f00000"),
        with("72006f0000"),
        with("72006f00"),
        with("72006f00000000"),
        // The start of the option lost, and the end of its description.
        Some("72006f000000".into()),
        Some("01000000040041007fff040072006f000000".into()),
        None,
    ] {
        let b = with_optional_data(6, option.as_deref());
        assert_empty!(b.problems, "{option:?}");
        assert_one_is!(b.notes, note, "{option:?}");
        let boot = boot_text(&b);
        let create = " --label Extra --loader '\\EFI\\ubuntu\\extra.efi'\n";
        assert_has!(boot, create, "{option:?}");
        assert_lacks!(boot, "efi-optional-data", "{option:?}");
    }
    let none = with_optional_data(0, None);
    assert_lacks!(none.notes, "optional data");
}
