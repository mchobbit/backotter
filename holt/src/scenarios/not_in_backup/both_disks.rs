// ---- on a data disk beside a raw volume, whose disk may not be left out ----
//
// The user, 2026-12-28 ("Refuse both"), on a system whose backup is its own tree:
// what was mounted on an LV of the data disk, where the volume group is on the
// system's disk too; and a partition of an md array on the data disk that nothing
// had mounted.  Before, a note alone.

use super::beside_raw::{in_place_of, member, offers, texts};
use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::probe::luks;

const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";

/// What nas/vault holds: its kind, and what the refusal begins with.
const KINDS: [(&str, &str); 4] = [
    (
        "ext4",
        "nas/vault: its ext4 \"mine\" is on /dev/vdd1 right now",
    ),
    ("ntfs", "nas/vault: its ntfs"),
    (
        "reiserfs",
        "nas/vault: something that bko-holt doesn't recognise (reiserfs, by the dump) is on /dev/vdd1 right now",
    ),
    ("luks", "dm-42: its ext4 \"mine\" is on /dev/vdd1 right now"),
];

/// An ext4 of 48 MiB.
fn small() -> Vec<u8> {
    let mut e = ext4(0x66, "mine");
    e[1024 + 4..][..4].copy_from_slice(&12288u32.to_le_bytes());
    e
}

/// The volume group nas on sdk and on the disk of T's system, with nas/vault, of
/// KIND, on disk ON of them (0: sdk), mounted if UP.
fn both(t: &Tree, kind: &str, on: usize, up: bool) {
    let system = ["nvme0n1", "vda", "sdz"];
    let has = |d: &&&str| std::path::Path::new(&t.p(&format!("/dev/{d}"))).exists();
    let system = system.iter().find(has).unwrap();
    let holds = match kind {
        "ntfs" => ntfs(),
        "luks" => luks::sample::luks2(ID, ""),
        "reiserfs" => {
            let mut b = vec![0u8; 0x1003d];
            b[0x10034..].copy_from_slice(b"ReIsEr2Fs");
            b
        }
        _ => small(),
    };
    let extents = if kind == "ntfs" { 16 } else { 12 };
    on_both(t, system, &[("vault", extents, on, holds)]);
    let (nr, dev) = if kind == "luks" {
        let uuid = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
        let mut fs = vec![0u8; 48 * MIB];
        put(&mut fs, 0, &small());
        mapped(t, 42, ["mine", &uuid, "dm-21"], &fs);
        ("251:42", "mine")
    } else {
        ("251:21", "nas-vault")
    };
    if up {
        let ty = if kind == "luks" { "ext4" } else { kind };
        let line = format!("91 1 {nr} / /media/vault rw - {ty} /dev/mapper/{dev} rw");
        mounted(t, &line);
    }
}

/// The machine with that data disk: `in_place_of`'s.
fn here(kind: &str) -> Tree {
    in_place_of(&|t| {
        data_disk(t, "sdz", (8, 240), &mbr_disk(&[0u8; 512]));
        both(t, kind, 0, false);
    })
}

/// Why Puppy and `EasyOS` never get that far: their dump refuses any other
/// partition on the system's disk.
const NO_MORE: &str = "has other partitions besides";

#[test]
fn in_place_a_mounted_lv_of_a_group_on_both_disks_is_refused_on_every_own_tree() {
    let blank = rescue(&["vdc", "vdd"]);
    for (kind, starts) in KINDS {
        let on = here(kind);
        for (os, disk, v) in own_trees(&|t| both(t, kind, 0, true)) {
            let what = format!("{os}, {kind}");
            if os == "ZimaOS" {
                // It refuses any second disk, on any target.
                continue;
            }
            // (What no probe knows is looked at only where the user's own
            // partitions may be beside the system's.)
            let refuses = ["Puppy", "EasyOS"].contains(&os);
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            // (These systems' samples have problems of their own.)
            let was = texts(&problems(&v, &blank, &args, &[]));
            assert_eq!(
                was.iter().any(|p| p.contains(NO_MORE)),
                refuses,
                "{what}: {was:?}"
            );
            assert!(!was.iter().any(|p| p.contains("vault")), "{what}: {was:?}");
            if refuses && kind == "reiserfs" {
                continue;
            }
            // One problem, and none of the system's own or of the raw volume.
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            let (text, dev) = (&p[0].text, p[0].str_field("dev").unwrap());
            assert!(text.starts_with(starts), "{what}: {text}");
            for says in [
                "on LVM (or one that a restore has made there since",
                &format!("the backup of {os} is its own tree, "),
                "though it was mounted at /media/vault when the dump was made",
                &format!("then give --accept-empty {dev} to restore onto /dev/vdd "),
            ] {
                assert!(text.contains(says), "{what}: {says}: {text}");
            }
            assert_eq!(why_and_way(&p[0]), ("own_tree", None), "{what}");
            assert_eq!(p[0].str_field("target"), Some("vdd"), "{what}");
            // The disk can't be left out, so that isn't offered.
            assert!(!text.contains("--leave-out-disk"), "{what}: {text}");
            assert!(p[0].field("disks").is_none(), "{what}");
            let own = in_place(&[(disk, "vdc")]);
            let left = texts(&problems(&v, &on, &own, &["--leave-out-disk", "sdk"]));
            assert!(
                left.iter()
                    .any(|p| p.contains("group nas spans kept and left-out")),
                "{what}: {left:?}"
            );

            let by_kernel = if kind == "luks" { "dm-42" } else { "dm-21" };
            for name in [dev, by_kernel] {
                let p = problems(&v, &on, &args, &["--accept-empty", name]);
                assert_eq!(texts(&p), was, "{what}: {name}");
            }
        }
    }
}

/// Its twin that nothing had mounted was refused before; one on the system's own
/// disk goes by that disk's rule.
#[test]
fn an_lv_of_a_group_on_both_disks_is_refused_once_mounted_or_not_wherever_it_is() {
    for (on, up) in [(0, false), (1, true), (1, false)] {
        let add = |t: &Tree| both(t, "ext4", on, up);
        for (os, disk, v) in own_trees(&add) {
            if os == "ZimaOS" || (on, up) == (1, true) && ["Puppy", "EasyOS"].contains(&os) {
                continue;
            }
            let t = Tree::new("not-in-backup-both");
            t.file("/proc/self/mountinfo", "");
            data_disk(&t, "sdz", (8, 240), &mbr_disk(&[0u8; 512]));
            add(&t);
            // (sdz for the system's disk, with the same new partition.)
            let it = itself(&t, &[("sdz", "vdc"), ("sdk", "vdd")]);
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            let p = only_copies(&v, &it, &args, &[]);
            assert_eq!(p.len(), 1, "{os}, {on}, {up}: {p:?}");
            let target = ["vdd", "vdc"][on];
            assert_eq!(p[0].str_field("target"), Some(target), "{os}, {up}");
            let why = if up { "own_tree" } else { "unmounted" };
            assert_eq!(why_and_way(&p[0]), (why, None), "{os}");
            let accept = ["--accept-empty", "nas/vault"];
            assert!(only_copies(&v, &it, &args, &accept).is_empty(), "{os}");
        }
    }
}

/// The whole command: a restore goes on once it is accepted, with the plan that it
/// had before, and on a blank disk with nothing asked.
#[test]
fn a_mounted_lv_of_a_group_on_both_disks_is_restored_once_accepted() {
    let t = kdelinux::kdelinux_tree(true);
    both(&t, "ext4", 0, true);
    let v = run(&t, true, kdelinux::kdelinux_runner());
    let on = here("ext4");
    let args = in_place(&[("nvme0n1", "vdc"), ("sdk", "vdd")]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, text) = load(&v, &on, &args);
    assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
    let empty = "nas/vault: WARNING: its ext4 \"mine\" is made anew, EMPTY: it was mounted at /media/vault when the dump was made, but the backup of KDE Linux is its own tree";
    let (code, text) = load(
        &v,
        &on,
        &[&args[..], &["--accept-empty", "nas/vault"]].concat(),
    );
    assert_eq!(code, EXIT_OK, "{text}");
    assert!(text.contains(empty), "{text}");
    let maps = ["--map", "nvme0n1=vdc", "--map", "sdk=vdd"];
    let (code, text) = load(&v, &rescue(&["vdc", "vdd"]), &maps);
    assert_eq!(code, EXIT_OK, "{text}");
    assert!(
        text.contains(empty) && !text.contains("only copy"),
        "{text}"
    );
}

/// The array md0 on DEV, with an ext4 on its one partition, mounted at UP.
fn table_on(t: &Tree, dev: &str, up: bool) {
    let mut img = mbr_disk(&ext4(0x66, "mine"));
    img.resize(72 * MIB, 0);
    array(t, "1.2", &[dev], &img);
    t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
    if up {
        mounted(t, "91 1 259:0 / /media/mine rw - ext4 /dev/md0p1 rw");
    }
}

/// Disk sdk with nas/blob, the raw volume, and md0 on nas/vault or on sdk2.
fn with_array(t: &Tree, on_lv: bool, up: bool) {
    if on_lv {
        lvm_disk(t, &[("vault", 16, member())]);
        table_on(t, "dm-21", up);
    } else {
        lvm_disk(t, &[]);
        let part = extra_of(t, "sdk", None, [LINUX, ""], &member());
        table_on(t, &part, up);
    }
}

#[test]
fn in_place_an_md_partition_beside_a_raw_volume_is_refused_on_every_own_tree() {
    let blank = rescue(&["vdc", "vdd"]);
    for on_lv in [false, true] {
        let on = in_place_of(&|t| with_array(t, on_lv, false));
        for (os, disk, v) in own_trees(&|t| with_array(t, on_lv, false)) {
            let what = format!("{os}, {on_lv}");
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            if os == "ZimaOS" {
                assert!(only_copies(&v, &on, &args, &[]).is_empty(), "{what}");
                continue;
            }
            let was = texts(&problems(&v, &blank, &args, &[]));
            assert!(!was.iter().any(|p| p.contains("md0")), "{what}: {was:?}");
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            let text = &p[0].text;
            let starts = format!(
                "md0: its partition md0p1 (ext4) was mounted nowhere when the dump was made, and the backup of {os} is its own tree, "
            );
            let (member, found, container) = if on_lv {
                (
                    "the LVM physical volume sdk1 (UUID ",
                    ") is on /dev/vdd1 right now (or one that a restore has made there since: it doesn't show which): this may be its only copy, ",
                    "LVM2_member",
                )
            } else {
                (
                    "the md array member sdk2 (UUID ",
                    ") is on /dev/vdd2 right now, as the dump found it: this is its only copy, ",
                    "linux_raid_member",
                )
            };
            assert!(text.starts_with(&starts), "{what}: {text}");
            for says in [
                member,
                found,
                "; back it up another way (or copy off what is in it), then give --accept-empty md0 to restore onto /dev/vdd without it; or give --leave-out-disk sdk",
            ] {
                assert!(text.contains(says), "{what}: {says}: {text}");
            }
            assert!(!text.contains("mount it"), "{what}: {text}");
            offers(&p[0], os, &what);
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{what}");
            assert_eq!(p[0].str_field("container"), Some(container), "{what}");
            assert_eq!(p[0].field("undated").is_some(), on_lv, "{what}");
            let parts = p[0].field("partitions").map(Value::compact);
            assert_eq!(parts.as_deref(), Some(r#"["md0p1 (ext4)"]"#), "{what}");

            // Each way through that the text names.
            let accept = problems(&v, &on, &args, &["--accept-empty", "md0"]);
            assert_eq!(texts(&accept), was, "{what}");
            let own = in_place(&[(disk, "vdc")]);
            let left = problems(&v, &on, &own, &["--leave-out-disk", "sdk"]);
            assert_eq!(texts(&left), was, "{what}");
        }
        // Mounted, the whole disk is refused until it is left out, as before.
        let t = kdelinux::kdelinux_tree(true);
        with_array(&t, on_lv, true);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        assert_eq!(
            refused_disks(&planned_on(&v, "nvme0n1")).len(),
            1,
            "{on_lv}"
        );
        let args = in_place(&[("nvme0n1", "vdc"), ("sdk", "vdd")]);
        assert!(only_copies(&v, &on, &args, &[]).is_empty(), "{on_lv}");
    }
}
