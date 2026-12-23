//! Every open point's level and what it says a wrong guess leads to, held to
//! each other: docs/design/mondo-testing.md, "The levels of today's codes".

use super::Level;
use super::fdisk::{PartKind, TableKind};
use super::make::{self, LEVELS};
use super::testing::*;
use super::{Answers, Bad, Facts, Found, NotUnderstood};
use crate::json::Value;

/// `deb` with a second disk whose one partition is `/srv`, with FILES.
fn data_disk(files: u64, row_id: &str) -> Facts {
    let mut f = deb();
    row(&mut f, &format!("/dev/vdb1 /srv ext4 1048576 {row_id}"));
    line(&mut f, "/dev/vdb1 /srv ext4 defaults 2");
    below(&mut f, "srv", files);
    here(&mut f.fdisk)[1] = disk(
        "/dev/vdb",
        12_884_901_888,
        TableKind::Dos,
        "11223344",
        &["1 2048 2097152 83"],
    );
    f
}

fn case(f: Facts, change: impl FnOnce(&mut Facts)) -> Facts {
    let mut f = f;
    change(&mut f);
    f
}

const ID: &str = "11111111-2222-3333-4444-555555555555";

/// Machines whose layouts have every code between them.
fn machines() -> Vec<(Facts, &'static [&'static str])> {
    vec![
        (deb(), &[]),
        (ubuefi(), &[]),
        (rlvm(), &[]),
        (no_log(deb()), &[]),
        (no_log(ubuefi()), &[]),
        (no_log(rlvm()), &[]),
        (deb(), &["vda.id=11223344"]),
        (data_disk(3, ID), &[]),
        (data_disk(0, ID), &[]),
        (data_disk(0, ID), &["vdb.use=yes"]),
        (
            case(data_disk(3, ""), |f| {
                here(&mut f.fstab)[5].spec = "LABEL=data".into();
                here(&mut f.mountlist)[3].id = Some("data".into());
            }),
            &[],
        ),
        (
            case(no_log(deb()), |f| f.mbr = Found::Absent),
            &["vda.table=dos"],
        ),
        (
            case(no_log(deb()), |f| {
                f.mbr = Found::Absent;
                line(f, "PARTUUID=6fbfc5db-05 /mnt/usb ext4 noauto");
            }),
            &["vda.table=dos"],
        ),
        (
            case(rlvm(), |f| {
                for v in f.lvm_backups.values_mut() {
                    *v = Found::Absent;
                }
            }),
            &[],
        ),
        (
            case(rlvm(), |f| {
                here(&mut f.mountlist).pop();
                here(&mut f.fstab).pop();
                f.swaps = Found::Here(Vec::new());
                here(&mut f.config).xattrs = false;
            }),
            &[],
        ),
        (
            case(deb(), |f| {
                here(&mut f.fstab)[0].spec = "/dev/vda3".into();
                here(&mut f.fstab)[1].spec = "/dev/disk/by-id/ata-X-part1".into();
                line(f, &format!("UUID={ID} /mnt/usb ext4 defaults"));
                keep(f, "usr/bin/dracut");
                below(f, "mnt/work", 12);
                mount(f, "/home/.ecryptfs/ann/.Private /home/ann ecryptfs rw");
                f.hostname = Found::Bad(Bad::NotUnderstood(NotUnderstood {
                    what: "/etc/hostname".into(),
                    line: 2,
                    text: "LANG=\u{1b}[2J".into(),
                }));
            }),
            &[],
        ),
        (
            case(ubuefi(), |f| {
                f.esps[0].files.retain(|f| f.path.starts_with("EFI/BOOT/"));
                let p = vda(f).parts[1].clone();
                vda(f).parts.push(super::fdisk::Part {
                    device: "/dev/vda3".into(),
                    number: 3,
                    start: 33_552_384,
                    sectors: 34,
                    kind: PartKind::Gpt("Microsoft basic data".into()),
                    ..p
                });
            }),
            &[],
        ),
        (
            case(ubuefi(), |f| {
                f.esps[0].files[0] = plain("EFI/BOOT/BOOTX64.EFI");
                f.esps[0]
                    .files
                    .push(plain("EFI/Microsoft/Boot/bootmgfw.efi"));
            }),
            &[],
        ),
    ]
}

/// Code, level and what a wrong guess leads to.  Who changes a text reads
/// here whether its level is still right; more than one line of a code is more
/// than one text.
const TABLE: [(&str, Level, &str); 35] = [
    (
        "ext_inodes",
        Level::Stop,
        "with very many small files the restore can run out of inodes",
    ),
    (
        "lvm_layout",
        Level::Stop,
        "a volume may be too small for its files, and stripes are gone",
    ),
    (
        "lvm_unchecked",
        Level::Stop,
        "volumes as they once were: the files may not fit",
    ),
    (
        "disk_size",
        Level::Stop,
        "a disk that would do may be refused as too small, or one too small taken",
    ),
    (
        "system_unproven",
        Level::Start,
        "something that nobody has seen yet can keep it from starting",
    ),
    (
        "ext_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them",
    ),
    (
        "xfs_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them",
    ),
    (
        "fat_bits",
        Level::Start,
        "some old firmware may not read the EFI system partition",
    ),
    (
        "fs_uuid",
        Level::Start,
        "what names the old one doesn't find it",
    ),
    (
        "boot_disk",
        Level::Start,
        "the BIOS starts another disk, with whatever loader is on it",
    ),
    (
        "efi_entry",
        Level::Start,
        "the firmware may not find the system by itself, or show it by another name",
    ),
    (
        "efi_fallback",
        Level::Start,
        "firmware that doesn't try the fallback path doesn't find the system",
    ),
    (
        "generator",
        Level::Start,
        "made with the wrong one, the system may not start",
    ),
    (
        "table",
        Level::Start,
        "the machine doesn't start from the disk",
    ),
    (
        "sector_size",
        Level::Start,
        "on a disk with 4096-byte sectors every place is wrong",
    ),
    (
        "types",
        Level::Start,
        "a partition with a special use isn't known by its type",
    ),
    (
        "bios_boot",
        Level::Start,
        "GRUB has no place for its core, and the machine doesn't start",
    ),
    (
        "bootable",
        Level::Start,
        "an old BIOS doesn't start from the disk",
    ),
    (
        "hardware_name",
        Level::Start,
        "then the system doesn't find it.  Edit the line after the restore, before the first start",
    ),
    (
        "device_name",
        Level::Start,
        "then the system doesn't find it.  Edit the line after the restore, before the first start",
    ),
    (
        "mount_missing",
        Level::Start,
        "the restored system waits for it at boot, and may stop there",
    ),
    (
        "no_labels",
        Level::Start,
        "the system doesn't start until it is relabelled (`touch /.autorelabel`)",
    ),
    (
        "overruled",
        Level::Start,
        "what names the other one doesn't find it",
    ),
    (
        "starts",
        Level::Loss,
        "they aren't where they were; a partition that isn't recorded is lost",
    ),
    (
        "disk_left_out",
        Level::Loss,
        "the restored system waits for it at boot, unless fstab says nofail.  With vdb.use=yes it is made, empty",
    ),
    (
        "mount_empty",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "not_mounted",
        Level::Loss,
        "its files go into the file system above it, which may be too small",
    ),
    (
        "empty_partition",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "empty_lv",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "efi_fallback_owner",
        Level::Loss,
        "another system's fallback loader is replaced",
    ),
    (
        "encrypted_home",
        Level::Loss,
        "anyone who has the disk can read them; encrypt them again after the restore",
    ),
    (
        "lvm_uuids",
        Level::Differs,
        "what names one of the old ids doesn't find it",
    ),
    (
        "disk_id",
        Level::Differs,
        "what names the old one doesn't find it",
    ),
    (
        "disk_id",
        Level::Start,
        "PARTUUID=, as fstab or the kernel command line has it, is made of the old one, and doesn't find its partition",
    ),
    (
        "not_understood",
        Level::Differs,
        "what only this line says is not in the layout; a file of the system's own comes back as it was",
    ),
];

#[test]
fn a_code_has_one_level_and_its_text_says_why() {
    let mut seen: Vec<(String, String, String)> = Vec::new();
    for (f, set) in machines() {
        for o in made(&f, set).arr_at(&["mondo", "open"]) {
            let get = |k| o.get_str(k).unwrap().to_string();
            let one = (get("code"), get("level"), get("risk"));
            if !seen.contains(&one) {
                seen.push(one);
            }
        }
    }
    let table = TABLE.map(|(c, l, r)| (c.to_string(), l.name().to_string(), r.to_string()));
    for one in &seen {
        assert!(table.contains(one), "{one:?} isn't in the table");
    }
    for one in &table {
        assert!(seen.contains(one), "no layout has {one:?}");
    }
    // Every code has a line, at its usual level.
    for (code, level) in LEVELS {
        let line = TABLE.iter().any(|t| (t.0, t.1) == (code, level));
        assert!(line, "{code}");
    }
    assert_eq!(LEVELS.len(), 34);
}

/// `change it` on the page is no empty promise: each is an answer that this
/// backup takes, and then the point is no longer a guess.
#[test]
fn every_change_that_is_offered_is_taken() {
    let mut n = 0;
    for (f, set) in machines() {
        for o in made(&f, set).arr_at(&["mondo", "open"]) {
            let change: Vec<&str> = o
                .arr_at(&["change"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if change.is_empty() {
                continue;
            }
            n += 1;
            let name = |a: &str| a.split_once('=').unwrap().0.to_string();
            let taken: Vec<String> = change.iter().map(|c| name(c)).collect();
            let rest = set.iter().filter(|s| !taken.contains(&name(s)));
            let all: Vec<&str> = rest.copied().chain(change.iter().copied()).collect();
            let code = o.get_str("code").unwrap();
            let answers = Answers::parse(&all).unwrap_or_else(|e| panic!("{code}: {e:?}"));
            match make::make(&f, &answers) {
                Ok(v) => {
                    let mut all = v.arr_at(&["mondo", "open"]).iter();
                    // With their sizes the volumes' places are still a guess.
                    let same = code != "lvm_layout" && all.any(|p| p == o);
                    assert!(!same, "{code} is still open");
                }
                // The other table has no place for these partitions, say.
                Err(s) => assert_ne!(s.why.code, make::USAGE, "{code}: {}", s.why.text),
            }
        }
    }
    assert!(n > 15, "{n}");
}

/// `load` makes a PARTUUID of an MBR's id, so what names one is lost with it.
#[test]
fn a_made_up_disk_id_is_worse_where_something_is_named_by_it() {
    let level = |f: &Facts| {
        let v = made(f, &["vda.table=dos"]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("disk_id")).unwrap();
        o.get_str("level").unwrap().to_string()
    };
    let mut f = no_log(deb());
    f.mbr = Found::Absent;
    assert_eq!(level(&f), "differs");
    let mut by_fstab = f.clone();
    line(&mut by_fstab, "PARTUUID=6fbfc5db-05 /mnt/usb ext4 noauto");
    assert_eq!(level(&by_fstab), "start");
}
