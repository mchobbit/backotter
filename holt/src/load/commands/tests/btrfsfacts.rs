//! Tests of commands/btrfsfacts.rs.

use super::{BTRFS_UUID, at_mut, built_from, changed, json, partition_content, set, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::mkfs::mkfs_btrfs;
use crate::load::layout::sample;

// `BigLinux`'s btrfs-fix: on a btrfs /boot, /boot and /usr/share/grub
// defragmented uncompressed once grub.cfg is written.

/// The sample as `BigLinux`, its /boot an ext4 of its own.
fn biglinux() -> Value {
    changed(&sample::bios_mbr(), &[("os", r#"{"id": "biglinux"}"#)])
}

/// V with /boot in its btrfs /.
fn without_boot_line(mut v: Value) -> Value {
    let fstab = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
    let boot = fstab.remove(1);
    assert_eq!(boot.get_str("file"), Some("/boot"));
    v
}

fn boot_stage(v: &Value) -> String {
    text(built_from(v, &[]).stage(Stage::Boot))
}

#[test]
fn biglinuxs_boot_on_btrfs_is_uncompressed_once_grub_cfg_is_written() {
    // autorewritten
    let v = without_boot_line(biglinux());
    assert_order!(
        boot_stage(&v),
        [
            "grub-mkconfig -o /boot/grub/grub.cfg\n",
            "# /boot uncompressed, as BigLinux's installer leaves it (its btrfs-fix)\n",
            "btrfs filesystem defragment --nocomp -r /mnt/bko-target/boot\n",
            "btrfs filesystem defragment --nocomp -r /mnt/bko-target/usr/share/grub\n",
        ]
    );
}

#[test]
fn biglinuxs_boot_on_btrfs_is_one_whatever_type_fstab_has_it_by() {
    let v = without_boot_line(biglinux());
    let mut auto = v.clone();
    set(&mut auto, "storage.fstab.0.type", "auto");
    assert_eq!(boot_stage(&auto), boot_stage(&v));
}

#[test]
fn no_other_boot_is_defragmented() {
    let ext4_boot = biglinux();
    let not_biglinux = without_boot_line(json(&sample::bios_mbr()));
    for (what, v) in [("ext4 /boot", ext4_boot), ("Debian", not_biglinux)] {
        assert_lacks!(boot_stage(&v), "defragment", "{what}");
    }
}

/// An ext4 /, and a line for a btrfs /boot whose subvolume was gone: that
/// makes no /boot a btrfs.
#[test]
fn a_boot_line_whose_subvolume_was_gone_makes_no_boot_a_btrfs() {
    // autorewritten
    let v = changed(
        &biglinux(),
        &[
            ("storage.fstab.1.file", r#""/""#),
            ("storage.fstab.0.file", r#""/boot""#),
            ("storage.fstab.0.options", r#""nofail,subvol=@boot""#),
            (
                "storage.mounts",
                r#"[{"target": "/data", "fstype": "btrfs", "device": "vda3", "root": "/@rootfs", "super_options": "rw,subvol=/@rootfs"}]"#,
            ),
        ],
    );
    let b = built_from(&v, &[]);
    assert_has!(b.notes, "didn't have either");
    assert_lacks!(text(b.stage(Stage::Boot)), "defragment");
}

/// It can't be given to a btrfs of several devices.
#[test]
fn a_btrfs_of_one_device_keeps_the_devices_uuid() {
    // autorewritten
    let content = json(
        r#"{"type": "btrfs", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "device": {"uuid": "94a415d0-e252-4362-aa38-8b6d9bb369c8"}}"#,
    );
    let mkfs = |devices: &[&str]| {
        let devices: Vec<String> = devices.iter().map(ToString::to_string).collect();
        mkfs_btrfs(&devices, &content, &json("{}")).join(" ")
    };
    let one = mkfs(&["/dev/vdb3"]);
    assert!(
        one.ends_with("--device-uuid 94a415d0-e252-4362-aa38-8b6d9bb369c8 /dev/vdb3"),
        "{one}"
    );
    assert_lacks!(mkfs(&["/dev/vdb3", "/dev/vdc3"]), "--device-uuid");
}

// What the dump couldn't read of a btrfs, for a tool that failed: the restore
// goes on without it and says so (the user, 2026-12-22).

/// The plan of `bios_mbr` with CHANGES to its btrfs's entry, by the fields'
/// names.
fn btrfs_with(changes: &[(&str, &str)], args: &[&str]) -> Built {
    let mut v = json(&sample::bios_mbr());
    for (field, text) in changes {
        set(&mut v, &format!("storage.btrfs.0.{field}"), json(text));
    }
    built_from(&v, args)
}

#[test]
fn what_wasnt_read_of_a_btrfs_is_said() {
    // autorewritten
    let assumed = r#"{"id": 256, "path": "@rootfs", "assumed": true}"#;
    let assumed_top = r#"{"id": 5, "path": "", "assumed": true}"#;
    let mounted = [("mounted", "true"), ("default_subvolume", "null")];
    for (changes, said) in [
        (
            &[("subvolumes.0.readonly", "null")][..],
            "whether @rootfs was read-only: restored writable (`btrfs property set -ts PATH ro true` makes one read-only)",
        ),
        (
            &[
                ("subvolumes.0.readonly", "null"),
                ("top_level", r#"{"readonly": null}"#),
            ],
            "whether @rootfs, the top level was read-only: restored writable (`btrfs property set -ts PATH ro true` makes one read-only)",
        ),
        (
            &[("subvolumes.0.compression_unread", "true")],
            "the compression property of @rootfs: restored without one (`btrfs property set PATH compression TYPE` sets it)",
        ),
        (
            &[("qgroups", r#"{"error": "exit status 1"}"#)],
            "its quota groups and limits: quotas are on, without them (`btrfs qgroup limit` sets one)",
        ),
        (
            &[("default_subvolume", assumed)],
            "its default subvolume: taken is @rootfs, which the source had mounted",
        ),
        (
            &[("default_subvolume", assumed_top)],
            "its default subvolume: taken is the top level, which the source had mounted",
        ),
        (&mounted, "its default subvolume: it's left the top level"),
    ] {
        let b = btrfs_with(changes, &[]);
        assert_empty!(b.problems, "{changes:?}");
        let note = format!("btrfs {BTRFS_UUID}: WARNING: the dump couldn't read {said}");
        assert_one_is!(b.notes, &note);
    }
}

#[test]
fn an_unread_default_subvolume_that_fstab_mounts_is_refused() {
    let mut v = json(&sample::bios_mbr());
    set(&mut v, "storage.btrfs.0.mounted", true);
    set(&mut v, "storage.btrfs.0.default_subvolume", Value::Null);
    set(&mut v, "storage.fstab.0.options", "defaults");
    let refused = format!(
        "btrfs {BTRFS_UUID}: the dump couldn't read its default subvolume, which fstab mounts at /, and the subvolume mounted there isn't in the dump's list: dump again"
    );
    assert_one_is!(built_from(&v, &[]).problems, &refused);
}

/// A cloned partition: load finds a btrfs by its fsid.
#[test]
fn two_btrfs_of_one_fsid_are_refused() {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    let all = at_mut(&mut v, "storage.btrfs").as_array_mut().unwrap();
    let mut twin = all[0].clone();
    set(&mut twin, "uuid", BTRFS_UUID.to_uppercase());
    set(&mut twin, "devices", json(r#"["vda1"]"#));
    all.push(twin);
    let refused = format!(
        "btrfs {BTRFS_UUID}: two separate filesystems have this fsid (vda3 and vda1), and a restore finds a btrfs by its fsid; dump the source again with --exclude-disk naming a clone's disk, or give one a new fsid on the source (btrfstune -u) and dump again"
    );
    assert_one_is!(built_from(&v, &[]).problems, &refused);
}

/// Before anything is partitioned.  With --no-space-check it is a warning.
#[test]
fn a_top_level_that_cant_fit_its_btrfs_is_refused() {
    // autorewritten
    const GIB: u64 = 1 << 30;
    let plan = |uncompressed: u64, args: &[&str]| {
        let mut v = json(&sample::bios_mbr());
        let top = format!(r#"{{"uncompressed_bytes": {uncompressed}}}"#);
        set(&mut v, "storage.btrfs.0.top_level", json(&top));
        set(
            &mut v,
            "storage.btrfs.0.subvolumes.0.properties",
            json("{}"),
        );
        let superblock = partition_content(&mut v, "vda3");
        set(superblock, "total_bytes", 12 * GIB);
        set(superblock, "device", json("{}"));
        set(superblock, "device.total_bytes", 12 * GIB);
        built_from(&v, args)
    };
    let refused = format!(
        "btrfs {BTRFS_UUID}: its top level's files take 12.1 GiB uncompressed, and nothing would compress them, more than its 12 GiB (vda3): the restore can't fit them"
    );
    let too_many = 12 * GIB + GIB / 10;
    assert_one_is!(plan(too_many, &[]).problems, &refused);
    let b = plan(too_many, &["--no-space-check"]);
    assert_empty!(b.problems);
    let warned = format!("WARNING: {refused}; it goes on, as --no-space-check was given");
    assert_one_is!(b.notes, &warned);
    assert_empty!(plan(12 * GIB, &[]).problems);
}
